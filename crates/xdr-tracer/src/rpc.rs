use std::collections::{HashMap, HashSet};

use graph_core::CallGraph;
use serde::Deserialize;
use stellar_xdr::{
    ContractDataDurability, ContractExecutable, ContractId, Hash, LedgerEntryData, LedgerKey,
    LedgerKeyContractCode, LedgerKeyContractData, Limits, ReadXdr, ScAddress, ScVal, WriteXdr,
};

use crate::decoder::TracerError;
use crate::spec::{parse_wasm_contract_spec, ContractSpec};

/// Known Stellar/Soroban networks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Network {
    Testnet,
    Mainnet,
    Futurenet,
    Local,
    Custom(String),
}

impl Network {
    pub fn from_name(name: &str) -> Self {
        match name.to_lowercase().as_str() {
            "testnet" => Self::Testnet,
            "mainnet" | "public" => Self::Mainnet,
            "futurenet" => Self::Futurenet,
            "local" | "standalone" => Self::Local,
            _ => Self::Custom(name.to_string()),
        }
    }

    pub fn rpc_url(&self) -> &str {
        match self {
            Self::Testnet => "https://soroban-testnet.stellar.org",
            Self::Mainnet => "https://mainnet.sorobanrpc.com",
            Self::Futurenet => "https://rpc-futurenet.stellar.org",
            Self::Local => "http://localhost:8000/soroban/rpc",
            Self::Custom(url) => url.as_str(),
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Testnet => "testnet",
            Self::Mainnet => "mainnet",
            Self::Futurenet => "futurenet",
            Self::Local => "local",
            Self::Custom(url) => url.as_str(),
        }
    }
}

/// Relevant fields from Soroban RPC `getTransaction` response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcTransactionResponse {
    pub status: String,
    pub ledger: Option<u32>,
    pub envelope_xdr: Option<String>,
    pub result_xdr: Option<String>,
    pub result_meta_xdr: Option<String>,
    #[serde(default)]
    pub diagnostic_events_xdr: Vec<String>,
}

/// Relevant fields from Soroban RPC `simulateTransaction` response.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSimulateResponse {
    pub latest_ledger: Option<u32>,
    #[serde(default)]
    pub events: Vec<String>,
    pub error: Option<String>,
    pub min_resource_fee: Option<String>,
    pub cost: Option<RpcSimulateCost>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSimulateCost {
    pub cpu_insns: Option<String>,
    pub mem_bytes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcEnvelope<T> {
    result: Option<T>,
    error: Option<JsonRpcError>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

/// Fetches a transaction's XDR envelope, result, and meta from a Soroban RPC endpoint.
pub fn fetch_transaction(
    rpc_url: &str,
    tx_hash: &str,
) -> Result<RpcTransactionResponse, TracerError> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getTransaction",
        "params": {
            "hash": tx_hash
        }
    });

    let result: RpcTransactionResponse = send_rpc_request(rpc_url, body)?;

    if result.status == "NOT_FOUND" {
        return Err(TracerError::NotFound(tx_hash.to_string()));
    }

    Ok(result)
}

/// Simulates an unsigned or unsubmitted `TransactionEnvelope` via Soroban RPC `simulateTransaction`.
pub fn simulate_transaction(
    rpc_url: &str,
    envelope_b64: &str,
) -> Result<RpcSimulateResponse, TracerError> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "simulateTransaction",
        "params": {
            "transaction": envelope_b64.trim()
        }
    });

    send_rpc_request(rpc_url, body)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcLedgerEntry {
    pub xdr: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcGetLedgerEntriesResponse {
    #[serde(default)]
    pub entries: Vec<RpcLedgerEntry>,
}

/// Fetches raw ledger entries by base64 `LedgerKey` XDR via Soroban RPC `getLedgerEntries`.
pub fn get_ledger_entries(
    rpc_url: &str,
    keys_b64: &[String],
) -> Result<Vec<RpcLedgerEntry>, TracerError> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getLedgerEntries",
        "params": {
            "keys": keys_b64
        }
    });

    let resp: RpcGetLedgerEntriesResponse = send_rpc_request(rpc_url, body)?;
    Ok(resp.entries)
}

/// Decodes a `LedgerEntryData::ContractData` base64 XDR string and returns its WASM hash if it is a WASM contract instance.
pub fn extract_wasm_hash_from_instance_xdr(entry_b64: &str) -> Result<Option<Hash>, TracerError> {
    let data = LedgerEntryData::from_xdr_base64(entry_b64.trim(), Limits::none())
        .map_err(|e| TracerError::XdrDecode(format!("LedgerEntryData(ContractData): {e}")))?;

    if let LedgerEntryData::ContractData(cd) = data {
        if let ScVal::ContractInstance(instance) = cd.val {
            if let ContractExecutable::Wasm(hash) = instance.executable {
                return Ok(Some(hash));
            }
        }
    }
    Ok(None)
}

/// Decodes a `LedgerEntryData::ContractCode` base64 XDR string and returns its WASM bytecode.
pub fn extract_wasm_code_from_entry_xdr(entry_b64: &str) -> Result<Option<Vec<u8>>, TracerError> {
    let data = LedgerEntryData::from_xdr_base64(entry_b64.trim(), Limits::none())
        .map_err(|e| TracerError::XdrDecode(format!("LedgerEntryData(ContractCode): {e}")))?;

    if let LedgerEntryData::ContractCode(cc) = data {
        return Ok(Some(cc.code.to_vec()));
    }
    Ok(None)
}

/// Fetches a deployed contract's WASM bytecode from Soroban RPC using `getLedgerEntries`.
/// Returns `Ok(None)` for Stellar Asset Contracts (SAC) or missing entries.
pub fn fetch_contract_wasm(
    rpc_url: &str,
    contract_id: &str,
) -> Result<Option<Vec<u8>>, TracerError> {
    let Ok(strkey) = stellar_strkey::Contract::from_string(contract_id) else {
        return Ok(None);
    };

    let instance_key = LedgerKey::ContractData(LedgerKeyContractData {
        contract: ScAddress::Contract(ContractId(Hash(strkey.0))),
        key: ScVal::LedgerKeyContractInstance,
        durability: ContractDataDurability::Persistent,
    });
    let instance_key_b64 = instance_key
        .to_xdr_base64(Limits::none())
        .map_err(|e| TracerError::XdrDecode(format!("LedgerKey(ContractData): {e}")))?;

    let entries = get_ledger_entries(rpc_url, &[instance_key_b64])?;
    let Some(first) = entries.first() else {
        return Ok(None);
    };
    let Some(wasm_hash) = extract_wasm_hash_from_instance_xdr(&first.xdr)? else {
        return Ok(None);
    };

    let code_key = LedgerKey::ContractCode(LedgerKeyContractCode { hash: wasm_hash });
    let code_key_b64 = code_key
        .to_xdr_base64(Limits::none())
        .map_err(|e| TracerError::XdrDecode(format!("LedgerKey(ContractCode): {e}")))?;

    let code_entries = get_ledger_entries(rpc_url, &[code_key_b64])?;
    let Some(code_first) = code_entries.first() else {
        return Ok(None);
    };

    extract_wasm_code_from_entry_xdr(&code_first.xdr)
}

/// Fetches and parses SEP-0048 `contractspecv0` specs for all `C...` contracts in `graph`.
pub fn fetch_specs_for_graph(rpc_url: &str, graph: &CallGraph) -> HashMap<String, ContractSpec> {
    let mut specs = HashMap::new();
    let mut seen = HashSet::new();

    for node in &graph.nodes {
        if !node.contract_id.starts_with('C') || !seen.insert(node.contract_id.clone()) {
            continue;
        }
        if let Ok(Some(wasm)) = fetch_contract_wasm(rpc_url, &node.contract_id) {
            if let Ok(spec) = parse_wasm_contract_spec(&wasm) {
                specs.insert(node.contract_id.clone(), spec);
            }
        }
    }

    specs
}

fn send_rpc_request<T: for<'de> Deserialize<'de>>(
    rpc_url: &str,
    body: serde_json::Value,
) -> Result<T, TracerError> {
    let resp = ureq::post(rpc_url)
        .set("Content-Type", "application/json")
        .send_json(body)
        .map_err(|e| TracerError::Rpc(format!("HTTP request to {rpc_url} failed: {e}")))?;

    let parsed: JsonRpcEnvelope<T> = resp
        .into_json()
        .map_err(|e| TracerError::Rpc(format!("Failed to parse RPC JSON response: {e}")))?;

    if let Some(err) = parsed.error {
        return Err(TracerError::Rpc(format!(
            "RPC error {}: {}",
            err.code, err.message
        )));
    }

    parsed
        .result
        .ok_or_else(|| TracerError::Rpc("RPC response missing `result` field".to_string()))
}

use serde::Deserialize;

use crate::decoder::TracerError;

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

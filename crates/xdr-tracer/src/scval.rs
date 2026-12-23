use graph_core::shorten_id;
use stellar_xdr::{Hash, PublicKey, ScAddress, ScError, ScVal};

/// Encodes a 32-byte contract hash into a StrKey `C...` address.
pub fn contract_hash_to_strkey(hash: &Hash) -> String {
    format!("{}", stellar_strkey::Contract(hash.0))
}

/// Encodes an `ScAddress` into a StrKey (`C...` or `G...`) string.
pub fn sc_address_to_string(addr: &ScAddress) -> String {
    match addr {
        ScAddress::Contract(c) => format!("{}", stellar_strkey::Contract(c.0 .0)),
        ScAddress::Account(acc) => match &acc.0 {
            PublicKey::PublicKeyTypeEd25519(k) => {
                format!("{}", stellar_strkey::ed25519::PublicKey(k.0))
            }
        },
        #[allow(unreachable_patterns)]
        _ => format!("{addr:?}"),
    }
}

/// Extracts a contract ID string from an `ScVal` (either `Bytes(32)` or `Address(Contract)`).
pub fn scval_to_contract_id(val: &ScVal) -> Option<String> {
    match val {
        ScVal::Bytes(bytes) if bytes.len() == 32 => {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(bytes.as_slice());
            Some(format!("{}", stellar_strkey::Contract(arr)))
        }
        ScVal::Address(addr) => Some(sc_address_to_string(addr)),
        _ => None,
    }
}

/// Extracts a symbol string if `val` is `ScVal::Symbol`.
pub fn scval_to_symbol(val: &ScVal) -> Option<String> {
    match val {
        ScVal::Symbol(s) => Some(s.to_utf8_string_lossy()),
        _ => None,
    }
}

/// Formats an `ScError` into a concise human-readable string.
pub fn format_sc_error(err: &ScError) -> String {
    match err {
        ScError::Contract(code) => format!("ContractError(#{code})"),
        ScError::WasmVm(code) => format!("WasmVmError({code:?})"),
        ScError::Context(code) => format!("ContextError({code:?})"),
        ScError::Storage(code) => format!("StorageError({code:?})"),
        ScError::Object(code) => format!("ObjectError({code:?})"),
        ScError::Crypto(code) => format!("CryptoError({code:?})"),
        ScError::Events(code) => format!("EventsError({code:?})"),
        ScError::Budget(code) => format!("BudgetError({code:?})"),
        ScError::Value(code) => format!("ValueError({code:?})"),
        ScError::Auth(code) => format!("AuthError({code:?})"),
    }
}

/// Formats an `ScVal` into a concise preview string, truncated to `max_len`.
pub fn format_scval_preview(val: &ScVal, max_len: usize) -> String {
    let raw = match val {
        ScVal::Void => "()".to_string(),
        ScVal::Bool(b) => b.to_string(),
        ScVal::Error(e) => format_sc_error(e),
        ScVal::U32(v) => v.to_string(),
        ScVal::I32(v) => v.to_string(),
        ScVal::U64(v) => v.to_string(),
        ScVal::I64(v) => v.to_string(),
        ScVal::U128(v) => {
            let n = ((v.hi as u128) << 64) | (v.lo as u128);
            n.to_string()
        }
        ScVal::I128(v) => {
            let n = ((v.hi as i128) << 64) | (v.lo as u128 as i128);
            n.to_string()
        }
        ScVal::Symbol(s) => s.to_utf8_string_lossy(),
        ScVal::String(s) => format!("\"{}\"", s.to_utf8_string_lossy()),
        ScVal::Bytes(b) => format!("0x{}", hex_preview(b.as_slice(), 8)),
        ScVal::Address(a) => shorten_id(&sc_address_to_string(a)),
        ScVal::Vec(Some(v)) => {
            let items: Vec<String> = v
                .iter()
                .take(4)
                .map(|x| format_scval_preview(x, 20))
                .collect();
            let suffix = if v.len() > 4 { ", ..." } else { "" };
            format!("[{}{}]", items.join(", "), suffix)
        }
        ScVal::Vec(None) => "[]".to_string(),
        ScVal::Map(Some(m)) => format!("Map({} entries)", m.len()),
        ScVal::Map(None) => "Map(0)".to_string(),
        _ => format!("{val:?}"),
    };

    if raw.chars().count() > max_len {
        let truncated: String = raw.chars().take(max_len.saturating_sub(3)).collect();
        format!("{truncated}...")
    } else {
        raw
    }
}

fn hex_preview(bytes: &[u8], max_bytes: usize) -> String {
    let mut out = String::new();
    for b in bytes.iter().take(max_bytes) {
        out.push_str(&format!("{b:02x}"));
    }
    if bytes.len() > max_bytes {
        out.push_str("..");
    }
    out
}

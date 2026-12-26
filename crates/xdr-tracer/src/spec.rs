use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;

use graph_core::CallGraph;
use stellar_xdr::{Limited, Limits, ReadXdr, ScSpecEntry};

use crate::decoder::TracerError;

/// Parsed SEP-0048 contract specification (`contractspecv0` WASM custom section).
#[derive(Debug, Clone, Default)]
pub struct ContractSpec {
    /// Function name -> ordered parameter names.
    pub functions: HashMap<String, Vec<String>>,
    /// Contract error code -> variant name (from `#[contracterror]` enums).
    pub errors: HashMap<u32, String>,
}

/// Parses a Soroban `.wasm` file's `contractspecv0` custom section into a `ContractSpec`.
pub fn load_wasm_spec(path: &Path) -> Result<ContractSpec, TracerError> {
    let bytes = std::fs::read(path).map_err(|e| {
        TracerError::XdrDecode(format!("Failed to read WASM {}: {e}", path.display()))
    })?;
    parse_wasm_contract_spec(&bytes)
}

/// Parses raw WASM bytes and extracts `ScSpecEntry` items from the `contractspecv0` section.
pub fn parse_wasm_contract_spec(wasm: &[u8]) -> Result<ContractSpec, TracerError> {
    if wasm.len() < 8 || &wasm[..8] != b"\0asm\x01\0\0\0" {
        return Err(TracerError::XdrDecode(
            "Invalid WASM binary header (expected \\0asm v1)".to_string(),
        ));
    }

    let mut spec = ContractSpec::default();
    let mut pos = 8usize;

    while pos < wasm.len() {
        let section_id = wasm[pos];
        pos += 1;
        let section_len = read_leb_u32(wasm, &mut pos)? as usize;
        let section_end = pos
            .checked_add(section_len)
            .filter(|&end| end <= wasm.len())
            .ok_or_else(|| TracerError::XdrDecode("Truncated WASM section".to_string()))?;

        if section_id == 0 {
            let mut name_pos = pos;
            let name_len = read_leb_u32(wasm, &mut name_pos)? as usize;
            let name_end = name_pos
                .checked_add(name_len)
                .filter(|&end| end <= section_end)
                .ok_or_else(|| {
                    TracerError::XdrDecode("Truncated WASM custom section name".to_string())
                })?;

            if let Ok("contractspecv0") = std::str::from_utf8(&wasm[name_pos..name_end]) {
                let payload = &wasm[name_end..section_end];
                let mut cursor = Limited::new(Cursor::new(payload), Limits::none());
                while (cursor.inner.position() as usize) < payload.len() {
                    let entry = ScSpecEntry::read_xdr(&mut cursor).map_err(|e| {
                        TracerError::XdrDecode(format!("ScSpecEntry in contractspecv0: {e}"))
                    })?;
                    match entry {
                        ScSpecEntry::FunctionV0(f) => {
                            let fn_name = f.name.to_utf8_string_lossy();
                            let params: Vec<String> = f
                                .inputs
                                .iter()
                                .map(|inp| inp.name.to_utf8_string_lossy())
                                .collect();
                            spec.functions.insert(fn_name, params);
                        }
                        ScSpecEntry::UdtErrorEnumV0(err_enum) => {
                            for case in err_enum.cases.iter() {
                                spec.errors
                                    .insert(case.value, case.name.to_utf8_string_lossy());
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        pos = section_end;
    }

    Ok(spec)
}

/// Enriches a `CallGraph` with parameter names and error-enum names from `ContractSpec`s.
///
/// `specs` maps `contract_id` (`C...` or crate name) to its parsed `ContractSpec`.
pub fn enrich_graph_with_specs(graph: &mut CallGraph, specs: &HashMap<String, ContractSpec>) {
    if specs.is_empty() {
        return;
    }

    for node in &mut graph.nodes {
        let Some(spec) = specs.get(&node.contract_id) else {
            continue;
        };

        if let (Some(fn_name), Some(args_str)) = (&node.function, &node.args_preview) {
            if let Some(param_names) = spec.functions.get(fn_name) {
                if !param_names.is_empty() {
                    if let Some(named) = attach_param_names(args_str, param_names) {
                        node.args_preview = Some(named);
                    }
                }
            }
        }

        if let Some(err) = &node.error {
            if let Some(code) = parse_contract_error_code(err) {
                if let Some(variant) = spec.errors.get(&code) {
                    node.error = Some(format!("ContractError(#{code}: {variant})"));
                }
            }
        }
    }
}

fn read_leb_u32(bytes: &[u8], pos: &mut usize) -> Result<u32, TracerError> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        if *pos >= bytes.len() {
            return Err(TracerError::XdrDecode(
                "Unexpected EOF in LEB128".to_string(),
            ));
        }
        let byte = bytes[*pos];
        *pos += 1;
        result |= ((byte & 0x7f) as u32) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift >= 35 {
            return Err(TracerError::XdrDecode("LEB128 overflow".to_string()));
        }
    }
}

fn parse_contract_error_code(err: &str) -> Option<u32> {
    let rest = err.strip_prefix("ContractError(#")?;
    let end = rest.find(')')?;
    rest[..end].parse::<u32>().ok()
}

fn attach_param_names(args_preview: &str, params: &[String]) -> Option<String> {
    let trimmed = args_preview.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    if inner.trim().is_empty() {
        return None;
    }

    let items = split_top_level(inner);
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        if item == "..." {
            out.push("...".to_string());
        } else if let Some(name) = params.get(idx) {
            out.push(format!("{name}={item}"));
        } else {
            out.push(item.clone());
        }
    }
    Some(format!("[{}]", out.join(", ")))
}

fn split_top_level(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escape = false;

    for ch in s.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            current.push(ch);
            escape = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            current.push(ch);
            continue;
        }
        if !in_quotes {
            match ch {
                '[' | '(' | '{' => depth += 1,
                ']' | ')' | '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    parts.push(current.trim().to_string());
                    current.clear();
                    continue;
                }
                _ => {}
            }
        }
        current.push(ch);
    }

    let last = current.trim();
    if !last.is_empty() {
        parts.push(last.to_string());
    }
    parts
}

use std::collections::HashMap;

use graph_core::{
    shorten_id, CallGraph, CallKind, ContractKind, FeeBreakdown, GraphEdge, GraphMode, GraphNode,
    NodeStatus,
};
use stellar_xdr::{
    ContractEventBody, ContractEventType, DiagnosticEvent, FeeBumpTransactionInnerTx, HostFunction,
    InvokeHostFunctionOp, Limits, OperationBody, ReadXdr, ScError, ScVal,
    SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanTransactionData,
    SorobanTransactionMetaExt, TransactionEnvelope, TransactionExt, TransactionMeta,
    TransactionResult, TransactionResultResult,
};
use thiserror::Error;

use crate::rpc::RpcSimulateResponse;
use crate::scval::{
    format_sc_error, format_scval_preview, sc_address_to_string, scval_to_contract_id,
    scval_to_symbol,
};

#[derive(Debug, Error)]
pub enum TracerError {
    #[error("XDR decode error: {0}")]
    XdrDecode(String),
    #[error("Soroban RPC error: {0}")]
    Rpc(String),
    #[error("Transaction not found: {0}")]
    NotFound(String),
    #[error("Transaction does not contain a Soroban InvokeHostFunction operation")]
    NoSorobanOp,
}

/// Decodes a Soroban transaction from base64 XDR into a `CallGraph`.
///
/// Uses `DiagnosticEvent`s from `meta_b64` (or `extra_diag_events_b64` from RPC)
/// to reconstruct the exact dynamic call tree, failure point, and per-node resource
/// metrics. Falls back to `SorobanAuthorizedInvocation` in `envelope_b64` if no
/// diagnostic events are available.
pub fn decode_transaction(
    envelope_b64: &str,
    meta_b64: Option<&str>,
    result_b64: Option<&str>,
    extra_diag_events_b64: &[String],
    tx_hash: Option<&str>,
    network: Option<&str>,
    ledger: Option<u32>,
) -> Result<CallGraph, TracerError> {
    let envelope = TransactionEnvelope::from_xdr_base64(envelope_b64.trim(), Limits::none())
        .map_err(|e| TracerError::XdrDecode(format!("TransactionEnvelope: {e}")))?;

    let meta = match meta_b64 {
        Some(b64) if !b64.trim().is_empty() => Some(
            TransactionMeta::from_xdr_base64(b64.trim(), Limits::none())
                .map_err(|e| TracerError::XdrDecode(format!("TransactionMeta: {e}")))?,
        ),
        _ => None,
    };

    let tx_result = match result_b64 {
        Some(b64) if !b64.trim().is_empty() => Some(
            TransactionResult::from_xdr_base64(b64.trim(), Limits::none())
                .map_err(|e| TracerError::XdrDecode(format!("TransactionResult: {e}")))?,
        ),
        _ => None,
    };

    let mut extra_events = Vec::new();
    for b64 in extra_diag_events_b64 {
        if !b64.trim().is_empty() {
            let ev = DiagnosticEvent::from_xdr_base64(b64.trim(), Limits::none())
                .map_err(|e| TracerError::XdrDecode(format!("DiagnosticEvent: {e}")))?;
            extra_events.push(ev);
        }
    }

    build_graph_from_xdr(
        &envelope,
        meta.as_ref(),
        tx_result.as_ref(),
        &extra_events,
        tx_hash,
        network,
        ledger,
    )
}

/// Decodes a `simulateTransaction` RPC response alongside its `TransactionEnvelope` XDR.
pub fn decode_simulation(
    envelope_b64: &str,
    sim: &RpcSimulateResponse,
    network: Option<&str>,
) -> Result<CallGraph, TracerError> {
    let mut graph = decode_transaction(
        envelope_b64,
        None,
        None,
        &sim.events,
        None,
        network,
        sim.latest_ledger,
    )?;

    graph.title = match sim.latest_ledger {
        Some(l) => format!("Simulated Transaction (Ledger {l})"),
        None => "Simulated Transaction Call Graph".to_string(),
    };

    if let Some(fee) = sim
        .min_resource_fee
        .as_deref()
        .and_then(|s| s.parse::<u64>().ok())
    {
        graph.metadata.resource_fee_stroops = Some(fee);
    }

    if let Some(cost) = &sim.cost {
        if let Some(cpu) = cost
            .cpu_insns
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
        {
            graph.metadata.total_cpu_insns = Some(cpu);
        }
        if let Some(mem) = cost
            .mem_bytes
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
        {
            graph.metadata.total_mem_bytes = Some(mem);
        }
    }

    if let Some(err) = &sim.error {
        graph.metadata.success = false;
        if graph.metadata.failure_summary.is_none() {
            graph.metadata.failure_summary = Some(err.clone());
        }
    }

    graph.mark_failure_path();
    graph.attribute_fees();
    Ok(graph)
}

pub fn build_graph_from_xdr(
    envelope: &TransactionEnvelope,
    meta: Option<&TransactionMeta>,
    tx_result: Option<&TransactionResult>,
    extra_diag_events: &[DiagnosticEvent],
    tx_hash: Option<&str>,
    network: Option<&str>,
    ledger: Option<u32>,
) -> Result<CallGraph, TracerError> {
    let mut graph = CallGraph::new(
        if meta.is_some() || !extra_diag_events.is_empty() {
            GraphMode::LiveTransaction
        } else {
            GraphMode::AuthorizedEnvelope
        },
        tx_hash
            .map(|h| format!("Transaction {}", shorten_id(h)))
            .unwrap_or_else(|| "Soroban Transaction Call Graph".to_string()),
    );

    graph.metadata.tx_hash = tx_hash.map(ToString::to_string);
    graph.metadata.network = network.map(ToString::to_string);
    graph.metadata.ledger = ledger;

    // 1. Extract envelope info: fee, Soroban resources, InvokeHostFunctionOp
    let (envelope_fee, soroban_data, invoke_ops) = extract_envelope_details(envelope);
    graph.metadata.total_fee_stroops = Some(envelope_fee);
    if let Some(data) = soroban_data {
        graph.metadata.resource_fee_stroops = Some(data.resource_fee.max(0) as u64);
        graph.metadata.total_cpu_insns = Some(data.resources.instructions as u64);
        graph.metadata.total_mem_bytes =
            Some((data.resources.disk_read_bytes + data.resources.write_bytes) as u64);
    }

    // 2. Extract TransactionResult status & actual fee charged
    let tx_result_success = if let Some(res) = tx_result {
        graph.metadata.total_fee_stroops = Some(res.fee_charged.max(0) as u64);
        match &res.result {
            TransactionResultResult::TxSuccess(_)
            | TransactionResultResult::TxFeeBumpInnerSuccess(_) => {
                graph.metadata.success = true;
                Some(true)
            }
            other => {
                graph.metadata.success = false;
                graph.metadata.failure_summary = Some(format!("{other:?}"));
                Some(false)
            }
        }
    } else {
        None
    };

    // 3. Extract DiagnosticEvents & fee meta from TransactionMeta
    let mut diag_events: Vec<DiagnosticEvent> = Vec::new();
    if let Some(m) = meta {
        extract_meta_details(m, &mut diag_events, &mut graph);
    }
    if diag_events.is_empty() && !extra_diag_events.is_empty() {
        diag_events.extend(extra_diag_events.iter().cloned());
    }

    // 4. Reconstruct call tree from DiagnosticEvents if present
    if !diag_events.is_empty() {
        reconstruct_from_diagnostic_events(&diag_events, tx_result_success, &mut graph);
    }

    // 5. Fallback to AuthorizedEnvelope tree if DiagnosticEvents yielded no nodes
    if graph.nodes.is_empty() {
        if invoke_ops.is_empty() {
            return Err(TracerError::NoSorobanOp);
        }
        reconstruct_from_invoke_ops(&invoke_ops, &mut graph);
    }

    // 6. Post-process: failure path highlighting & fee attribution
    graph.mark_failure_path();
    graph.attribute_fees();

    Ok(graph)
}

fn extract_envelope_details(
    envelope: &TransactionEnvelope,
) -> (
    u64,
    Option<&SorobanTransactionData>,
    Vec<&InvokeHostFunctionOp>,
) {
    let tx_v1 = match envelope {
        TransactionEnvelope::Tx(e) => Some(&e.tx),
        TransactionEnvelope::TxFeeBump(fb) => match &fb.tx.inner_tx {
            FeeBumpTransactionInnerTx::Tx(e) => Some(&e.tx),
        },
        TransactionEnvelope::TxV0(_) => None,
    };

    let Some(tx) = tx_v1 else {
        return (0, None, Vec::new());
    };

    let fee = tx.fee as u64;
    let soroban_data = match &tx.ext {
        TransactionExt::V1(data) => Some(data),
        TransactionExt::V0 => None,
    };

    let invoke_ops = tx
        .operations
        .iter()
        .filter_map(|op| match &op.body {
            OperationBody::InvokeHostFunction(invoke) => Some(invoke),
            _ => None,
        })
        .collect();

    (fee, soroban_data, invoke_ops)
}

fn extract_meta_details(
    meta: &TransactionMeta,
    diag_events: &mut Vec<DiagnosticEvent>,
    graph: &mut CallGraph,
) {
    match meta {
        TransactionMeta::V3(v3) => {
            if let Some(soroban) = &v3.soroban_meta {
                diag_events.extend(soroban.diagnostic_events.iter().cloned());
                apply_soroban_meta_ext(&soroban.ext, graph);
            }
        }
        TransactionMeta::V4(v4) => {
            if let Some(soroban) = &v4.soroban_meta {
                diag_events.extend(v4.diagnostic_events.iter().cloned());
                apply_soroban_meta_ext(&soroban.ext, graph);
            } else {
                diag_events.extend(v4.diagnostic_events.iter().cloned());
            }
        }
        _ => {}
    }
}

fn apply_soroban_meta_ext(ext: &SorobanTransactionMetaExt, graph: &mut CallGraph) {
    if let SorobanTransactionMetaExt::V1(v1) = ext {
        let total_res_fee = v1
            .total_non_refundable_resource_fee_charged
            .saturating_add(v1.total_refundable_resource_fee_charged)
            .max(0) as u64;
        if total_res_fee > 0 {
            graph.metadata.resource_fee_stroops = Some(total_res_fee);
        }
    }
}

fn reconstruct_from_diagnostic_events(
    events: &[DiagnosticEvent],
    tx_result_success: Option<bool>,
    graph: &mut CallGraph,
) {
    let mut call_stack: Vec<usize> = Vec::new(); // indices into graph.nodes
    let mut next_seq: usize = 1;
    let mut last_cpu_total: u64 = 0;

    for diag in events {
        let ev = &diag.event;
        let ContractEventBody::V0(body) = &ev.body;
        let topics = body.topics.as_slice();

        if ev.type_ == ContractEventType::Diagnostic {
            let first_sym = topics.first().and_then(scval_to_symbol);
            match first_sym.as_deref() {
                Some("fn_call") => {
                    let contract_id = topics
                        .get(1)
                        .and_then(scval_to_contract_id)
                        .or_else(|| {
                            ev.contract_id
                                .as_ref()
                                .map(|h| format!("{}", stellar_strkey::Contract(h.0 .0)))
                        })
                        .unwrap_or_else(|| "unknown".to_string());
                    let fn_name = topics
                        .get(2)
                        .and_then(scval_to_symbol)
                        .unwrap_or_else(|| "unknown".to_string());

                    let node_idx = graph.nodes.len();
                    let node_id = format!("n{node_idx}");
                    let depth = call_stack.len();
                    let kind = infer_contract_kind(&fn_name, &contract_id);

                    let args_preview = match &body.data {
                        ScVal::Void => None,
                        other => Some(format_scval_preview(other, 64)),
                    };

                    graph.nodes.push(GraphNode {
                        id: node_id.clone(),
                        contract_id: contract_id.clone(),
                        label: shorten_id(&contract_id),
                        function: Some(fn_name.clone()),
                        exported_functions: vec![],
                        args_preview,
                        return_preview: None,
                        status: NodeStatus::Success,
                        error: None,
                        depth,
                        kind,
                        fee: FeeBreakdown::default(),
                        source_location: None,
                        events: vec![],
                    });

                    if let Some(&parent_idx) = call_stack.last() {
                        let parent_id = graph.nodes[parent_idx].id.clone();
                        let call_kind = if kind == ContractKind::StellarAssetContract {
                            CallKind::SacToken
                        } else {
                            CallKind::DirectInvocation
                        };
                        graph.edges.push(GraphEdge {
                            id: format!("e{}", graph.edges.len()),
                            from: parent_id,
                            to: node_id,
                            function: fn_name,
                            sequence: next_seq,
                            call_kind,
                            is_failure_path: false,
                            source_location: None,
                            label: None,
                        });
                        next_seq += 1;
                    }

                    call_stack.push(node_idx);
                    continue;
                }
                Some("fn_return") => {
                    if let Some(frame_idx) = call_stack.pop() {
                        if let ScVal::Error(err) = &body.data {
                            let err_msg = format_sc_error(err);
                            graph.nodes[frame_idx].status = NodeStatus::Panicked;
                            if graph.nodes[frame_idx].error.is_none() {
                                graph.nodes[frame_idx].error = Some(err_msg.clone());
                            }
                            if graph.metadata.failure_summary.is_none() {
                                graph.metadata.failure_summary = Some(err_msg);
                            }
                        } else if !matches!(&body.data, ScVal::Void) {
                            graph.nodes[frame_idx].return_preview =
                                Some(format_scval_preview(&body.data, 48));
                        }
                    }
                    continue;
                }
                Some("core_metrics") => {
                    // Soroban core_metrics: topics = ["core_metrics", metric_name], data = U64
                    if let Some(metric_name) = topics.get(1).and_then(scval_to_symbol) {
                        if let ScVal::U64(val) = body.data {
                            if metric_name == "cpu_insn" {
                                let delta = val.saturating_sub(last_cpu_total);
                                last_cpu_total = val;
                                graph.metadata.total_cpu_insns = Some(val);
                                if let Some(&frame_idx) = call_stack.last() {
                                    let existing =
                                        graph.nodes[frame_idx].fee.cpu_insns.unwrap_or(0);
                                    graph.nodes[frame_idx].fee.cpu_insns = Some(existing + delta);
                                }
                            } else if metric_name == "mem_byte" {
                                graph.metadata.total_mem_bytes = Some(val);
                                if let Some(&frame_idx) = call_stack.last() {
                                    graph.nodes[frame_idx].fee.mem_bytes = Some(val);
                                }
                            }
                        }
                    }
                    continue;
                }
                Some("error") => {
                    let err_msg = format_scval_preview(&body.data, 96);
                    if let Some(&frame_idx) = call_stack.last() {
                        graph.nodes[frame_idx].status = NodeStatus::Panicked;
                        graph.nodes[frame_idx].error = Some(err_msg.clone());
                    }
                    graph.metadata.success = false;
                    if graph.metadata.failure_summary.is_none() {
                        graph.metadata.failure_summary = Some(err_msg);
                    }
                    continue;
                }
                _ => {}
            }

            // Catch any diagnostic event carrying an ScError in topics or data
            if let Some(err) = find_sc_error(topics, &body.data) {
                let err_msg = format_sc_error(&err);
                if let Some(&frame_idx) = call_stack.last() {
                    graph.nodes[frame_idx].status = NodeStatus::Panicked;
                    graph.nodes[frame_idx].error = Some(err_msg.clone());
                }
                graph.metadata.success = false;
                if graph.metadata.failure_summary.is_none() {
                    graph.metadata.failure_summary = Some(err_msg);
                }
            }
        } else if ev.type_ == ContractEventType::Contract {
            if let Some(&frame_idx) = call_stack.last() {
                let topic_strs: Vec<String> = topics
                    .iter()
                    .take(3)
                    .map(|t| format_scval_preview(t, 24))
                    .collect();
                let ev_summary = format!(
                    "{}: {}",
                    topic_strs.join("."),
                    format_scval_preview(&body.data, 32)
                );
                graph.nodes[frame_idx].events.push(ev_summary);
            }
        }
    }

    // Any frames still left on the stack never returned (transaction aborted/panicked).
    if !call_stack.is_empty() {
        graph.metadata.success = false;
        let deepest = *call_stack.last().unwrap();
        for (pos, &idx) in call_stack.iter().enumerate() {
            if idx == deepest || pos == call_stack.len() - 1 {
                if !graph.nodes[idx].status.is_error() {
                    graph.nodes[idx].status = NodeStatus::Panicked;
                    if graph.nodes[idx].error.is_none() {
                        graph.nodes[idx].error =
                            Some("Frame did not return (aborted/panicked)".to_string());
                    }
                }
            } else if !graph.nodes[idx].status.is_error() {
                graph.nodes[idx].status = NodeStatus::Failed;
            }
        }
    } else if tx_result_success != Some(false) {
        // Call stack unwound cleanly and the transaction did not fail: any error inside a
        // sub-frame was caught by its caller (e.g., `env.try_invoke_contract`).
        let mut saw_caught = false;
        for node in &mut graph.nodes {
            if node.status.is_error() {
                node.status = NodeStatus::CaughtError;
                saw_caught = true;
            }
        }
        if saw_caught {
            graph.metadata.success = true;
            graph.metadata.failure_summary = None;
        }
    }
}

fn find_sc_error(topics: &[ScVal], data: &ScVal) -> Option<ScError> {
    if let ScVal::Error(e) = data {
        return Some(e.clone());
    }
    for t in topics {
        if let ScVal::Error(e) = t {
            return Some(e.clone());
        }
    }
    None
}

fn reconstruct_from_invoke_ops(invoke_ops: &[&InvokeHostFunctionOp], graph: &mut CallGraph) {
    let mut seq = 1usize;
    let mut contract_to_node: HashMap<String, String> = HashMap::new();

    for op in invoke_ops {
        let root_idx = graph.nodes.len();
        let root_id = format!("n{root_idx}");

        let (contract_id, fn_name, kind, args_preview) = match &op.host_function {
            HostFunction::InvokeContract(args) => {
                let cid = sc_address_to_string(&args.contract_address);
                let fname = args.function_name.to_utf8_string_lossy();
                let k = infer_contract_kind(&fname, &cid);
                let preview = if args.args.is_empty() {
                    None
                } else {
                    let parts: Vec<String> = args
                        .args
                        .iter()
                        .take(3)
                        .map(|a| format_scval_preview(a, 24))
                        .collect();
                    Some(format!("[{}]", parts.join(", ")))
                };
                (cid, fname, k, preview)
            }
            HostFunction::CreateContract(_) | HostFunction::CreateContractV2(_) => (
                "deployer".to_string(),
                "create_contract".to_string(),
                ContractKind::Deployer,
                None,
            ),
            HostFunction::UploadContractWasm(_) => (
                "deployer".to_string(),
                "upload_wasm".to_string(),
                ContractKind::Deployer,
                None,
            ),
        };

        contract_to_node.insert(contract_id.clone(), root_id.clone());
        graph.nodes.push(GraphNode {
            id: root_id.clone(),
            contract_id: contract_id.clone(),
            label: shorten_id(&contract_id),
            function: Some(fn_name),
            exported_functions: vec![],
            args_preview,
            return_preview: None,
            status: if graph.metadata.success {
                NodeStatus::Success
            } else {
                NodeStatus::Failed
            },
            error: None,
            depth: 0,
            kind,
            fee: FeeBreakdown::default(),
            source_location: None,
            events: vec![],
        });

        for auth_entry in op.auth.iter() {
            walk_auth_invocation(
                &auth_entry.root_invocation,
                Some(&root_id),
                1,
                &mut seq,
                graph,
            );
        }
    }
}

fn walk_auth_invocation(
    inv: &SorobanAuthorizedInvocation,
    parent_id: Option<&str>,
    depth: usize,
    seq: &mut usize,
    graph: &mut CallGraph,
) {
    let (cid, fname, kind) = match &inv.function {
        SorobanAuthorizedFunction::ContractFn(args) => {
            let cid = sc_address_to_string(&args.contract_address);
            let fname = args.function_name.to_utf8_string_lossy();
            let k = infer_contract_kind(&fname, &cid);
            (cid, fname, k)
        }
        SorobanAuthorizedFunction::CreateContractHostFn(_)
        | SorobanAuthorizedFunction::CreateContractV2HostFn(_) => (
            "deployer".to_string(),
            "create_contract".to_string(),
            ContractKind::Deployer,
        ),
    };

    // Avoid duplicating the root node if auth root matches the parent already created.
    let current_id = if let Some(pid) = parent_id {
        if depth == 1 {
            if let Some(parent) = graph.nodes.iter().find(|n| n.id == pid) {
                if parent.contract_id == cid && parent.function.as_deref() == Some(&fname) {
                    pid.to_string()
                } else {
                    push_auth_node(graph, pid, &cid, &fname, depth, kind, seq)
                }
            } else {
                push_auth_node(graph, pid, &cid, &fname, depth, kind, seq)
            }
        } else {
            push_auth_node(graph, pid, &cid, &fname, depth, kind, seq)
        }
    } else {
        let id = format!("n{}", graph.nodes.len());
        graph.nodes.push(GraphNode {
            id: id.clone(),
            contract_id: cid.clone(),
            label: shorten_id(&cid),
            function: Some(fname),
            exported_functions: vec![],
            args_preview: None,
            return_preview: None,
            status: NodeStatus::Success,
            error: None,
            depth,
            kind,
            fee: FeeBreakdown::default(),
            source_location: None,
            events: vec![],
        });
        id
    };

    for sub in inv.sub_invocations.iter() {
        walk_auth_invocation(sub, Some(&current_id), depth + 1, seq, graph);
    }
}

fn push_auth_node(
    graph: &mut CallGraph,
    parent_id: &str,
    cid: &str,
    fname: &str,
    depth: usize,
    kind: ContractKind,
    seq: &mut usize,
) -> String {
    let id = format!("n{}", graph.nodes.len());
    graph.nodes.push(GraphNode {
        id: id.clone(),
        contract_id: cid.to_string(),
        label: shorten_id(cid),
        function: Some(fname.to_string()),
        exported_functions: vec![],
        args_preview: None,
        return_preview: None,
        status: NodeStatus::Success,
        error: None,
        depth,
        kind,
        fee: FeeBreakdown::default(),
        source_location: None,
        events: vec![],
    });
    graph.edges.push(GraphEdge {
        id: format!("e{}", graph.edges.len()),
        from: parent_id.to_string(),
        to: id.clone(),
        function: fname.to_string(),
        sequence: *seq,
        call_kind: CallKind::AuthSubInvocation,
        is_failure_path: false,
        source_location: None,
        label: None,
    });
    *seq += 1;
    id
}

fn infer_contract_kind(fn_name: &str, contract_id: &str) -> ContractKind {
    if contract_id == "deployer" {
        return ContractKind::Deployer;
    }
    if matches!(
        fn_name,
        "transfer" | "transfer_from" | "approve" | "balance" | "mint" | "burn" | "clawback"
    ) {
        ContractKind::StellarAssetContract
    } else {
        ContractKind::Contract
    }
}

use graph_core::{FeeAttributionSource, GraphMode, NodeStatus};
use stellar_xdr::{
    ContractCodeEntry, ContractCodeEntryExt, ContractDataDurability, ContractDataEntry,
    ContractEvent, ContractEventBody, ContractEventType, ContractEventV0, ContractExecutable,
    ContractId, DiagnosticEvent, ExtensionPoint, FeeBumpTransaction, FeeBumpTransactionEnvelope,
    FeeBumpTransactionExt, FeeBumpTransactionInnerTx, Hash, HostFunction, InnerTransactionResult,
    InnerTransactionResultExt, InnerTransactionResultPair, InnerTransactionResultResult,
    InvokeContractArgs, InvokeHostFunctionOp, LedgerEntryData, LedgerFootprint, Limits, Memo,
    MuxedAccount, Operation, OperationBody, Preconditions, ScAddress, ScContractInstance, ScError,
    ScSpecEntry, ScSpecFunctionInputV0, ScSpecFunctionV0, ScSpecTypeDef, ScSpecUdtErrorEnumCaseV0,
    ScSpecUdtErrorEnumV0, ScSymbol, ScVal, SequenceNumber, SorobanResources,
    SorobanTransactionData, SorobanTransactionDataExt, SorobanTransactionMeta,
    SorobanTransactionMetaExt, SorobanTransactionMetaExtV1, Transaction, TransactionEnvelope,
    TransactionExt, TransactionMeta, TransactionMetaV3, TransactionMetaV4, TransactionResult,
    TransactionResultExt, TransactionResultResult, TransactionV1Envelope, Uint256, WriteXdr,
};
use xdr_tracer::{
    decode_simulation, decode_transaction, enrich_graph_with_specs,
    extract_wasm_code_from_entry_xdr, extract_wasm_hash_from_instance_xdr,
    parse_wasm_contract_spec, RpcSimulateCost, RpcSimulateResponse,
};

fn contract_addr(seed: u8) -> ([u8; 32], ScAddress) {
    let bytes = [seed; 32];
    (bytes, ScAddress::Contract(ContractId(Hash(bytes))))
}

fn sym(s: &str) -> ScVal {
    ScVal::Symbol(ScSymbol(s.try_into().unwrap()))
}

fn diag_fn_call(contract_bytes: [u8; 32], fn_name: &str, args: Vec<ScVal>) -> DiagnosticEvent {
    DiagnosticEvent {
        in_successful_contract_call: true,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: Some(ContractId(Hash(contract_bytes))),
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![
                    sym("fn_call"),
                    ScVal::Bytes(contract_bytes.to_vec().try_into().unwrap()),
                    sym(fn_name),
                ]
                .try_into()
                .unwrap(),
                data: ScVal::Vec(Some(args.try_into().unwrap())),
            }),
        },
    }
}

fn diag_fn_return(fn_name: &str, ret: ScVal) -> DiagnosticEvent {
    DiagnosticEvent {
        in_successful_contract_call: true,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: None,
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![sym("fn_return"), sym(fn_name)].try_into().unwrap(),
                data: ret,
            }),
        },
    }
}

fn diag_cpu_metric(total_cpu: u64) -> DiagnosticEvent {
    DiagnosticEvent {
        in_successful_contract_call: true,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: None,
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![sym("core_metrics"), sym("cpu_insn")]
                    .try_into()
                    .unwrap(),
                data: ScVal::U64(total_cpu),
            }),
        },
    }
}

fn diag_error(contract_bytes: [u8; 32], code: u32) -> DiagnosticEvent {
    DiagnosticEvent {
        in_successful_contract_call: false,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: Some(ContractId(Hash(contract_bytes))),
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![sym("error"), ScVal::Error(ScError::Contract(code))]
                    .try_into()
                    .unwrap(),
                data: ScVal::Error(ScError::Contract(code)),
            }),
        },
    }
}

fn sample_envelope(root_addr: ScAddress) -> TransactionEnvelope {
    let op = Operation {
        source_account: None,
        body: OperationBody::InvokeHostFunction(InvokeHostFunctionOp {
            host_function: HostFunction::InvokeContract(InvokeContractArgs {
                contract_address: root_addr,
                function_name: ScSymbol("swap".try_into().unwrap()),
                args: vec![ScVal::U64(1000)].try_into().unwrap(),
            }),
            auth: vec![].try_into().unwrap(),
        }),
    };

    let tx = Transaction {
        source_account: MuxedAccount::Ed25519(Uint256([0; 32])),
        fee: 5000,
        seq_num: SequenceNumber(1),
        cond: Preconditions::None,
        memo: Memo::None,
        operations: vec![op].try_into().unwrap(),
        ext: TransactionExt::V1(SorobanTransactionData {
            ext: SorobanTransactionDataExt::V0,
            resources: SorobanResources {
                footprint: LedgerFootprint {
                    read_only: vec![].try_into().unwrap(),
                    read_write: vec![].try_into().unwrap(),
                },
                instructions: 100_000,
                disk_read_bytes: 512,
                write_bytes: 256,
            },
            resource_fee: 4000,
        }),
    };

    TransactionEnvelope::Tx(TransactionV1Envelope {
        tx,
        signatures: vec![].try_into().unwrap(),
    })
}

#[test]
fn reconstructs_multi_hop_success_with_exact_fee_attribution() {
    let (dex_b, dex_addr) = contract_addr(1);
    let (oracle_b, _) = contract_addr(2);
    let (vault_b, _) = contract_addr(3);
    let (sac_b, _) = contract_addr(4);

    let env = sample_envelope(dex_addr);
    let events = vec![
        diag_fn_call(dex_b, "swap", vec![ScVal::U64(1000)]),
        diag_cpu_metric(1000),
        diag_fn_call(oracle_b, "get_price", vec![]),
        diag_cpu_metric(3000), // oracle used 2000
        diag_fn_return("get_price", ScVal::U64(42)),
        diag_fn_call(vault_b, "withdraw", vec![ScVal::U64(42)]),
        diag_cpu_metric(6000), // vault used 3000
        diag_fn_call(sac_b, "transfer", vec![ScVal::U64(42)]),
        diag_cpu_metric(10000), // sac used 4000
        diag_fn_return("transfer", ScVal::Void),
        diag_fn_return("withdraw", ScVal::Void),
        diag_fn_return("swap", ScVal::U64(42)),
    ];

    let meta = TransactionMeta::V3(TransactionMetaV3 {
        ext: ExtensionPoint::V0,
        tx_changes_before: vec![].try_into().unwrap(),
        operations: vec![].try_into().unwrap(),
        tx_changes_after: vec![].try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMeta {
            ext: SorobanTransactionMetaExt::V1(SorobanTransactionMetaExtV1 {
                ext: ExtensionPoint::V0,
                total_non_refundable_resource_fee_charged: 3000,
                total_refundable_resource_fee_charged: 1000,
                rent_fee_charged: 200,
            }),
            events: vec![].try_into().unwrap(),
            return_value: ScVal::U64(42),
            diagnostic_events: events.try_into().unwrap(),
        }),
    });

    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();
    let meta_b64 = meta.to_xdr_base64(Limits::none()).unwrap();

    let graph = decode_transaction(
        &env_b64,
        Some(&meta_b64),
        None,
        &[],
        Some("abcdef123456"),
        Some("testnet"),
        Some(12345),
    )
    .unwrap();

    assert_eq!(graph.mode, GraphMode::LiveTransaction);
    assert!(graph.metadata.success);
    assert_eq!(graph.nodes.len(), 4);
    assert_eq!(graph.edges.len(), 3);

    assert_eq!(graph.nodes[0].function.as_deref(), Some("swap"));
    assert_eq!(graph.nodes[1].function.as_deref(), Some("get_price"));
    assert_eq!(graph.nodes[2].function.as_deref(), Some("withdraw"));
    assert_eq!(graph.nodes[3].function.as_deref(), Some("transfer"));

    // Exact CPU attribution: 1000, 2000, 3000, 4000 out of 10000 -> 10%, 20%, 30%, 40% of 4000 stroops
    assert_eq!(
        graph.nodes[0].fee.source,
        FeeAttributionSource::ExactMetrics
    );
    assert_eq!(graph.nodes[0].fee.fee_stroops, Some(400));
    assert_eq!(graph.nodes[1].fee.fee_stroops, Some(800));
    assert_eq!(graph.nodes[2].fee.fee_stroops, Some(1200));
    assert_eq!(graph.nodes[3].fee.fee_stroops, Some(1600));
}

#[test]
fn pinpoints_panicked_contract_and_marks_failure_path() {
    let (dex_b, dex_addr) = contract_addr(1);
    let (oracle_b, _) = contract_addr(2);
    let (vault_b, _) = contract_addr(3);
    let (sac_b, _) = contract_addr(4);

    let env = sample_envelope(dex_addr);
    let events = vec![
        diag_fn_call(dex_b, "swap", vec![]),
        diag_fn_call(oracle_b, "get_price", vec![]),
        diag_fn_return("get_price", ScVal::U64(42)),
        diag_fn_call(vault_b, "withdraw", vec![]),
        diag_fn_call(sac_b, "transfer", vec![]),
        diag_error(sac_b, 10), // SAC panics with ContractError(#10), no fn_return follows
    ];

    let meta = TransactionMeta::V3(TransactionMetaV3 {
        ext: ExtensionPoint::V0,
        tx_changes_before: vec![].try_into().unwrap(),
        operations: vec![].try_into().unwrap(),
        tx_changes_after: vec![].try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMeta {
            ext: SorobanTransactionMetaExt::V0,
            events: vec![].try_into().unwrap(),
            return_value: ScVal::Void,
            diagnostic_events: events.try_into().unwrap(),
        }),
    });

    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();
    let meta_b64 = meta.to_xdr_base64(Limits::none()).unwrap();

    let graph = decode_transaction(&env_b64, Some(&meta_b64), None, &[], None, None, None).unwrap();

    assert!(!graph.metadata.success);
    assert_eq!(graph.nodes[0].status, NodeStatus::Failed); // dex
    assert_eq!(graph.nodes[1].status, NodeStatus::Success); // oracle returned cleanly
    assert_eq!(graph.nodes[2].status, NodeStatus::Failed); // vault
    assert_eq!(graph.nodes[3].status, NodeStatus::Panicked); // sac panicked!
    assert_eq!(graph.nodes[3].error.as_deref(), Some("ContractError(#10)"));

    // Failure path: dex->vault and vault->sac are true; dex->oracle is false
    assert!(!graph.edges[0].is_failure_path);
    assert!(graph.edges[1].is_failure_path);
    assert!(graph.edges[2].is_failure_path);
}

#[test]
fn falls_back_to_authorized_envelope_when_no_meta_provided() {
    let (_, dex_addr) = contract_addr(1);
    let env = sample_envelope(dex_addr);
    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();

    let graph = decode_transaction(&env_b64, None, None, &[], None, None, None).unwrap();
    assert_eq!(graph.mode, GraphMode::AuthorizedEnvelope);
    assert_eq!(graph.nodes.len(), 1);
    assert_eq!(graph.nodes[0].function.as_deref(), Some("swap"));

    // Ensure unused ContractExecutable import warning doesn't happen
    let _ = std::any::type_name::<ContractExecutable>();
}

#[test]
fn handles_try_invoke_contract_caught_error() {
    let (dex_b, dex_addr) = contract_addr(1);
    let (oracle_b, _) = contract_addr(2);

    let env = sample_envelope(dex_addr);
    let events = vec![
        diag_fn_call(dex_b, "swap", vec![ScVal::U64(1000)]),
        diag_fn_call(oracle_b, "get_price", vec![]),
        diag_error(oracle_b, 7),
        diag_fn_return("get_price", ScVal::Error(ScError::Contract(7))),
        diag_fn_return("swap", ScVal::U64(42)),
    ];

    let meta = TransactionMeta::V3(TransactionMetaV3 {
        ext: ExtensionPoint::V0,
        tx_changes_before: vec![].try_into().unwrap(),
        operations: vec![].try_into().unwrap(),
        tx_changes_after: vec![].try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMeta {
            ext: SorobanTransactionMetaExt::V0,
            events: vec![].try_into().unwrap(),
            return_value: ScVal::U64(42),
            diagnostic_events: events.try_into().unwrap(),
        }),
    });

    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();
    let meta_b64 = meta.to_xdr_base64(Limits::none()).unwrap();

    let graph = decode_transaction(&env_b64, Some(&meta_b64), None, &[], None, None, None).unwrap();

    assert!(graph.metadata.success);
    assert!(graph.metadata.failure_summary.is_none());
    assert_eq!(graph.nodes[0].status, NodeStatus::Success);
    assert_eq!(graph.nodes[1].status, NodeStatus::CaughtError);
    assert_eq!(graph.nodes[1].error.as_deref(), Some("ContractError(#7)"));
    assert!(!graph.edges[0].is_failure_path);
}

#[test]
fn enriches_graph_from_wasm_contract_spec() {
    let (dex_b, dex_addr) = contract_addr(1);
    let env = sample_envelope(dex_addr);
    let events = vec![
        diag_fn_call(
            dex_b,
            "swap",
            vec![
                ScVal::U64(1000),
                ScVal::Symbol(ScSymbol("USDC".try_into().unwrap())),
            ],
        ),
        diag_error(dex_b, 10),
    ];

    let meta = TransactionMeta::V3(TransactionMetaV3 {
        ext: ExtensionPoint::V0,
        tx_changes_before: vec![].try_into().unwrap(),
        operations: vec![].try_into().unwrap(),
        tx_changes_after: vec![].try_into().unwrap(),
        soroban_meta: Some(SorobanTransactionMeta {
            ext: SorobanTransactionMetaExt::V0,
            events: vec![].try_into().unwrap(),
            return_value: ScVal::Void,
            diagnostic_events: events.try_into().unwrap(),
        }),
    });

    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();
    let meta_b64 = meta.to_xdr_base64(Limits::none()).unwrap();
    let mut graph =
        decode_transaction(&env_b64, Some(&meta_b64), None, &[], None, None, None).unwrap();

    // Build a minimal valid WASM binary with a `contractspecv0` custom section
    let fn_entry = ScSpecEntry::FunctionV0(ScSpecFunctionV0 {
        doc: Default::default(),
        name: ScSymbol("swap".try_into().unwrap()),
        inputs: vec![
            ScSpecFunctionInputV0 {
                doc: Default::default(),
                name: "amount".try_into().unwrap(),
                type_: ScSpecTypeDef::U64,
            },
            ScSpecFunctionInputV0 {
                doc: Default::default(),
                name: "token".try_into().unwrap(),
                type_: ScSpecTypeDef::Symbol,
            },
        ]
        .try_into()
        .unwrap(),
        outputs: vec![].try_into().unwrap(),
    });
    let err_entry = ScSpecEntry::UdtErrorEnumV0(ScSpecUdtErrorEnumV0 {
        doc: Default::default(),
        lib: Default::default(),
        name: "Error".try_into().unwrap(),
        cases: vec![ScSpecUdtErrorEnumCaseV0 {
            doc: Default::default(),
            name: "InsufficientBalance".try_into().unwrap(),
            value: 10,
        }]
        .try_into()
        .unwrap(),
    });

    let mut spec_xdr = fn_entry.to_xdr(Limits::none()).unwrap();
    spec_xdr.extend(err_entry.to_xdr(Limits::none()).unwrap());

    let sec_name = b"contractspecv0";
    let mut section_payload = vec![sec_name.len() as u8];
    section_payload.extend_from_slice(sec_name);
    section_payload.extend_from_slice(&spec_xdr);

    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    wasm.push(0); // custom section id
    let mut rem = section_payload.len();
    loop {
        let mut byte = (rem & 0x7f) as u8;
        rem >>= 7;
        if rem != 0 {
            byte |= 0x80;
        }
        wasm.push(byte);
        if rem == 0 {
            break;
        }
    }
    wasm.extend_from_slice(&section_payload);

    let spec = parse_wasm_contract_spec(&wasm).unwrap();
    let mut specs = std::collections::HashMap::new();
    specs.insert(graph.nodes[0].contract_id.clone(), spec);

    enrich_graph_with_specs(&mut graph, &specs);

    assert_eq!(
        graph.nodes[0].args_preview.as_deref(),
        Some("[amount=1000, token=USDC]")
    );
    assert_eq!(
        graph.nodes[0].error.as_deref(),
        Some("ContractError(#10: InsufficientBalance)")
    );
}

#[test]
fn decodes_simulate_transaction_response() {
    let (dex_b, dex_addr) = contract_addr(1);
    let env = sample_envelope(dex_addr);
    let env_b64 = env.to_xdr_base64(Limits::none()).unwrap();

    let ev_b64 = diag_fn_call(dex_b, "swap", vec![ScVal::U64(500)])
        .to_xdr_base64(Limits::none())
        .unwrap();
    let ret_b64 = diag_fn_return("swap", ScVal::Void)
        .to_xdr_base64(Limits::none())
        .unwrap();

    let sim = RpcSimulateResponse {
        latest_ledger: Some(12345),
        events: vec![ev_b64, ret_b64],
        error: None,
        min_resource_fee: Some("2500".to_string()),
        cost: Some(RpcSimulateCost {
            cpu_insns: Some("400000".to_string()),
            mem_bytes: Some("1024".to_string()),
        }),
    };

    let graph = decode_simulation(&env_b64, &sim, Some("testnet")).unwrap();
    assert_eq!(graph.mode, GraphMode::LiveTransaction);
    assert!(graph.metadata.success);
    assert_eq!(graph.metadata.ledger, Some(12345));
    assert_eq!(graph.metadata.resource_fee_stroops, Some(2500));
    assert_eq!(graph.metadata.total_cpu_insns, Some(400_000));
    assert_eq!(graph.nodes[0].fee.fee_stroops, Some(2500));
}

#[test]
fn extracts_wasm_hash_and_code_from_ledger_entries() {
    let (_, contract_addr) = contract_addr(9);
    let wasm_hash = Hash([7u8; 32]);
    let instance_entry = LedgerEntryData::ContractData(ContractDataEntry {
        ext: ExtensionPoint::V0,
        contract: contract_addr,
        key: ScVal::LedgerKeyContractInstance,
        durability: ContractDataDurability::Persistent,
        val: ScVal::ContractInstance(ScContractInstance {
            executable: ContractExecutable::Wasm(wasm_hash.clone()),
            storage: None,
        }),
    });
    let instance_b64 = instance_entry.to_xdr_base64(Limits::none()).unwrap();
    let parsed_hash = extract_wasm_hash_from_instance_xdr(&instance_b64).unwrap();
    assert_eq!(parsed_hash, Some(wasm_hash.clone()));

    let fake_wasm = b"\0asm\x01\0\0\0".to_vec();
    let code_entry = LedgerEntryData::ContractCode(ContractCodeEntry {
        ext: ContractCodeEntryExt::V0,
        hash: wasm_hash,
        code: fake_wasm.clone().try_into().unwrap(),
    });
    let code_b64 = code_entry.to_xdr_base64(Limits::none()).unwrap();
    let parsed_code = extract_wasm_code_from_entry_xdr(&code_b64).unwrap();
    assert_eq!(parsed_code, Some(fake_wasm));
}

#[test]
fn decodes_transaction_meta_v4_with_contract_events_and_fee_bump() {
    let (dex_b, dex_addr) = contract_addr(1);
    let (vault_b, _) = contract_addr(2);

    let TransactionEnvelope::Tx(inner_v1) = sample_envelope(dex_addr) else {
        unreachable!();
    };
    let fee_bump_env = TransactionEnvelope::TxFeeBump(FeeBumpTransactionEnvelope {
        tx: FeeBumpTransaction {
            fee_source: MuxedAccount::Ed25519(Uint256([9u8; 32])),
            fee: 5000,
            inner_tx: FeeBumpTransactionInnerTx::Tx(inner_v1),
            ext: FeeBumpTransactionExt::V0,
        },
        signatures: vec![].try_into().unwrap(),
    });

    let contract_ev = DiagnosticEvent {
        in_successful_contract_call: true,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: Some(ContractId(Hash(vault_b))),
            type_: ContractEventType::Contract,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![sym("deposit"), sym("USDC")].try_into().unwrap(),
                data: ScVal::U64(1000),
            }),
        },
    };
    let mem_ev = DiagnosticEvent {
        in_successful_contract_call: true,
        event: ContractEvent {
            ext: ExtensionPoint::V0,
            contract_id: None,
            type_: ContractEventType::Diagnostic,
            body: ContractEventBody::V0(ContractEventV0 {
                topics: vec![sym("core_metrics"), sym("mem_byte")]
                    .try_into()
                    .unwrap(),
                data: ScVal::U64(4096),
            }),
        },
    };

    let meta_v4 = TransactionMeta::V4(TransactionMetaV4 {
        diagnostic_events: vec![
            diag_fn_call(dex_b, "swap", vec![ScVal::U64(1000)]),
            diag_fn_call(vault_b, "deposit", vec![]),
            contract_ev,
            mem_ev,
            diag_cpu_metric(300_000),
            diag_fn_return("deposit", ScVal::Void),
            diag_cpu_metric(500_000),
            diag_fn_return("swap", ScVal::Void),
        ]
        .try_into()
        .unwrap(),
        ..Default::default()
    });

    let tx_result = TransactionResult {
        fee_charged: 3200,
        result: TransactionResultResult::TxFeeBumpInnerSuccess(InnerTransactionResultPair {
            transaction_hash: Hash([0u8; 32]),
            result: InnerTransactionResult {
                fee_charged: 3200,
                result: InnerTransactionResultResult::TxSuccess(vec![].try_into().unwrap()),
                ext: InnerTransactionResultExt::V0,
            },
        }),
        ext: TransactionResultExt::V0,
    };

    let env_b64 = fee_bump_env.to_xdr_base64(Limits::none()).unwrap();
    let meta_b64 = meta_v4.to_xdr_base64(Limits::none()).unwrap();
    let res_b64 = tx_result.to_xdr_base64(Limits::none()).unwrap();

    let graph = decode_transaction(
        &env_b64,
        Some(&meta_b64),
        Some(&res_b64),
        &[],
        None,
        Some("mainnet"),
        Some(55_000_000),
    )
    .unwrap();

    assert!(graph.metadata.success);
    assert_eq!(graph.metadata.total_fee_stroops, Some(3200));
    assert_eq!(graph.metadata.total_mem_bytes, Some(4096));
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.nodes[1].fee.mem_bytes, Some(4096));
    assert_eq!(graph.nodes[1].events, vec!["deposit.USDC: 1000"]);

    let truncated = graph.truncate_depth(0);
    assert_eq!(truncated.nodes.len(), 1);
    assert!(truncated.edges.is_empty());
}

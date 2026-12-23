use std::fs;

use graph_core::{CallKind, GraphMode};
use static_analyzer::analyze_workspace;
use tempfile::TempDir;

#[test]
fn analyzes_multi_contract_soroban_workspace() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    fs::write(
        root.join("Cargo.toml"),
        r#"[workspace]
resolver = "2"
members = ["contracts/dex", "contracts/oracle", "contracts/vault"]
"#,
    )
    .unwrap();

    // dex crate
    let dex_src = root.join("contracts/dex/src");
    fs::create_dir_all(&dex_src).unwrap();
    fs::write(
        root.join("contracts/dex/Cargo.toml"),
        r#"[package]
name = "dex"
version = "0.1.0"
edition = "2021"

[dependencies]
soroban-sdk = "22.0.0"
"#,
    )
    .unwrap();
    fs::write(
        dex_src.join("lib.rs"),
        r#"
use soroban_sdk::{contract, contractimpl, token, Address, Env, Symbol, Vec};

mod oracle_client {
    soroban_sdk::contractimport!(file = "../oracle/target/wasm32-unknown-unknown/release/oracle.wasm");
}

#[contract]
pub struct DexContract;

#[contractimpl]
impl DexContract {
    pub fn swap(env: Env, oracle_id: Address, vault_id: Address, token_id: Address) {
        let oracle = oracle_client::Client::new(&env, &oracle_id);
        let _p = oracle.get_price(&token_id);

        let tok = token::Client::new(&env, &token_id);
        tok.transfer(&env.current_contract_address(), &vault_id, &100);

        env.invoke_contract::<()>(&vault_id, &Symbol::new(&env, "deposit"), Vec::new(&env));
    }
}
"#,
    )
    .unwrap();

    // oracle crate
    let oracle_src = root.join("contracts/oracle/src");
    fs::create_dir_all(&oracle_src).unwrap();
    fs::write(
        root.join("contracts/oracle/Cargo.toml"),
        r#"[package]
name = "oracle"
version = "0.1.0"
edition = "2021"

[dependencies]
soroban-sdk = "22.0.0"
"#,
    )
    .unwrap();
    fs::write(
        oracle_src.join("lib.rs"),
        r#"
use soroban_sdk::{contract, contractimpl, Address, Env};

#[contract]
pub struct OracleContract;

#[contractimpl]
impl OracleContract {
    pub fn get_price(_env: Env, _token: Address) -> u64 {
        42
    }
}
"#,
    )
    .unwrap();

    // vault crate
    let vault_src = root.join("contracts/vault/src");
    fs::create_dir_all(&vault_src).unwrap();
    fs::write(
        root.join("contracts/vault/Cargo.toml"),
        r#"[package]
name = "vault"
version = "0.1.0"
edition = "2021"

[dependencies]
soroban-sdk = "22.0.0"
"#,
    )
    .unwrap();
    fs::write(
        vault_src.join("lib.rs"),
        r#"
use soroban_sdk::{contract, contractimpl, Env};

#[contract]
pub struct VaultContract;

#[contractimpl]
impl VaultContract {
    pub fn deposit(_env: Env) {}
}
"#,
    )
    .unwrap();

    let graph = analyze_workspace(root).unwrap();
    assert_eq!(graph.mode, GraphMode::StaticWorkspace);

    // Expect dex, oracle, vault, plus SAC (Token)
    let node_ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(node_ids.contains(&"dex"));
    assert!(node_ids.contains(&"oracle"));
    assert!(node_ids.contains(&"vault"));
    assert!(node_ids.contains(&"SAC (Token)"));

    let dex_node = graph.nodes.iter().find(|n| n.id == "dex").unwrap();
    assert_eq!(dex_node.exported_functions, vec!["swap"]);
    assert_eq!(dex_node.depth, 0);

    // Check edges from dex
    assert!(graph
        .edges
        .iter()
        .any(|e| e.from == "dex" && e.to == "oracle" && e.function == "get_price"));
    assert!(graph.edges.iter().any(|e| {
        e.from == "dex"
            && e.to == "SAC (Token)"
            && e.function == "transfer"
            && e.call_kind == CallKind::SacToken
    }));
    assert!(graph.edges.iter().any(|e| {
        e.from == "dex" && e.function == "deposit" && e.call_kind == CallKind::InvokeContract
    }));
}

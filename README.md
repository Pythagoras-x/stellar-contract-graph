# stellar-contract-graph

Cross-contract call graph visualiser for **Soroban** (Stellar Smart Contracts).

Reconstructs dynamic nested call trees from live/archived Soroban transactions or raw XDR (`DiagnosticEvent`s + `SorobanAuthorizedInvocation`s) and performs static cross-contract dependency analysis across Soroban Cargo workspaces (like `cargo-depgraph`, built for Soroban).

## Features

- **Live Transaction & XDR Tracing**
  - Reconstructs exact multi-hop call trees (`DEX → Oracle → Vault → SAC`) from `DiagnosticEvent`s (`fn_call`, `fn_return`, `core_metrics`, `error`).
  - Falls back to `SorobanAuthorizedInvocation` sub-invocations when only an unsigned/unsubmitted `TransactionEnvelope` XDR is provided.
  - **Failure Point Highlighting**: Pinpoints the panicked/failed contract frame, captures the error (`ContractError(#...)`, `WasmVmError`, etc.), and highlights the failure path from root to panic.
  - **Per-Node Fee & Resource Attribution**: Uses exact `core_metrics` (`cpu_insn` / `mem_byte`) deltas when available, or proportional attribution from `SorobanTransactionData` / `SorobanTransactionMetaExtV1`.
- **Workspace Static Analysis (`workspace` / `--manifest-path`)**
  - Discovers Soroban contract crates (`#[contract]`, `#[contractimpl]`) via `cargo_metadata` and `syn` AST parsing.
  - Tracks `soroban_sdk::contractimport!`, `<Client>::new(&env, &id)` calls, `env.invoke_contract(...)`, and Stellar Asset Contract (`token::Client` / `StellarAssetClient`) calls.
  - Detects dependency cycles (`--strict-cycles` for CI).
- **Multiple Output Formats**
  - `mermaid` — Styled Mermaid `flowchart`
  - `dot` — Graphviz `digraph` with HTML-like node tables
  - `svg` — Standalone dark-mode vector diagram (built-in layered DAG layout, no external `dot` binary required)
  - `html` — Self-contained interactive viewer with pan/zoom and a click-to-inspect node details panel
  - `json` — Machine-readable `CallGraph` IR

## Installation

```bash
cargo install --path crates/cli
```

## Usage

### Trace a live transaction on Testnet / Mainnet

```bash
stellar-contract-graph tx <TX_HASH> --network testnet --format html --out call-graph.html
stellar-contract-graph --tx <TX_HASH> --network mainnet --format mermaid
```

### Decode raw base64 XDR offline

```bash
stellar-contract-graph --xdr <ENVELOPE_B64> --meta-xdr <META_B64> --format svg --out tx.svg
```

### Static cross-contract dependency graph for a Cargo workspace

```bash
stellar-contract-graph workspace ./my-soroban-workspace --format mermaid
stellar-contract-graph --manifest-path ./Cargo.toml --format svg --out deps.svg --strict-cycles
```

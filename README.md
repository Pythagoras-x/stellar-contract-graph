# stellar-contract-graph

[![CI](https://github.com/Pythagoras-x/stellar-contract-graph/actions/workflows/ci.yml/badge.svg)](https://github.com/Pythagoras-x/stellar-contract-graph/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

Cross-contract call graph visualiser for **Stellar Soroban**.

When a Soroban transaction spans multiple contracts — such as a DEX swap calling a price oracle, a vault, and a Stellar Asset Contract (SAC) — `stellar-contract-graph` reconstructs the full nested call tree from live RPC data or raw XDR, highlights the exact contract and error where execution panicked, and attributes resource fees per node. It also statically analyzes multi-contract Cargo workspaces (like `cargo-depgraph`, built for Soroban) to map cross-contract dependencies before deployment.

---

## Table of Contents

- [Features](#features)
- [Installation](#installation)
- [Quick Start](#quick-start)
- [CLI Overview](#cli-overview)
- [Output Formats](#output-formats)
- [Architecture](#architecture)
- [Documentation](#documentation)
- [Development & Testing](#development--testing)
- [License](#license)

---

## Features

- **Live Transaction Tracing (`tx` / `--tx`)**
  - Queries Soroban RPC (`getTransaction`) on `testnet`, `mainnet`, `futurenet`, `local`, or any custom `--rpc-url`.
  - Walks `DiagnosticEvent`s (`fn_call`, `fn_return`, `core_metrics`, `error`, and contract events) to reconstruct the dynamic call tree, including read-only calls that do not require authorization.
  - Falls back to `SorobanAuthorizedInvocation` (`sub_invocations`) when only an unsigned or unsubmitted `TransactionEnvelope` XDR is available.
- **Failure Point & Path Highlighting**
  - Pinpoints the deepest unreturned or error-emitting frame as `Panicked`, marks ancestor frames as `Failed`, and highlights the root-to-panic call path across Mermaid, DOT, SVG, and HTML outputs.
- **Per-Node Fee & Resource Attribution**
  - Computes exact CPU instruction deltas and fee shares (`ExactMetrics`) when `core_metrics` diagnostic events are present, or distributes transaction-level resource fees (`ProportionalEstimate`) across the call tree.
- **Workspace Static Analysis (`workspace` / `--manifest-path`)**
  - Discovers Soroban crates (`#[contract]`, `#[contractimpl]`) via `cargo_metadata` and parses Rust ASTs with `syn`.
  - Extracts cross-contract edges from `soroban_sdk::contractimport!`, `<Client>::new(&env, &id)`, `env.invoke_contract` / `env.try_invoke_contract`, and SAC (`token::Client` / `StellarAssetClient`) calls.
  - Detects dependency cycles and supports `--strict-cycles` for CI gates.
- **Five Output Formats**
  - `mermaid`, `dot`, `svg`, `html` (self-contained interactive viewer with pan/zoom and node inspector), and `json`.

---

## Installation

### From GitHub

```bash
cargo install --git https://github.com/Pythagoras-x/stellar-contract-graph --bin stellar-contract-graph
```

### From Local Source

```bash
git clone https://github.com/Pythagoras-x/stellar-contract-graph.git
cd stellar-contract-graph
cargo install --path crates/cli
```

---

## Quick Start

### 1. Trace a live Soroban transaction

```bash
# Output an interactive HTML viewer with pan/zoom and click-to-inspect details
stellar-contract-graph tx <TX_HASH> --network testnet --format html --out call-graph.html

# Output Mermaid directly to stdout
stellar-contract-graph --tx <TX_HASH> --network mainnet --format mermaid
```

Example Mermaid output for a failing multi-hop call (`DEX -> Vault -> SAC` panic):

```mermaid
flowchart TD
    n0["CDEX1...1111::swap()<br/>args: [1000, 'USDC']<br/>fee: 1200 stroops (28.6%)"]
    n1["CSAC2...2222::transfer()<br/>[SAC Token]<br/>fee: 3000 stroops (71.4%)<br/>ERR: ContractError(#10)"]
    n0 ==>|"#1 transfer"| n1

    classDef err fill:#fef2f2,stroke:#ef4444,color:#991b1b,stroke-width:3px;
    classDef panic fill:#dc2626,stroke:#7f1d1d,color:#ffffff,stroke-width:3px;
    class n0 err;
    class n1 panic;
    linkStyle 0 stroke:#dc2626,stroke-width:3px;
```

### 2. Decode raw base64 XDR offline

```bash
stellar-contract-graph \
  --xdr <ENVELOPE_BASE64> \
  --meta-xdr <META_BASE64> \
  --result-xdr <RESULT_BASE64> \
  --format svg \
  --out tx.svg
```

If `--meta-xdr` is omitted, `stellar-contract-graph` decodes the `SorobanAuthorizedInvocation` tree from `--xdr` (`AuthorizedEnvelope` mode).

### 3. Statically analyze a Soroban Cargo workspace

```bash
# Analyze the workspace in the current directory
stellar-contract-graph workspace . --format svg --out deps.svg

# Enforce no circular cross-contract dependencies in CI
stellar-contract-graph --manifest-path ./Cargo.toml --format json --strict-cycles
```

### 4. Pipe DOT output to Graphviz

```bash
stellar-contract-graph tx <TX_HASH> --format dot | dot -Tpng -o call-graph.png
```

---

## CLI Overview

```text
stellar-contract-graph [OPTIONS] [COMMAND]

Commands:
  tx         Trace a live Soroban transaction by hash or raw XDR
  workspace  Statically analyze cross-contract calls in a Soroban Cargo workspace
  help       Print help
```

| Flag | Default | Description |
| :--- | :--- | :--- |
| `--tx <HASH>` | — | 64-char hex transaction hash to fetch from Soroban RPC |
| `--xdr <BASE64>` | — | Base64-encoded `TransactionEnvelope` XDR (offline mode) |
| `--meta-xdr <BASE64>` | — | Base64-encoded `TransactionMeta` XDR (used with `--xdr`) |
| `--result-xdr <BASE64>` | — | Base64-encoded `TransactionResult` XDR (used with `--xdr`) |
| `--manifest-path <PATH>` | — | Path to workspace `Cargo.toml` or directory |
| `--network <NETWORK>` | `testnet` | `testnet`, `mainnet`, `futurenet`, or `local` |
| `--rpc-url <URL>` | — | Custom Soroban RPC URL (overrides `--network`) |
| `-f, --format <FORMAT>` | `mermaid` | `mermaid`, `dot`, `svg`, `html`, or `json` |
| `-d, --direction <DIR>` | `td` | `td` (top-down) or `lr` (left-right) |
| `-o, --out <FILE>` | stdout | Write rendered output to a file |
| `--max-depth <N>` | — | Truncate graph to nodes with `depth <= N` |
| `--no-fees` | `false` | Hide fee/CPU attribution on nodes |
| `--no-args` | `false` | Hide argument previews on nodes |
| `--strict-cycles` | `false` | Exit non-zero if dependency cycles are found |

See [docs/cli-reference.md](docs/cli-reference.md) for the full CLI manual.

---

## Output Formats

| Format | Best For | External Dependencies |
| :--- | :--- | :--- |
| `mermaid` | GitHub/GitLab Markdown, Notion, PR comments | None |
| `dot` | Graphviz pipelines (`dot -Tpng`, `dot -Tpdf`) | Graphviz (optional) |
| `svg` | Vector diagrams, docs, VS Code preview | None (built-in layout engine) |
| `html` | Interactive debugging (pan/zoom, node inspector) | None (self-contained HTML) |
| `json` | CI tooling, custom dashboards, scripting | None |

---

## Architecture

The project is organized as a 5-crate Rust workspace:

| Crate | Path | Responsibility |
| :--- | :--- | :--- |
| `graph-core` | [crates/graph-core](crates/graph-core) | `CallGraph` IR, failure-path backtracking, fee attribution, cycle detection |
| `xdr-tracer` | [crates/xdr-tracer](crates/xdr-tracer) | Soroban RPC client, XDR decoding, `DiagnosticEvent` call-stack reconstruction |
| `static-analyzer` | [crates/static-analyzer](crates/static-analyzer) | `cargo_metadata` + `syn` AST analyzer for Soroban workspaces |
| `renderers` | [crates/renderers](crates/renderers) | Built-in layered DAG layout + Mermaid, DOT, SVG, HTML, JSON renderers |
| `stellar-contract-graph` | [crates/cli](crates/cli) | `clap` CLI binary |

See [docs/architecture.md](docs/architecture.md) for deep technical details.

---

## Documentation

- [Architecture & Internals](docs/architecture.md)
- [CLI Reference](docs/cli-reference.md)

---

## Development & Testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

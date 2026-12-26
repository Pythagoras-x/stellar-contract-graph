# stellar-contract-graph

[![CI](https://github.com/Pythagoras-x/stellar-contract-graph/actions/workflows/ci.yml/badge.svg)](https://github.com/Pythagoras-x/stellar-contract-graph/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/rust-edition%202021-orange.svg)](https://www.rust-lang.org/)
[![Soroban XDR](https://img.shields.io/badge/stellar--xdr-30.0.0-blueviolet.svg)](https://crates.io/crates/stellar-xdr)

**Cross-Contract Call Graph Visualiser & Static Dependency Analyzer for Stellar Soroban**

Reconstructs nested multi-contract call trees from live Soroban transactions or raw XDR — with per-node fee attribution and failure-point highlighting — and statically maps cross-contract dependencies across Soroban Cargo workspaces.

---

## Why This Exists

### The Problem

When a Soroban transaction spans multiple contracts — a DEX router calling a price oracle, a vault, and a Stellar Asset Contract (SAC) — debugging or auditing it is tedious:

- **Flat XDR & events**: Soroban RPC and block explorers show raw XDR or flat diagnostic event lists, forcing developers to mentally reconstruct which nested contract called which.
- **Hidden panic origins**: When a 4-hop invocation fails, finding the exact contract that panicked versus sibling calls that succeeded requires reading raw `DiagnosticEvent` frames.
- **Blind static tooling**: Standard Rust tools like `cargo-depgraph` only see Cargo crate dependencies — they miss Soroban's cross-contract boundaries (`contractimport!`, `<Client>::new`, `env.invoke_contract`, `token::Client`).

### The Solution

`stellar-contract-graph` provides two complementary modes in a single zero-runtime-dependency Rust CLI:

1. **Live / Offline Transaction Tracing (`tx` / `--tx` / `--xdr`)** — Reconstructs the exact dynamic call tree from `DiagnosticEvent`s (or falls back to `SorobanAuthorizedInvocation`s), attributes CPU/fee shares per node, and highlights the root-to-panic failure path.
2. **Workspace Static Analysis (`workspace` / `--manifest-path`)** — Parses Soroban Rust crates with `cargo_metadata` + `syn` AST traversal to map cross-contract calls, exported functions, and circular dependencies before deployment.

---

## Architecture

```mermaid
flowchart LR
    RPC["Soroban RPC / Raw XDR"] --> TRACER["xdr-tracer<br/>DiagnosticEvents & Auth Tree"]
    WS["Cargo Workspace (.rs)"] --> STATIC["static-analyzer<br/>cargo_metadata + syn AST"]
    TRACER --> CORE["graph-core<br/>CallGraph IR + Fee & Failure Passes"]
    STATIC --> CORE
    CORE --> RENDER["renderers<br/>Built-in Layered DAG Layout"]
    RENDER --> OUT["Mermaid / DOT / SVG / HTML / JSON"]
```

For a deep dive into the call-stack state machine, fee attribution math, and AST visitor, see [docs/architecture.md](docs/architecture.md).

---

## Installation

### From GitHub (any machine with Rust/Cargo)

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
# Generate a self-contained interactive HTML viewer (pan/zoom + node inspector)
stellar-contract-graph tx <TX_HASH> --network testnet --format html --out call-graph.html

# Output Mermaid directly to stdout for PRs, issues, or docs
stellar-contract-graph --tx <TX_HASH> --network mainnet --format mermaid
```

Example Mermaid output for a 4-hop transaction where `Oracle` succeeds and `DEX -> Vault -> SAC` panics at `SAC::transfer`:

```mermaid
flowchart TD
    n0["CDEX1...1111::swap()<br/>args: [1000, 'USDC']<br/>fee: 1200 stroops (24.0%)"]
    n1["CORA2...2222::get_price()<br/>fee: 600 stroops (12.0%)"]
    n2["CVLT3...3333::withdraw()<br/>fee: 1400 stroops (28.0%)"]
    n3["CSAC4...4444::transfer()<br/>[SAC Token]<br/>fee: 1800 stroops (36.0%)<br/>ERR: ContractError(#10)"]
    n0 -->|"#1 get_price"| n1
    n0 ==>|"#2 withdraw"| n2
    n2 ==>|"#3 transfer"| n3

    classDef ok fill:#ecfdf5,stroke:#10b981,color:#065f46,stroke-width:2px;
    classDef err fill:#fef2f2,stroke:#ef4444,color:#991b1b,stroke-width:3px;
    classDef panic fill:#dc2626,stroke:#7f1d1d,color:#ffffff,stroke-width:3px;
    class n0 err;
    class n1 ok;
    class n2 err;
    class n3 panic;
    linkStyle 1 stroke:#dc2626,stroke-width:3px;
    linkStyle 2 stroke:#dc2626,stroke-width:3px;
```

### 2. Decode raw base64 XDR offline

```bash
stellar-contract-graph tx \
  --xdr <ENVELOPE_BASE64> \
  --meta-xdr <META_BASE64> \
  --result-xdr <RESULT_BASE64> \
  --format svg \
  --out tx.svg
```

> **Note:** If `--meta-xdr` is omitted, `stellar-contract-graph` automatically falls back to `AuthorizedEnvelope` mode and extracts the `SorobanAuthorizedInvocation` sub-invocation tree from `--xdr`.

### 3. Statically analyze a Soroban Cargo workspace

```bash
# Analyze the workspace in the current directory
stellar-contract-graph workspace . --format svg --out deps.svg

# Enforce zero circular cross-contract dependencies in CI
stellar-contract-graph workspace . --format json --strict-cycles
```

### 4. Pipe DOT output to Graphviz

```bash
stellar-contract-graph tx <TX_HASH> --network testnet --format dot | dot -Tpng -o call-graph.png
```

---

## CLI Reference

```text
stellar-contract-graph [OPTIONS] [COMMAND]

Commands:
  tx         Trace a live Soroban transaction by hash or raw XDR
  workspace  Statically analyze cross-contract calls in a Soroban Cargo workspace
  help       Print help
```

| Flag | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--tx <HASH>` | | — | 64-char hex transaction hash to fetch from Soroban RPC |
| `--xdr <BASE64>` | | — | Base64-encoded `TransactionEnvelope` XDR (offline mode) |
| `--meta-xdr <BASE64>` | | — | Base64-encoded `TransactionMeta` XDR (used with `--xdr`) |
| `--result-xdr <BASE64>` | | — | Base64-encoded `TransactionResult` XDR (used with `--xdr`) |
| `--manifest-path <PATH>` | | — | Path to workspace `Cargo.toml` or directory |
| `--network <NETWORK>` | | `testnet` | `testnet`, `mainnet`, `futurenet`, or `local` |
| `--rpc-url <URL>` | | — | Custom Soroban RPC URL (overrides `--network`) |
| `--format <FORMAT>` | `-f` | `mermaid` | `mermaid`, `dot`, `svg`, `html`, or `json` |
| `--direction <DIR>` | `-d` | `td` | `td` (top-down) or `lr` (left-right) |
| `--out <FILE>` | `-o` | stdout | Write rendered output to a file |
| `--max-depth <N>` | | — | Truncate graph to nodes with `depth <= N` |
| `--no-fees` | | `false` | Hide fee/CPU attribution on nodes |
| `--no-args` | | `false` | Hide argument previews on nodes |
| `--simulate` | | `false` | Simulate `--xdr` via Soroban RPC `simulateTransaction` |
| `--label <ID=NAME>` | | — | Map a contract ID to a human-readable label (repeatable) |
| `--labels <FILE>` | | — | JSON or TOML file mapping contract IDs to labels |
| `--wasm <ID=PATH>` | | — | Enrich contract arguments & errors from a `.wasm` SEP-0048 spec (repeatable) |
| `--fetch-specs` | | `false` | Auto-fetch deployed WASM SEP-0048 specs from Soroban RPC |
| `--strict-cycles` | | `false` | Exit with code `1` if dependency cycles are detected |

See [docs/cli-reference.md](docs/cli-reference.md) for the full CLI manual, stream semantics, and exit codes.

---

## Output Formats

| Format | Best For | External Dependencies | Highlights |
| :--- | :--- | :--- | :--- |
| `mermaid` | GitHub/GitLab Markdown, Notion, PRs | None | Status classes (`ok`, `sac`, `caught`, `err`, `panic`, `unresolved`) + failure `linkStyle` |
| `dot` | Graphviz pipelines (`dot -Tpng`, `dot -Tpdf`) | Graphviz (optional) | Dark-mode `digraph` with HTML-like node tables |
| `svg` | Vector diagrams, docs, VS Code preview | None | Built-in layered DAG layout, fee progress bars, hover `<title>` tooltips |
| `html` | Interactive debugging | None | Self-contained pan/zoom viewer, node search, Execution Timeline, SVG/JSON export, and inspector panel |
| `json` | CI tooling, custom dashboards, scripts | None | Structured `CallGraph` IR |

---

## Project Structure

```text
stellar-contract-graph/
├── crates/
│   ├── graph-core/          # CallGraph IR, failure-path backtracking, fee attribution, cycle detection
│   ├── xdr-tracer/          # Soroban RPC client, XDR decoder, DiagnosticEvent call-stack tracer
│   ├── static-analyzer/     # cargo_metadata + syn AST analyzer for Soroban Cargo workspaces
│   ├── renderers/           # Built-in DAG layout engine + Mermaid, DOT, SVG, HTML, JSON renderers
│   └── cli/                 # clap CLI binary (`stellar-contract-graph`)
├── docs/
│   ├── architecture.md      # Technical internals & algorithms
│   └── cli-reference.md     # Full CLI manual
├── .github/workflows/
│   ├── ci.yml               # Format, Clippy, and Workspace Test CI
│   └── release.yml          # Tagged multi-platform binary release builds
├── Cargo.toml
├── LICENSE-APACHE
├── LICENSE-MIT
└── README.md
```

---

## Troubleshooting

- **"Transaction not found"**: Soroban RPC nodes retain recent ledgers (typically ~24h–7 days depending on the provider). Verify the transaction hash and `--network`, or pass a custom archive/RPC endpoint via `--rpc-url`.
- **Graph shows only authorized calls (`AUTH ENVELOPE` badge)**: This happens when decoding an unsigned `--xdr` without `--meta-xdr`. Supply `--meta-xdr` (or query by `--tx <HASH>`) to capture unauthenticated read-only calls, `core_metrics`, and panic details.
- **"Transaction does not contain a Soroban InvokeHostFunction operation"**: Classic Stellar payment/manage-offer transactions without `InvokeHostFunctionOp` have no Soroban call tree to trace.
- **Non-zero exit in `workspace` mode with `--strict-cycles`**: A circular cross-contract dependency was found; check `stderr` for the exact cycle path.

---

## Development & Testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## Roadmap

- [x] Live/offline `DiagnosticEvent` call-tree reconstruction (`fn_call`, `fn_return`, `core_metrics`, `error`)
- [x] `SorobanAuthorizedInvocation` envelope fallback
- [x] Cargo workspace static analyzer (`contractimport!`, `Client::new`, `invoke_contract`, SAC)
- [x] Mermaid, DOT, built-in SVG, interactive HTML, and JSON renderers
- [x] Caught-error annotations for `env.try_invoke_contract` frames
- [x] WASM custom-section (`SEP-0048`) contract spec enrichment for argument & error-enum names
- [x] Pre-flight `simulateTransaction` RPC tracing & custom contract label maps
- [ ] Publish `stellar-contract-graph` to `crates.io`

---

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

---

## Acknowledgments

- Built with [stellar-xdr](https://crates.io/crates/stellar-xdr), [stellar-strkey](https://crates.io/crates/stellar-strkey), [syn](https://crates.io/crates/syn), [cargo_metadata](https://crates.io/crates/cargo_metadata), and [clap](https://crates.io/crates/clap).
- Built for the [Stellar / Soroban](https://developers.stellar.org/) developer ecosystem.

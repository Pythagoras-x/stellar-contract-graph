# Architecture & Internals

`stellar-contract-graph` is structured as a modular 5-crate Rust workspace separating the graph intermediate representation (`graph-core`), data ingestion (`xdr-tracer`, `static-analyzer`), layout and rendering (`renderers`), and CLI orchestration (`stellar-contract-graph`).

```text
  Soroban RPC / Raw XDR ──▶ xdr-tracer ──────┐
                                              ├──▶ graph-core (CallGraph IR) ──▶ renderers ──▶ Mermaid / DOT / SVG / HTML / JSON
  Cargo Workspace (.rs) ──▶ static-analyzer ─┘
```

---

## 1. `graph-core` — Intermediate Representation & Graph Analysis

Defined in `crates/graph-core/src/model.rs` and `crates/graph-core/src/analysis.rs`.

### Core Types

- **`CallGraph`**: Top-level container holding `mode: GraphMode` (`LiveTransaction`, `AuthorizedEnvelope`, `StaticWorkspace`), `title`, `nodes: Vec<GraphNode>`, `edges: Vec<GraphEdge>`, and `metadata: GraphMetadata`.
- **`GraphNode`**: Represents either a contract invocation frame (in live/envelope mode) or a contract crate/target (in static mode). Tracks:
  - `contract_id` (StrKey `C...` or crate name) and shortened `label`
  - `function` (live) or `exported_functions` (static)
  - `status: NodeStatus` (`Success`, `CaughtError`, `Failed`, `Panicked`, `Unresolved`)
  - `error: Option<String>`
  - `depth: usize`
  - `kind: ContractKind` (`Contract`, `StellarAssetContract`, `Deployer`, `Account`, `Unknown`)
  - `fee: FeeBreakdown` (`cpu_insns`, `mem_bytes`, `fee_stroops`, `share_percent`, `source`)
- **`GraphEdge`**: Directed call from `from` to `to` with `function`, 1-based `sequence`, `call_kind: CallKind`, `is_failure_path: bool`, and optional `source_location`.

### Graph Passes

1. **`CallGraph::mark_failure_path()`**:
   - Collects all nodes with `NodeStatus::Failed` or `NodeStatus::Panicked`.
   - Performs a reverse BFS over incoming edges up to the root(s) and sets `edge.is_failure_path = true` only on edges leading to failed/panicked frames (successful sibling branches remain unmarked).
2. **`CallGraph::attribute_fees()`**:
   - If any node has `cpu_insns` (from Soroban `core_metrics`), computes `share_percent` and distributes `resource_fee_stroops` (or `total_fee_stroops`) proportionally by CPU instructions with `FeeAttributionSource::ExactMetrics`.
   - Otherwise, if transaction-level fee metadata is available, distributes fees using inverse-depth weighting (`1.0 / (1.0 + depth * 0.25)`) and marks `FeeAttributionSource::ProportionalEstimate`.
3. **`CallGraph::detect_cycles()`**:
   - Standard 3-color DFS cycle detection across `edges`, returning all directed cycles (used in static workspace mode).
4. **`CallGraph::truncate_depth(max_depth)`**:
   - Filters nodes to `depth <= max_depth` and retains edges whose endpoints both remain.
5. **`CallGraph::apply_labels(labels)`**:
   - Overrides `node.label` for any node whose `contract_id` matches a user-provided label map.

---

## 2. `xdr-tracer` — Live Transaction & XDR Call-Tree Reconstruction

Defined in `crates/xdr-tracer/src/{rpc.rs, decoder.rs, scval.rs, spec.rs}`.

### Network RPC Client (`rpc.rs`)

- `fetch_transaction(rpc_url, tx_hash)` sends a JSON-RPC 2.0 `getTransaction` request via `ureq` and extracts `status`, `ledger`, `envelopeXdr`, `resultXdr`, `resultMetaXdr`, and `diagnosticEventsXdr`.
- `simulate_transaction(rpc_url, envelope_b64)` sends `simulateTransaction` for pre-flight tracing of unsigned/unsubmitted envelopes.
- `fetch_contract_wasm` / `fetch_specs_for_graph` query `getLedgerEntries` (`ContractData` instance -> `wasm_hash` -> `ContractCode`) to pull deployed `.wasm` bytecode for SEP-0048 spec enrichment.

Preset network endpoints:

| Network | RPC URL |
| :--- | :--- |
| `testnet` | `https://soroban-testnet.stellar.org` |
| `mainnet` | `https://mainnet.sorobanrpc.com` |
| `futurenet` | `https://rpc-futurenet.stellar.org` |
| `local` | `http://localhost:8000/soroban/rpc` |

### Call-Stack Reconstruction (`decoder.rs`)

`decode_transaction` decodes `TransactionEnvelope` (`Tx`, `TxFeeBump`, `TxV0`), optional `TransactionMeta` (`V3`, `V4`), and optional `TransactionResult` using `stellar-xdr` (`30.0.0`).

1. **Primary path (`DiagnosticEvent`s)**:
   - Walks diagnostic events in execution order while maintaining a `call_stack: Vec<usize>`:
     - `fn_call`: Pushes a new `GraphNode` onto `call_stack` and creates a `GraphEdge` from the current top-of-stack parent (if any). Extracts contract ID (`C...` via `stellar-strkey`), function name, and `args_preview`.
     - `fn_return`: Pops the top frame and attaches `return_preview`.
     - `core_metrics`: Tracks cumulative `cpu_insn` and `mem_byte` counters, attributing instruction deltas to the active frame.
     - `error` / `ScVal::Error`: Marks the active frame as `NodeStatus::Panicked` with a formatted error (`ContractError(#N)`, `WasmVmError(...)`, etc.).
     - `ContractEventType::Contract`: Attaches a concise event summary to the active frame's `events` list.
   - Any frames still remaining on `call_stack` at the end of the event stream never returned: the deepest frame is marked `NodeStatus::Panicked` and its unreturned ancestors are marked `NodeStatus::Failed`.
   - If the stack unwound cleanly and the transaction succeeded (`TxSuccess`), any sub-frame that emitted an error is upgraded to `NodeStatus::CaughtError` (e.g., `env.try_invoke_contract`).
2. **Fallback path (`SorobanAuthorizedInvocation`)**:
   - When no `DiagnosticEvent`s are present (e.g., an unsigned `TransactionEnvelope` passed via `--xdr` without `--meta-xdr`), `reconstruct_from_invoke_ops` walks `InvokeHostFunctionOp.auth` (`sub_invocations`) to build the authorized call tree (`GraphMode::AuthorizedEnvelope`).
3. **SEP-0048 Spec Enrichment (`spec.rs`)**:
   - Parses `contractspecv0` custom sections from `.wasm` binaries (`ScSpecEntry::FunctionV0` and `ScSpecEntry::UdtErrorEnumV0`) to attach parameter names to `args_preview` and resolve `ContractError(#N)` codes to named variants.

---

## 3. `static-analyzer` — Cargo Workspace AST Analysis

Defined in `crates/static-analyzer/src/analyzer.rs`.

`analyze_workspace(manifest_or_dir)` inspects a Soroban Cargo workspace without compiling WASM targets:

1. **Crate Discovery**: Runs `cargo_metadata::MetadataCommand::no_deps()` to list workspace packages and identifies Soroban contract crates by `soroban-sdk` / `soroban_sdk` dependencies.
2. **AST Parsing (`syn::visit::Visit`)**: Walks `src/**/*.rs` in each Soroban crate with `proc-macro2` `span-locations` enabled to record exact `file:line` call sites:
   - `#[contract]` structs and `#[contractimpl]` public methods (`exported_functions`).
   - `soroban_sdk::contractimport!(file = "...")` macros to map imported module/client names to target crate names.
   - Local client bindings (`let client = OracleClient::new(&env, &id);` + `client.method(...)`), function-parameter clients (`fn helper(c: &OracleClient)`), struct-field clients (`self.oracle.method(...)`), and inline `Client::new(...).method(...)` calls.
   - Direct `env.invoke_contract(...)` / `env.try_invoke_contract(...)` calls, extracting literal `Symbol::new` / `symbol_short!` function names.
   - Stellar Asset Contract clients (`token::Client`, `StellarAssetClient`, `TokenClient`).
3. **Depth & Cycle Analysis**: Assigns node `depth` via BFS from root contracts and emits warnings for any directed dependency cycles.

---

## 4. `renderers` — Built-in Layout & Output Formats

Defined in `crates/renderers/src/{lib.rs, layout.rs, mermaid.rs, dot.rs, svg.rs, html.rs}`.

- **Layered DAG Layout (`layout.rs`)**:
  - Groups nodes by `depth`, runs a barycenter ordering pass across layers to reduce edge crossings, and computes node coordinates and cubic Bezier edge control points for both `TopDown` and `LeftRight` orientations—requiring no external Graphviz `dot` binary for SVG or HTML output.
- **SVG (`svg.rs`) & Interactive HTML (`html.rs`)**:
  - Renders dark-mode vector cards with status accent bars (emerald = success, blue = SAC, amber = unresolved, red = panicked/failed), fee-share progress bars, sequence-numbered Bezier edges, and `<title>` hover tooltips.
  - HTML mode wraps the SVG in a self-contained viewer with mouse-wheel zoom, drag-to-pan, live node search/filter, a clickable Execution Timeline, SVG/JSON download buttons, and a click-to-inspect side panel populated from embedded `CallGraph` JSON.

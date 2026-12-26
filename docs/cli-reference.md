# CLI Reference

Binary name: `stellar-contract-graph`

## Synopsis

```text
stellar-contract-graph [OPTIONS] [COMMAND]
```

You can invoke `stellar-contract-graph` either with subcommands (`tx`, `workspace`) or directly with top-level flags (`--tx`, `--xdr`, `--manifest-path`).

---

## Subcommands

### `tx`

Trace a live Soroban transaction from RPC or decode raw base64 XDR.

```bash
stellar-contract-graph tx [HASH] [OPTIONS]
```

**Arguments & Flags:**
- `[HASH]` — 64-character hex transaction hash to fetch via Soroban RPC `getTransaction`.
- `--xdr <BASE64>` — Base64-encoded `TransactionEnvelope` XDR (skips RPC when provided).
- `--meta-xdr <BASE64>` — Optional base64-encoded `TransactionMeta` XDR.
- `--result-xdr <BASE64>` — Optional base64-encoded `TransactionResult` XDR.

**Examples:**

```bash
# Fetch from Testnet RPC and generate interactive HTML
stellar-contract-graph tx 9f8a...1c2d --network testnet --format html --out graph.html

# Fetch from Mainnet RPC and print Mermaid to stdout
stellar-contract-graph tx 9f8a...1c2d --network mainnet

# Decode offline XDR
stellar-contract-graph tx --xdr AAAA... --meta-xdr AAAA... --format svg --out tx.svg
```

---

### `workspace`

Statically analyze cross-contract dependencies in a Soroban Cargo workspace.

```bash
stellar-contract-graph workspace [PATH] [OPTIONS]
```

**Arguments:**
- `[PATH]` — Path to a workspace `Cargo.toml` or workspace root directory (defaults to `.`).

**Examples:**

```bash
# Analyze current directory and print Mermaid
stellar-contract-graph workspace

# Analyze another workspace in left-to-right SVG layout
stellar-contract-graph workspace ../my-defi-protocol --direction lr --format svg --out deps.svg

# Fail in CI if any circular cross-contract dependency exists
stellar-contract-graph workspace . --strict-cycles --format json
```

---

## Global Options

| Option | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--tx <HASH>` | | | Transaction hash (alternative to `tx <HASH>`) |
| `--xdr <BASE64>` | | | Base64 `TransactionEnvelope` XDR |
| `--meta-xdr <BASE64>` | | | Base64 `TransactionMeta` XDR |
| `--result-xdr <BASE64>` | | | Base64 `TransactionResult` XDR |
| `--manifest-path <PATH>` | | | Workspace `Cargo.toml` or directory |
| `--network <NETWORK>` | | `testnet` | Preset network: `testnet`, `mainnet`, `futurenet`, `local` |
| `--rpc-url <URL>` | | | Custom Soroban RPC endpoint URL (overrides `--network`) |
| `--format <FORMAT>` | `-f` | `mermaid` | Output format: `mermaid`, `dot`, `svg`, `html`, `json` |
| `--direction <DIR>` | `-d` | `td` | Layout direction: `td` (top-down), `lr` (left-right) |
| `--out <FILE>` | `-o` | stdout | Write output to `<FILE>` instead of stdout |
| `--max-depth <N>` | | | Include only nodes with call depth `<= N` |
| `--no-fees` | | `false` | Omit fee/CPU attribution labels on nodes |
| `--no-args` | | `false` | Omit argument previews on nodes |
| `--simulate` | | `false` | Simulate `--xdr` via Soroban RPC `simulateTransaction` |
| `--label <ID=NAME>` | | | Map a contract ID to a human-readable label (repeatable) |
| `--labels <FILE>` | | | Path to JSON or TOML contract label map |
| `--wasm <ID=PATH>` | | | Enrich contract arguments & errors from a `.wasm` SEP-0048 spec (repeatable) |
| `--fetch-specs` | | `false` | Auto-fetch deployed WASM SEP-0048 specs from Soroban RPC |
| `--strict-cycles` | | `false` | Exit with non-zero code if dependency cycles are detected |
| `--help` | `-h` | | Print help |
| `--version` | `-V` | | Print version |

---

## Streams & Exit Codes

- **Stdout**: Pure graph output (`mermaid`, `dot`, `svg`, `html`, or `json`) when `--out` is omitted, making it safe to pipe directly into tools like `dot -Tpng` or `jq`.
- **Stderr**: Progress messages, file write confirmations, dependency cycle warnings, and transaction failure summaries.
- **Exit Code `0`**: Graph generated successfully (even if the traced Soroban transaction itself failed—failed transactions are visualized with their failure point highlighted).
- **Exit Code `1`**: Invalid arguments, RPC/network failure, transaction not found, XDR decode error, non-Soroban transaction, or `--strict-cycles` triggered.

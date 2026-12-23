use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use colored::Colorize;
use graph_core::CallGraph;
use renderers::{render, LayoutDirection, OutputFormat, RenderOptions};
use static_analyzer::analyze_workspace;
use xdr_tracer::{decode_transaction, fetch_transaction, Network};

#[derive(Parser, Debug)]
#[command(
    name = "stellar-contract-graph",
    version,
    about = "Cross-contract call graph visualiser for Soroban transactions and Cargo workspaces"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Soroban transaction hash (64 hex chars) to fetch from RPC
    #[arg(long, value_name = "HASH")]
    tx: Option<String>,

    /// Base64-encoded TransactionEnvelope XDR (offline mode)
    #[arg(long, value_name = "BASE64")]
    xdr: Option<String>,

    /// Optional base64-encoded TransactionMeta XDR (used with --xdr)
    #[arg(long, value_name = "BASE64")]
    meta_xdr: Option<String>,

    /// Optional base64-encoded TransactionResult XDR (used with --xdr)
    #[arg(long, value_name = "BASE64")]
    result_xdr: Option<String>,

    /// Path to workspace Cargo.toml or directory for static dependency analysis
    #[arg(long, value_name = "PATH")]
    manifest_path: Option<PathBuf>,

    /// Target network (testnet, mainnet, futurenet, local)
    #[arg(long, default_value = "testnet")]
    network: String,

    /// Custom Soroban RPC URL (overrides --network)
    #[arg(long, value_name = "URL")]
    rpc_url: Option<String>,

    /// Output format
    #[arg(short, long, value_enum, default_value_t = CliFormat::Mermaid)]
    format: CliFormat,

    /// Graph layout direction
    #[arg(short, long, value_enum, default_value_t = CliDirection::Td)]
    direction: CliDirection,

    /// Write output to a file instead of stdout
    #[arg(short, long, value_name = "FILE")]
    out: Option<PathBuf>,

    /// Maximum call depth to include
    #[arg(long)]
    max_depth: Option<usize>,

    /// Hide fee/CPU attribution on nodes
    #[arg(long)]
    no_fees: bool,

    /// Hide argument previews on nodes
    #[arg(long)]
    no_args: bool,

    /// Exit with non-zero status if dependency cycles are detected (workspace mode)
    #[arg(long)]
    strict_cycles: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Trace a live Soroban transaction by hash or raw XDR
    Tx {
        /// Transaction hash (64 hex chars)
        hash: Option<String>,
        #[arg(long)]
        xdr: Option<String>,
        #[arg(long)]
        meta_xdr: Option<String>,
        #[arg(long)]
        result_xdr: Option<String>,
    },
    /// Statically analyze cross-contract calls in a Soroban Cargo workspace
    Workspace {
        /// Path to Cargo.toml or workspace directory (defaults to current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliFormat {
    Mermaid,
    Dot,
    Svg,
    Html,
    Json,
}

impl From<CliFormat> for OutputFormat {
    fn from(f: CliFormat) -> Self {
        match f {
            CliFormat::Mermaid => OutputFormat::Mermaid,
            CliFormat::Dot => OutputFormat::Dot,
            CliFormat::Svg => OutputFormat::Svg,
            CliFormat::Html => OutputFormat::Html,
            CliFormat::Json => OutputFormat::Json,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliDirection {
    Td,
    Lr,
}

impl From<CliDirection> for LayoutDirection {
    fn from(d: CliDirection) -> Self {
        match d {
            CliDirection::Td => LayoutDirection::TopDown,
            CliDirection::Lr => LayoutDirection::LeftRight,
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    let mut graph: CallGraph = match &cli.command {
        Some(Commands::Tx {
            hash,
            xdr,
            meta_xdr,
            result_xdr,
        }) => resolve_tx_graph(
            hash.as_deref().or(cli.tx.as_deref()),
            xdr.as_deref().or(cli.xdr.as_deref()),
            meta_xdr.as_deref().or(cli.meta_xdr.as_deref()),
            result_xdr.as_deref().or(cli.result_xdr.as_deref()),
            &cli.network,
            cli.rpc_url.as_deref(),
        )?,
        Some(Commands::Workspace { path }) => analyze_workspace(path)
            .with_context(|| format!("Failed to analyze workspace at {}", path.display()))?,
        None => {
            if cli.tx.is_some() || cli.xdr.is_some() {
                resolve_tx_graph(
                    cli.tx.as_deref(),
                    cli.xdr.as_deref(),
                    cli.meta_xdr.as_deref(),
                    cli.result_xdr.as_deref(),
                    &cli.network,
                    cli.rpc_url.as_deref(),
                )?
            } else if let Some(manifest) = &cli.manifest_path {
                analyze_workspace(manifest).with_context(|| {
                    format!("Failed to analyze workspace at {}", manifest.display())
                })?
            } else {
                bail!(
                    "Specify --tx <HASH>, --xdr <BASE64>, --manifest-path <Cargo.toml>, or a subcommand (`tx` / `workspace`). Run --help for usage."
                );
            }
        }
    };

    if let Some(max_d) = cli.max_depth {
        graph = graph.truncate_depth(max_d);
    }

    let opts = RenderOptions {
        direction: cli.direction.into(),
        show_fees: !cli.no_fees,
        show_args: !cli.no_args,
    };

    let output = render(&graph, cli.format.into(), &opts);

    if let Some(out_path) = &cli.out {
        std::fs::write(out_path, &output)
            .with_context(|| format!("Failed to write output to {}", out_path.display()))?;
        eprintln!(
            "{} Wrote {} graph ({} nodes, {} edges) to {}",
            "✓".green().bold(),
            cli.format.to_string_name(),
            graph.nodes.len(),
            graph.edges.len(),
            out_path.display()
        );
    } else {
        println!("{output}");
    }

    for warn in &graph.metadata.warnings {
        eprintln!("{} {}", "!".yellow().bold(), warn.yellow());
    }

    if !graph.metadata.success {
        if let Some(summary) = &graph.metadata.failure_summary {
            eprintln!("{} Transaction failed: {}", "✗".red().bold(), summary.red());
        }
    }

    if cli.strict_cycles && !graph.detect_cycles().is_empty() {
        bail!("Dependency cycle(s) detected with --strict-cycles");
    }

    Ok(())
}

trait FormatName {
    fn to_string_name(self) -> &'static str;
}

impl FormatName for CliFormat {
    fn to_string_name(self) -> &'static str {
        match self {
            CliFormat::Mermaid => "Mermaid",
            CliFormat::Dot => "DOT",
            CliFormat::Svg => "SVG",
            CliFormat::Html => "HTML",
            CliFormat::Json => "JSON",
        }
    }
}

fn resolve_tx_graph(
    tx_hash: Option<&str>,
    xdr: Option<&str>,
    meta_xdr: Option<&str>,
    result_xdr: Option<&str>,
    network_name: &str,
    rpc_url_override: Option<&str>,
) -> Result<CallGraph> {
    if let Some(env_b64) = xdr {
        return decode_transaction(
            env_b64,
            meta_xdr,
            result_xdr,
            &[],
            tx_hash,
            Some(network_name),
            None,
        )
        .context("Failed to decode transaction XDR");
    }

    let hash = tx_hash.context("Expected --tx <HASH> or --xdr <BASE64>")?;
    let net = Network::from_name(network_name);
    let rpc_url = rpc_url_override.unwrap_or_else(|| net.rpc_url());

    eprintln!(
        "{} Fetching transaction {} from {}...",
        "→".cyan().bold(),
        hash,
        rpc_url
    );
    let resp = fetch_transaction(rpc_url, hash)
        .with_context(|| format!("Failed to fetch transaction {hash} from {rpc_url}"))?;

    let env_b64 = resp
        .envelope_xdr
        .as_deref()
        .context("RPC response missing envelopeXdr")?;

    decode_transaction(
        env_b64,
        resp.result_meta_xdr.as_deref(),
        resp.result_xdr.as_deref(),
        &resp.diagnostic_events_xdr,
        Some(hash),
        Some(net.display_name()),
        resp.ledger,
    )
    .context("Failed to decode fetched transaction XDR")
}

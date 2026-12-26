use serde::{Deserialize, Serialize};

/// Analysis mode that produced the call graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphMode {
    /// Reconstructed from a live or archived transaction's DiagnosticEvents + Meta.
    LiveTransaction,
    /// Reconstructed from an unsigned/submitted TransactionEnvelope's SorobanAuthorizationEntry tree.
    AuthorizedEnvelope,
    /// Statically extracted from a Rust/Soroban Cargo workspace.
    StaticWorkspace,
}

/// Execution or resolution status of a node in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Success,
    /// Sub-invocation failed/reverted, but the caller caught it (e.g. `try_invoke_contract`).
    CaughtError,
    Failed,
    Panicked,
    Unresolved,
}

impl NodeStatus {
    pub fn is_error(self) -> bool {
        matches!(self, Self::Failed | Self::Panicked)
    }
}

/// Classification of the contract or entity represented by a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractKind {
    Contract,
    StellarAssetContract,
    Deployer,
    Account,
    Unknown,
}

/// How fee / resource attribution was computed for a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FeeAttributionSource {
    /// Exact CPU/memory deltas from Soroban `core_metrics` diagnostic events.
    ExactMetrics,
    /// Proportional estimate distributed from transaction-level `SorobanResources` / fee meta.
    ProportionalEstimate,
    #[default]
    None,
}

/// Per-node fee and resource consumption breakdown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FeeBreakdown {
    pub cpu_insns: Option<u64>,
    pub mem_bytes: Option<u64>,
    pub fee_stroops: Option<u64>,
    pub share_percent: Option<f64>,
    pub source: FeeAttributionSource,
}

/// Mechanism by which a cross-contract call was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallKind {
    DirectInvocation,
    ContractImportClient,
    InvokeContract,
    SacToken,
    AuthSubInvocation,
    DynamicCall,
}

/// A single node (contract invocation frame or static contract) in the call graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    /// Unique graph-local identifier (e.g. "n0", "n1", or crate name).
    pub id: String,
    /// StrKey contract ID (`C...`) or crate/contract identifier in static mode.
    pub contract_id: String,
    /// Human-friendly display label.
    pub label: String,
    /// Invoked function name (live/envelope mode).
    pub function: Option<String>,
    /// Public `#[contractimpl]` methods (static mode).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exported_functions: Vec<String>,
    /// Truncated preview of call arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_preview: Option<String>,
    /// Truncated preview of return value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_preview: Option<String>,
    pub status: NodeStatus,
    /// Error code or panic reason if this node failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub depth: usize,
    pub kind: ContractKind,
    pub fee: FeeBreakdown,
    /// Source file and line number (static mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_location: Option<String>,
    /// Notable diagnostic or contract events emitted during this frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
}

/// A directed edge representing a cross-contract call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub function: String,
    /// 1-based invocation sequence number.
    pub sequence: usize,
    pub call_kind: CallKind,
    pub is_failure_path: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Graph-level metadata about the transaction or workspace.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_fee_stroops: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_fee_stroops: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cpu_insns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_mem_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Complete cross-contract call graph IR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallGraph {
    pub mode: GraphMode,
    pub title: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub metadata: GraphMetadata,
}

impl CallGraph {
    pub fn new(mode: GraphMode, title: impl Into<String>) -> Self {
        Self {
            mode,
            title: title.into(),
            nodes: Vec::new(),
            edges: Vec::new(),
            metadata: GraphMetadata {
                success: true,
                ..Default::default()
            },
        }
    }
}

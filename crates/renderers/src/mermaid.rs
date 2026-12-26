use std::fmt::Write;

use graph_core::{CallGraph, ContractKind, FeeAttributionSource, NodeStatus};

use crate::{LayoutDirection, RenderOptions};

pub fn render_mermaid(graph: &CallGraph, opts: &RenderOptions) -> String {
    let mut out = String::new();
    let dir = match opts.direction {
        LayoutDirection::TopDown => "TD",
        LayoutDirection::LeftRight => "LR",
    };

    let _ = writeln!(out, "flowchart {dir}");
    let _ = writeln!(out, "    %% {}", escape_comment(&graph.title));

    for node in &graph.nodes {
        let mut lines = Vec::new();
        let title = if let Some(fn_name) = &node.function {
            format!("{}::{}()", node.label, fn_name)
        } else {
            node.label.clone()
        };
        lines.push(title);

        if node.kind == ContractKind::StellarAssetContract {
            lines.push("[SAC Token]".to_string());
        }

        if opts.show_args {
            if let Some(args) = &node.args_preview {
                lines.push(format!("args: {args}"));
            }
        }

        if opts.show_fees {
            if let Some(fee) = node.fee.fee_stroops {
                let pct = node
                    .fee
                    .share_percent
                    .map(|p| format!(" ({p:.1}%)"))
                    .unwrap_or_default();
                let est = if node.fee.source == FeeAttributionSource::ProportionalEstimate {
                    "~"
                } else {
                    ""
                };
                lines.push(format!("fee: {est}{fee} stroops{pct}"));
            } else if let Some(cpu) = node.fee.cpu_insns {
                lines.push(format!("cpu: {cpu} insns"));
            }
        }

        if let Some(err) = &node.error {
            lines.push(format!("ERR: {err}"));
        }

        let label = escape_mermaid(&lines.join("<br/>"));
        let _ = writeln!(out, "    {}[\"{}\"]", node.id, label);
    }

    let mut failure_edge_indices = Vec::new();
    for (idx, edge) in graph.edges.iter().enumerate() {
        let arrow = if edge.is_failure_path { "==>" } else { "-->" };
        let edge_label = escape_mermaid(&format!("#{} {}", edge.sequence, edge.function));
        let _ = writeln!(
            out,
            "    {} {}|\"{}\"| {}",
            edge.from, arrow, edge_label, edge.to
        );
        if edge.is_failure_path {
            failure_edge_indices.push(idx);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "    classDef ok fill:#ecfdf5,stroke:#10b981,color:#065f46,stroke-width:2px;"
    );
    let _ = writeln!(
        out,
        "    classDef sac fill:#eff6ff,stroke:#3b82f6,color:#1e40af,stroke-width:2px;"
    );
    let _ = writeln!(
        out,
        "    classDef err fill:#fef2f2,stroke:#ef4444,color:#991b1b,stroke-width:3px;"
    );
    let _ = writeln!(
        out,
        "    classDef panic fill:#dc2626,stroke:#7f1d1d,color:#ffffff,stroke-width:3px;"
    );
    let _ = writeln!(
        out,
        "    classDef caught fill:#fff7ed,stroke:#f97316,color:#9a3412,stroke-width:2px,stroke-dasharray: 4 3;"
    );
    let _ = writeln!(
        out,
        "    classDef unresolved fill:#fffbeb,stroke:#f59e0b,color:#92400e,stroke-dasharray: 5 5;"
    );

    for node in &graph.nodes {
        let cls = match node.status {
            NodeStatus::Panicked => "panic",
            NodeStatus::Failed => "err",
            NodeStatus::CaughtError => "caught",
            NodeStatus::Unresolved => "unresolved",
            NodeStatus::Success => {
                if node.kind == ContractKind::StellarAssetContract {
                    "sac"
                } else {
                    "ok"
                }
            }
        };
        let _ = writeln!(out, "    class {} {};", node.id, cls);
    }

    for idx in failure_edge_indices {
        let _ = writeln!(out, "    linkStyle {idx} stroke:#dc2626,stroke-width:3px;");
    }

    out
}

fn escape_mermaid(s: &str) -> String {
    s.replace('"', "'").replace(['\n', '\r'], " ")
}

fn escape_comment(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

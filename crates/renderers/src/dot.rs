use std::fmt::Write;

use graph_core::{CallGraph, ContractKind, FeeAttributionSource, NodeStatus};

use crate::{LayoutDirection, RenderOptions};

pub fn render_dot(graph: &CallGraph, opts: &RenderOptions) -> String {
    let mut out = String::new();
    let rankdir = match opts.direction {
        LayoutDirection::TopDown => "TB",
        LayoutDirection::LeftRight => "LR",
    };

    let _ = writeln!(out, "digraph soroban_call_graph {{");
    let _ = writeln!(out, "    rankdir={rankdir};");
    let _ = writeln!(out, "    bgcolor=\"#0f172a\";");
    let _ = writeln!(
        out,
        "    node [shape=plain, fontname=\"Inter,Helvetica,Arial,sans-serif\"];"
    );
    let _ = writeln!(
        out,
        "    edge [fontname=\"Inter,Helvetica,Arial,sans-serif\", fontsize=10, color=\"#64748b\", fontcolor=\"#cbd5e1\"];"
    );
    let _ = writeln!(
        out,
        "    label=\"{}\"; labelloc=t; fontcolor=\"#f8fafc\"; fontsize=14;",
        escape_dot(&graph.title)
    );

    for node in &graph.nodes {
        let (fill, border, text_color) = match node.status {
            NodeStatus::Panicked => ("#7f1d1d", "#ef4444", "#ffffff"),
            NodeStatus::Failed => ("#450a0a", "#f87171", "#fecaca"),
            NodeStatus::CaughtError => ("#431407", "#f97316", "#fed7aa"),
            NodeStatus::Unresolved => ("#451a03", "#f59e0b", "#fde68a"),
            NodeStatus::Success => {
                if node.kind == ContractKind::StellarAssetContract {
                    ("#1e3a8a", "#60a5fa", "#dbeafe")
                } else {
                    ("#064e3b", "#34d399", "#ecfdf5")
                }
            }
        };

        let header = if let Some(fn_name) = &node.function {
            format!("{}::{}()", escape_html(&node.label), escape_html(fn_name))
        } else {
            escape_html(&node.label)
        };

        let mut rows = format!("<TR><TD ALIGN=\"LEFT\"><B>{header}</B></TD></TR>");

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
                let _ = write!(
                    rows,
                    "<TR><TD ALIGN=\"LEFT\"><FONT POINT-SIZE=\"10\">Fee: {est}{fee} stroops{pct}</FONT></TD></TR>"
                );
            }
        }

        if let Some(err) = &node.error {
            let _ = write!(
                rows,
                "<TR><TD ALIGN=\"LEFT\"><FONT POINT-SIZE=\"10\" COLOR=\"#fca5a5\"><B>ERR: {}</B></FONT></TD></TR>",
                escape_html(err)
            );
        }

        let _ = writeln!(
            out,
            "    \"{}\" [label=<<TABLE BORDER=\"2\" CELLBORDER=\"0\" CELLSPACING=\"4\" CELLPADDING=\"6\" BGCOLOR=\"{fill}\" COLOR=\"{border}\"><FONT COLOR=\"{text_color}\">{rows}</FONT></TABLE>>];",
            escape_dot(&node.id)
        );
    }

    for edge in &graph.edges {
        let color = if edge.is_failure_path {
            "#ef4444"
        } else {
            "#94a3b8"
        };
        let penwidth = if edge.is_failure_path { "2.5" } else { "1.3" };
        let style = if edge.is_failure_path {
            "bold"
        } else {
            "solid"
        };
        let label = format!("#{} {}", edge.sequence, edge.function);

        let _ = writeln!(
            out,
            "    \"{}\" -> \"{}\" [label=\"{}\", color=\"{color}\", penwidth={penwidth}, style={style}];",
            escape_dot(&edge.from),
            escape_dot(&edge.to),
            escape_dot(&label)
        );
    }

    let _ = writeln!(out, "}}");
    out
}

fn escape_dot(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

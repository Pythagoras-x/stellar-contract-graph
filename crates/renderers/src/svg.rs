use std::fmt::Write;

use graph_core::{CallGraph, ContractKind, FeeAttributionSource, GraphMode, NodeStatus};

use crate::layout::compute_layout;
use crate::RenderOptions;

pub fn render_svg(graph: &CallGraph, opts: &RenderOptions) -> String {
    let layout = compute_layout(graph, opts.direction);
    let mut out = String::new();

    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}\" height=\"{}\" style=\"background:#0b1120;font-family:Inter,system-ui,-apple-system,sans-serif;\">",
        layout.width, layout.height, layout.width, layout.height
    );

    // Defs: arrowheads & subtle drop shadow
    let _ = writeln!(
        out,
        r##"  <defs>
    <marker id="arrow-ok" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M 0 1 L 10 5 L 0 9 z" fill="#64748b"/>
    </marker>
    <marker id="arrow-fail" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse">
      <path d="M 0 1 L 10 5 L 0 9 z" fill="#ef4444"/>
    </marker>
    <filter id="shadow" x="-10%" y="-10%" width="120%" height="120%">
      <feDropShadow dx="0" dy="4" stdDeviation="6" flood-color="#000000" flood-opacity="0.45"/>
    </filter>
  </defs>"##
    );

    // Header bar
    let mode_badge = match graph.mode {
        GraphMode::LiveTransaction => "LIVE TX",
        GraphMode::AuthorizedEnvelope => "AUTH ENVELOPE",
        GraphMode::StaticWorkspace => "STATIC WORKSPACE",
    };
    let (status_text, status_bg, status_fg) = if graph.metadata.success {
        ("SUCCESS", "#064e3b", "#34d399")
    } else {
        ("FAILED", "#7f1d1d", "#fca5a5")
    };

    let _ = writeln!(
        out,
        "  <rect x=\"0\" y=\"0\" width=\"{}\" height=\"54\" fill=\"#0f172a\" stroke=\"#1e293b\" stroke-width=\"1\"/>",
        layout.width
    );
    let _ = writeln!(
        out,
        "  <text x=\"24\" y=\"33\" fill=\"#f8fafc\" font-size=\"15\" font-weight=\"700\">{}</text>",
        escape_xml(&graph.title)
    );

    let mut summary_parts = Vec::new();
    if let Some(fee) = graph.metadata.total_fee_stroops {
        summary_parts.push(format!("Fee: {fee} stroops"));
    }
    if let Some(cpu) = graph.metadata.total_cpu_insns {
        summary_parts.push(format!("CPU: {cpu}"));
    }
    summary_parts.push(format!("Nodes: {}", graph.nodes.len()));
    let summary = summary_parts.join("  |  ");

    let right_anchor = layout.width - 24.0;
    let _ = writeln!(
        out,
        "  <rect x=\"{}\" y=\"15\" width=\"82\" height=\"24\" rx=\"12\" fill=\"{status_bg}\"/>",
        right_anchor - 82.0
    );
    let _ = writeln!(
        out,
        "  <text x=\"{}\" y=\"31\" text-anchor=\"middle\" fill=\"{status_fg}\" font-size=\"11\" font-weight=\"700\">{status_text}</text>",
        right_anchor - 41.0
    );
    let _ = writeln!(
        out,
        "  <rect x=\"{}\" y=\"15\" width=\"124\" height=\"24\" rx=\"12\" fill=\"#1e293b\"/>",
        right_anchor - 216.0
    );
    let _ = writeln!(
        out,
        "  <text x=\"{}\" y=\"31\" text-anchor=\"middle\" fill=\"#94a3b8\" font-size=\"10\" font-weight=\"600\">{mode_badge}</text>",
        right_anchor - 154.0
    );
    let _ = writeln!(
        out,
        "  <text x=\"{}\" y=\"31\" text-anchor=\"end\" fill=\"#94a3b8\" font-size=\"12\">{}</text>",
        right_anchor - 232.0,
        escape_xml(&summary)
    );

    // Edges
    for re in &layout.edges {
        let edge = &graph.edges[re.index];
        let (stroke, width, marker, label_bg, label_fg) = if edge.is_failure_path {
            ("#ef4444", "2.6", "url(#arrow-fail)", "#450a0a", "#fecaca")
        } else {
            ("#475569", "1.6", "url(#arrow-ok)", "#1e293b", "#cbd5e1")
        };

        let _ = writeln!(
            out,
            "  <path d=\"M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{width}\" marker-end=\"{marker}\"/>",
            re.x1, re.y1, re.cx1, re.cy1, re.cx2, re.cy2, re.x2, re.y2
        );

        let edge_text = format!("#{} {}", edge.sequence, edge.function);
        let pill_w = (edge_text.len() as f64 * 6.8 + 16.0).max(56.0);
        let _ = writeln!(
            out,
            "  <g class=\"edge-label\"><rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"20\" rx=\"6\" fill=\"{label_bg}\" stroke=\"{stroke}\" stroke-width=\"1\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{label_fg}\" font-size=\"10\" font-weight=\"600\">{}</text></g>",
            re.label_x - pill_w / 2.0,
            re.label_y - 10.0,
            pill_w,
            re.label_x,
            re.label_y + 4.0,
            escape_xml(&edge_text)
        );
    }

    // Nodes
    for pn in &layout.nodes {
        let node = &graph.nodes[pn.index];
        let (accent, bg, border) = match node.status {
            NodeStatus::Panicked => ("#ef4444", "#2a1215", "#ef4444"),
            NodeStatus::Failed => ("#f87171", "#221318", "#f87171"),
            NodeStatus::CaughtError => ("#f97316", "#27170e", "#f97316"),
            NodeStatus::Unresolved => ("#f59e0b", "#231c10", "#f59e0b"),
            NodeStatus::Success => {
                if node.kind == ContractKind::StellarAssetContract {
                    ("#3b82f6", "#111c33", "#3b82f6")
                } else {
                    ("#10b981", "#0f2420", "#10b981")
                }
            }
        };

        let title = if let Some(fn_name) = &node.function {
            format!("{}::{}()", node.label, fn_name)
        } else {
            node.label.clone()
        };

        let subtitle = if let Some(err) = &node.error {
            format!("ERR: {err}")
        } else if opts.show_fees {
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
                format!("Fee: {est}{fee} stroops{pct}")
            } else if !node.exported_functions.is_empty() {
                format!("{} exported fns", node.exported_functions.len())
            } else {
                node.kind_badge().to_string()
            }
        } else {
            node.kind_badge().to_string()
        };

        let tooltip = format!(
            "Contract: {}\nStatus: {:?}{}",
            node.contract_id,
            node.status,
            node.error
                .as_ref()
                .map(|e| format!("\nError: {e}"))
                .unwrap_or_default()
        );

        let _ = writeln!(
            out,
            "  <g class=\"graph-node\" data-node-id=\"{}\" style=\"cursor:pointer;\" filter=\"url(#shadow)\">",
            escape_xml(&node.id)
        );
        let _ = writeln!(out, "    <title>{}</title>", escape_xml(&tooltip));
        let _ = writeln!(
            out,
            "    <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"10\" fill=\"{bg}\" stroke=\"{border}\" stroke-width=\"1.6\"/>",
            pn.x, pn.y, pn.width, pn.height
        );
        // Left status accent bar
        let _ = writeln!(
            out,
            "    <rect x=\"{:.1}\" y=\"{:.1}\" width=\"5\" height=\"{:.1}\" rx=\"2\" fill=\"{accent}\"/>",
            pn.x,
            pn.y + 8.0,
            pn.height - 16.0
        );
        let _ = writeln!(
            out,
            "    <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#f8fafc\" font-size=\"13\" font-weight=\"700\">{}</text>",
            pn.x + 16.0,
            pn.y + 30.0,
            escape_xml(&truncate(&title, 28))
        );
        let sub_color = if node.status.is_error() {
            "#fca5a5"
        } else {
            "#94a3b8"
        };
        let _ = writeln!(
            out,
            "    <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{sub_color}\" font-size=\"11\">{}</text>",
            pn.x + 16.0,
            pn.y + 52.0,
            escape_xml(&truncate(&subtitle, 34))
        );

        // Fee share progress bar at bottom of card
        if let Some(pct) = node.fee.share_percent {
            let bar_max = pn.width - 32.0;
            let bar_w = (bar_max * (pct.clamp(0.0, 100.0) / 100.0)).max(4.0);
            let _ = writeln!(
                out,
                "    <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"5\" rx=\"2.5\" fill=\"#1e293b\"/>",
                pn.x + 16.0,
                pn.y + pn.height - 18.0,
                bar_max
            );
            let _ = writeln!(
                out,
                "    <rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"5\" rx=\"2.5\" fill=\"{accent}\"/>",
                pn.x + 16.0,
                pn.y + pn.height - 18.0,
                bar_w
            );
        }

        let _ = writeln!(out, "  </g>");
    }

    let _ = writeln!(out, "</svg>");
    out
}

trait KindBadge {
    fn kind_badge(&self) -> &'static str;
}

impl KindBadge for graph_core::GraphNode {
    fn kind_badge(&self) -> &'static str {
        match self.kind {
            ContractKind::StellarAssetContract => "Stellar Asset Contract (SAC)",
            ContractKind::Deployer => "Contract Deployer",
            ContractKind::Account => "Account",
            ContractKind::Contract => "Soroban Contract",
            ContractKind::Unknown => "Unknown",
        }
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    } else {
        s.to_string()
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

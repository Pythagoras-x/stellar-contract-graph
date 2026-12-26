use graph_core::{
    CallGraph, CallKind, ContractKind, FeeAttributionSource, FeeBreakdown, GraphEdge, GraphMode,
    GraphNode, NodeStatus,
};
use renderers::{render, LayoutDirection, OutputFormat, RenderOptions};

fn sample_failing_graph() -> CallGraph {
    let mut g = CallGraph::new(GraphMode::LiveTransaction, "TX 9f8a...1c2d");
    g.metadata.success = false;
    g.metadata.total_fee_stroops = Some(4200);
    g.metadata.total_cpu_insns = Some(850_000);
    g.metadata.failure_summary = Some("ContractError(#10)".to_string());

    g.nodes = vec![
        GraphNode {
            id: "n0".into(),
            contract_id: "CDEX1111111111111111111111111111111111111111111111111111".into(),
            label: "CDEX1...1111".into(),
            function: Some("swap".into()),
            exported_functions: vec![],
            args_preview: Some("[1000, \"USDC\"]".into()),
            return_preview: None,
            status: NodeStatus::Failed,
            error: None,
            depth: 0,
            kind: ContractKind::Contract,
            fee: FeeBreakdown {
                cpu_insns: Some(250_000),
                mem_bytes: None,
                fee_stroops: Some(1200),
                share_percent: Some(28.6),
                source: FeeAttributionSource::ExactMetrics,
            },
            source_location: None,
            events: vec![],
        },
        GraphNode {
            id: "n1".into(),
            contract_id: "CSAC2222222222222222222222222222222222222222222222222222".into(),
            label: "CSAC2...2222".into(),
            function: Some("transfer".into()),
            exported_functions: vec![],
            args_preview: None,
            return_preview: None,
            status: NodeStatus::Panicked,
            error: Some("ContractError(#10)".into()),
            depth: 1,
            kind: ContractKind::StellarAssetContract,
            fee: FeeBreakdown {
                cpu_insns: Some(600_000),
                mem_bytes: None,
                fee_stroops: Some(3000),
                share_percent: Some(71.4),
                source: FeeAttributionSource::ExactMetrics,
            },
            source_location: None,
            events: vec![],
        },
    ];

    g.edges = vec![GraphEdge {
        id: "e0".into(),
        from: "n0".into(),
        to: "n1".into(),
        function: "transfer".into(),
        sequence: 1,
        call_kind: CallKind::SacToken,
        is_failure_path: true,
        source_location: None,
        label: None,
    }];

    g
}

#[test]
fn renders_all_formats_cleanly() {
    let g = sample_failing_graph();
    let opts = RenderOptions {
        direction: LayoutDirection::TopDown,
        show_fees: true,
        show_args: true,
    };

    let mmd = render(&g, OutputFormat::Mermaid, &opts);
    assert!(mmd.contains("flowchart TD"));
    assert!(mmd.contains("class n1 panic;"));
    assert!(mmd.contains("linkStyle 0 stroke:#dc2626"));
    assert!(!mmd.contains("&quot;"));

    let dot = render(&g, OutputFormat::Dot, &opts);
    assert!(dot.contains("digraph soroban_call_graph"));
    assert!(dot.contains("#ef4444"));

    let svg = render(&g, OutputFormat::Svg, &opts);
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("</svg>"));
    assert!(svg.contains("FAILED"));
    assert!(svg.contains("ContractError(#10)"));

    let html = render(&g, OutputFormat::Html, &opts);
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("Node Inspector"));
    assert!(html.contains("Execution Timeline"));
    assert!(html.contains("Download SVG"));
    assert!(html.contains("Download JSON"));
    assert!(html.contains("Filter nodes"));
    assert!(html.contains("const GRAPH ="));

    let json = render(&g, OutputFormat::Json, &opts);
    let parsed: CallGraph = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.nodes.len(), 2);
}

#[test]
fn renders_caught_error_status() {
    let mut g = sample_failing_graph();
    g.metadata.success = true;
    g.metadata.failure_summary = None;
    g.nodes[0].status = NodeStatus::Success;
    g.nodes[1].status = NodeStatus::CaughtError;
    g.edges[0].is_failure_path = false;

    let opts = RenderOptions::default();
    let mmd = render(&g, OutputFormat::Mermaid, &opts);
    assert!(mmd.contains("class n1 caught;"));

    let dot = render(&g, OutputFormat::Dot, &opts);
    assert!(dot.contains("#f97316"));

    let svg = render(&g, OutputFormat::Svg, &opts);
    assert!(svg.contains("#f97316"));
    assert!(svg.contains("SUCCESS"));
}

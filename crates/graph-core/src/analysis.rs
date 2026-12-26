use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::{CallGraph, FeeAttributionSource, GraphEdge, GraphNode};

/// Shortens a StrKey contract ID (`C...`) or long identifier for display.
pub fn shorten_id(id: &str) -> String {
    if id.len() > 14 && (id.starts_with('C') || id.starts_with('G')) {
        format!("{}...{}", &id[..5], &id[id.len() - 4..])
    } else {
        id.to_string()
    }
}

impl CallGraph {
    /// Traces backwards from any failed/panicked node to the root(s) and marks
    /// every edge along those paths with `is_failure_path = true`.
    pub fn mark_failure_path(&mut self) {
        for edge in &mut self.edges {
            edge.is_failure_path = false;
        }

        let failed_ids: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| n.status.is_error())
            .map(|n| n.id.clone())
            .collect();

        if failed_ids.is_empty() {
            return;
        }

        let mut incoming: HashMap<&str, Vec<usize>> = HashMap::new();
        for (idx, edge) in self.edges.iter().enumerate() {
            incoming.entry(edge.to.as_str()).or_default().push(idx);
        }

        let mut queue: VecDeque<String> = failed_ids.into_iter().collect();
        let mut visited_nodes: HashSet<String> = queue.iter().cloned().collect();
        let mut failure_edge_indices: HashSet<usize> = HashSet::new();

        while let Some(node_id) = queue.pop_front() {
            if let Some(edge_indices) = incoming.get(node_id.as_str()) {
                for &edge_idx in edge_indices {
                    failure_edge_indices.insert(edge_idx);
                    let parent = &self.edges[edge_idx].from;
                    if visited_nodes.insert(parent.clone()) {
                        queue.push_back(parent.clone());
                    }
                }
            }
        }

        for idx in failure_edge_indices {
            self.edges[idx].is_failure_path = true;
        }
    }

    /// Distributes fee/resource attribution across nodes.
    ///
    /// - If nodes already carry per-frame `cpu_insns` (from `core_metrics`), computes
    ///   exact `share_percent` and distributes `resource_fee_stroops` (or `total_fee_stroops`)
    ///   proportionally by CPU instructions with `FeeAttributionSource::ExactMetrics`.
    /// - Otherwise, if transaction-level `resource_fee_stroops` or `total_fee_stroops` is
    ///   present, distributes proportionally across nodes by inverse-depth / equal weight
    ///   and marks `FeeAttributionSource::ProportionalEstimate`.
    pub fn attribute_fees(&mut self) {
        if self.nodes.is_empty() {
            return;
        }

        let tx_fee = self
            .metadata
            .resource_fee_stroops
            .or(self.metadata.total_fee_stroops);

        let sum_cpu: u64 = self.nodes.iter().filter_map(|n| n.fee.cpu_insns).sum();
        let has_exact_cpu = sum_cpu > 0;

        if has_exact_cpu {
            let total_cpu = self.metadata.total_cpu_insns.unwrap_or(sum_cpu).max(1);
            for node in &mut self.nodes {
                if let Some(cpu) = node.fee.cpu_insns {
                    let share = (cpu as f64 / total_cpu as f64) * 100.0;
                    node.fee.share_percent = Some((share * 10.0).round() / 10.0);
                    if let Some(fee) = tx_fee {
                        node.fee.fee_stroops =
                            Some(((fee as f64) * (cpu as f64 / total_cpu as f64)).round() as u64);
                    }
                    node.fee.source = FeeAttributionSource::ExactMetrics;
                }
            }
            return;
        }

        if let Some(fee) = tx_fee {
            // Weight deeper leaf calls slightly less than orchestrating roots, or uniform if flat.
            let weights: Vec<f64> = self
                .nodes
                .iter()
                .map(|n| 1.0 / (1.0 + (n.depth as f64) * 0.25))
                .collect();
            let total_weight: f64 = weights.iter().sum::<f64>().max(1e-9);

            for (node, weight) in self.nodes.iter_mut().zip(weights.iter()) {
                let ratio = weight / total_weight;
                node.fee.share_percent = Some((ratio * 1000.0).round() / 10.0);
                node.fee.fee_stroops = Some(((fee as f64) * ratio).round() as u64);
                node.fee.source = FeeAttributionSource::ProportionalEstimate;
            }
        }
    }

    /// Detects directed cycles in the call graph (useful for static workspace analysis).
    pub fn detect_cycles(&self) -> Vec<Vec<String>> {
        let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
        for edge in &self.edges {
            adj.entry(edge.from.as_str())
                .or_default()
                .push(edge.to.as_str());
        }

        let mut state: HashMap<&str, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=done
        let mut stack: Vec<String> = Vec::new();
        let mut cycles: Vec<Vec<String>> = Vec::new();

        for node in &self.nodes {
            if !state.contains_key(node.id.as_str()) {
                dfs_cycles(node.id.as_str(), &adj, &mut state, &mut stack, &mut cycles);
            }
        }

        cycles
    }

    /// Applies human-readable labels to nodes matching `contract_id`.
    pub fn apply_labels(&mut self, labels: &HashMap<String, String>) {
        if labels.is_empty() {
            return;
        }
        for node in &mut self.nodes {
            if let Some(name) = labels.get(&node.contract_id) {
                node.label = name.clone();
            }
        }
    }

    /// Returns a copy of the graph truncated to nodes with `depth <= max_depth`.
    pub fn truncate_depth(&self, max_depth: usize) -> CallGraph {
        let kept_nodes: Vec<GraphNode> = self
            .nodes
            .iter()
            .filter(|n| n.depth <= max_depth)
            .cloned()
            .collect();
        let kept_ids: HashSet<&str> = kept_nodes.iter().map(|n| n.id.as_str()).collect();
        let kept_edges: Vec<GraphEdge> = self
            .edges
            .iter()
            .filter(|e| kept_ids.contains(e.from.as_str()) && kept_ids.contains(e.to.as_str()))
            .cloned()
            .collect();

        CallGraph {
            mode: self.mode,
            title: self.title.clone(),
            nodes: kept_nodes,
            edges: kept_edges,
            metadata: self.metadata.clone(),
        }
    }

    /// Returns the root node IDs (nodes with no incoming edges).
    pub fn root_ids(&self) -> Vec<String> {
        let targets: HashSet<&str> = self.edges.iter().map(|e| e.to.as_str()).collect();
        self.nodes
            .iter()
            .filter(|n| !targets.contains(n.id.as_str()))
            .map(|n| n.id.clone())
            .collect()
    }
}

fn dfs_cycles<'a>(
    u: &'a str,
    adj: &HashMap<&'a str, Vec<&'a str>>,
    state: &mut HashMap<&'a str, u8>,
    stack: &mut Vec<String>,
    cycles: &mut Vec<Vec<String>>,
) {
    state.insert(u, 1);
    stack.push(u.to_string());

    if let Some(neighbors) = adj.get(u) {
        for &v in neighbors {
            match state.get(v).copied().unwrap_or(0) {
                0 => dfs_cycles(v, adj, state, stack, cycles),
                1 => {
                    if let Some(pos) = stack.iter().position(|x| x == v) {
                        let mut cycle = stack[pos..].to_vec();
                        cycle.push(v.to_string());
                        cycles.push(cycle);
                    }
                }
                _ => {}
            }
        }
    }

    stack.pop();
    state.insert(u, 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CallKind, FeeBreakdown, GraphMode, NodeStatus};

    fn make_node(id: &str, depth: usize, status: NodeStatus, cpu: Option<u64>) -> GraphNode {
        GraphNode {
            id: id.to_string(),
            contract_id: format!("C{}", id),
            label: id.to_string(),
            function: Some("call".to_string()),
            exported_functions: vec![],
            args_preview: None,
            return_preview: None,
            status,
            error: None,
            depth,
            kind: crate::model::ContractKind::Contract,
            fee: FeeBreakdown {
                cpu_insns: cpu,
                ..Default::default()
            },
            source_location: None,
            events: vec![],
        }
    }

    fn make_edge(id: &str, from: &str, to: &str, seq: usize) -> GraphEdge {
        GraphEdge {
            id: id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            function: "call".to_string(),
            sequence: seq,
            call_kind: CallKind::DirectInvocation,
            is_failure_path: false,
            source_location: None,
            label: None,
        }
    }

    #[test]
    fn failure_path_marks_ancestors_only() {
        let mut g = CallGraph::new(GraphMode::LiveTransaction, "test");
        g.nodes = vec![
            make_node("dex", 0, NodeStatus::Failed, None),
            make_node("oracle", 1, NodeStatus::Success, None),
            make_node("vault", 1, NodeStatus::Failed, None),
            make_node("sac", 2, NodeStatus::Panicked, None),
        ];
        g.edges = vec![
            make_edge("e1", "dex", "oracle", 1),
            make_edge("e2", "dex", "vault", 2),
            make_edge("e3", "vault", "sac", 3),
        ];

        g.mark_failure_path();
        assert!(!g.edges[0].is_failure_path); // dex -> oracle succeeded
        assert!(g.edges[1].is_failure_path); // dex -> vault on failure path
        assert!(g.edges[2].is_failure_path); // vault -> sac on failure path
    }

    #[test]
    fn exact_fee_attribution_uses_cpu_insns() {
        let mut g = CallGraph::new(GraphMode::LiveTransaction, "test");
        g.metadata.resource_fee_stroops = Some(1000);
        g.nodes = vec![
            make_node("a", 0, NodeStatus::Success, Some(250)),
            make_node("b", 1, NodeStatus::Success, Some(750)),
        ];
        g.attribute_fees();

        assert_eq!(g.nodes[0].fee.fee_stroops, Some(250));
        assert_eq!(g.nodes[1].fee.fee_stroops, Some(750));
        assert_eq!(g.nodes[0].fee.source, FeeAttributionSource::ExactMetrics);
    }

    #[test]
    fn cycle_detection_finds_mutual_recursion() {
        let mut g = CallGraph::new(GraphMode::StaticWorkspace, "test");
        g.nodes = vec![
            make_node("a", 0, NodeStatus::Success, None),
            make_node("b", 0, NodeStatus::Success, None),
        ];
        g.edges = vec![make_edge("e1", "a", "b", 1), make_edge("e2", "b", "a", 2)];
        let cycles = g.detect_cycles();
        assert_eq!(cycles.len(), 1);
        assert_eq!(cycles[0], vec!["a", "b", "a"]);
    }

    #[test]
    fn apply_labels_overrides_matching_contract_ids() {
        let mut g = CallGraph::new(GraphMode::LiveTransaction, "test");
        g.nodes = vec![make_node("DEX123", 0, NodeStatus::Success, None)];
        let mut labels = HashMap::new();
        labels.insert("CDEX123".to_string(), "Soroswap Router".to_string());
        g.apply_labels(&labels);
        assert_eq!(g.nodes[0].label, "Soroswap Router");
    }
}

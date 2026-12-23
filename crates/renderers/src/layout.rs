use std::collections::HashMap;

use graph_core::CallGraph;

use crate::LayoutDirection;

#[derive(Debug, Clone)]
pub struct PositionedNode {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone)]
pub struct RoutedEdge {
    pub index: usize,
    pub x1: f64,
    pub y1: f64,
    pub cx1: f64,
    pub cy1: f64,
    pub cx2: f64,
    pub cy2: f64,
    pub x2: f64,
    pub y2: f64,
    pub label_x: f64,
    pub label_y: f64,
}

#[derive(Debug, Clone)]
pub struct GraphLayout {
    pub width: f64,
    pub height: f64,
    pub nodes: Vec<PositionedNode>,
    pub edges: Vec<RoutedEdge>,
}

const NODE_W: f64 = 240.0;
const NODE_H: f64 = 96.0;
const H_GAP: f64 = 56.0;
const V_GAP: f64 = 72.0;
const PAD_X: f64 = 48.0;
const HEADER_H: f64 = 76.0;
const PAD_BOTTOM: f64 = 48.0;

pub fn compute_layout(graph: &CallGraph, direction: LayoutDirection) -> GraphLayout {
    if graph.nodes.is_empty() {
        return GraphLayout {
            width: 640.0,
            height: 240.0,
            nodes: vec![],
            edges: vec![],
        };
    }

    let mut id_to_idx: HashMap<&str, usize> = HashMap::new();
    for (i, n) in graph.nodes.iter().enumerate() {
        id_to_idx.insert(n.id.as_str(), i);
    }

    // Group nodes by depth layer
    let max_depth = graph.nodes.iter().map(|n| n.depth).max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_depth + 1];
    for (i, n) in graph.nodes.iter().enumerate() {
        layers[n.depth].push(i);
    }

    // Simple barycenter ordering pass to reduce crossings
    let mut parent_map: HashMap<usize, Vec<usize>> = HashMap::new();
    for e in &graph.edges {
        if let (Some(&u), Some(&v)) = (id_to_idx.get(e.from.as_str()), id_to_idx.get(e.to.as_str()))
        {
            parent_map.entry(v).or_default().push(u);
        }
    }

    let mut pos_in_layer: HashMap<usize, f64> = HashMap::new();
    for (pos, &idx) in layers[0].iter().enumerate() {
        pos_in_layer.insert(idx, pos as f64);
    }
    for layer in layers.iter_mut().skip(1) {
        layer.sort_by(|&a, &b| {
            let ba = barycenter(a, &parent_map, &pos_in_layer);
            let bb = barycenter(b, &parent_map, &pos_in_layer);
            ba.partial_cmp(&bb).unwrap_or(std::cmp::Ordering::Equal)
        });
        for (pos, &idx) in layer.iter().enumerate() {
            pos_in_layer.insert(idx, pos as f64);
        }
    }

    let max_layer_len = layers.iter().map(|l| l.len()).max().unwrap_or(1).max(1);
    let mut positioned = vec![
        PositionedNode {
            index: 0,
            x: 0.0,
            y: 0.0,
            width: NODE_W,
            height: NODE_H,
        };
        graph.nodes.len()
    ];

    let (canvas_w, canvas_h) = match direction {
        LayoutDirection::TopDown => {
            let content_w =
                (max_layer_len as f64) * NODE_W + ((max_layer_len.saturating_sub(1)) as f64) * H_GAP;
            let total_w = (content_w + PAD_X * 2.0).max(680.0);
            let total_h = HEADER_H
                + ((max_depth + 1) as f64) * NODE_H
                + (max_depth as f64) * V_GAP
                + PAD_BOTTOM;

            for (d, layer) in layers.iter().enumerate() {
                let lw = (layer.len() as f64) * NODE_W
                    + ((layer.len().saturating_sub(1)) as f64) * H_GAP;
                let start_x = (total_w - lw) / 2.0;
                let y = HEADER_H + (d as f64) * (NODE_H + V_GAP);
                for (i, &node_idx) in layer.iter().enumerate() {
                    let x = start_x + (i as f64) * (NODE_W + H_GAP);
                    positioned[node_idx] = PositionedNode {
                        index: node_idx,
                        x,
                        y,
                        width: NODE_W,
                        height: NODE_H,
                    };
                }
            }
            (total_w, total_h)
        }
        LayoutDirection::LeftRight => {
            let content_h =
                (max_layer_len as f64) * NODE_H + ((max_layer_len.saturating_sub(1)) as f64) * V_GAP;
            let total_w = (PAD_X * 2.0
                + ((max_depth + 1) as f64) * NODE_W
                + (max_depth as f64) * H_GAP)
                .max(680.0);
            let total_h = HEADER_H + content_h + PAD_BOTTOM;

            for (d, layer) in layers.iter().enumerate() {
                let lh = (layer.len() as f64) * NODE_H
                    + ((layer.len().saturating_sub(1)) as f64) * V_GAP;
                let start_y = HEADER_H + (content_h - lh) / 2.0;
                let x = PAD_X + (d as f64) * (NODE_W + H_GAP);
                for (i, &node_idx) in layer.iter().enumerate() {
                    let y = start_y + (i as f64) * (NODE_H + V_GAP);
                    positioned[node_idx] = PositionedNode {
                        index: node_idx,
                        x,
                        y,
                        width: NODE_W,
                        height: NODE_H,
                    };
                }
            }
            (total_w, total_h)
        }
    };

    let mut routed = Vec::with_capacity(graph.edges.len());
    for (ei, edge) in graph.edges.iter().enumerate() {
        let Some(&u) = id_to_idx.get(edge.from.as_str()) else {
            continue;
        };
        let Some(&v) = id_to_idx.get(edge.to.as_str()) else {
            continue;
        };
        let nu = &positioned[u];
        let nv = &positioned[v];

        let (x1, y1, cx1, cy1, cx2, cy2, x2, y2) = match direction {
            LayoutDirection::TopDown => {
                let sx = nu.x + nu.width / 2.0;
                let sy = nu.y + nu.height;
                let tx = nv.x + nv.width / 2.0;
                let ty = nv.y;
                let mid_y = (sy + ty) / 2.0;
                (sx, sy, sx, mid_y, tx, mid_y, tx, ty)
            }
            LayoutDirection::LeftRight => {
                let sx = nu.x + nu.width;
                let sy = nu.y + nu.height / 2.0;
                let tx = nv.x;
                let ty = nv.y + nv.height / 2.0;
                let mid_x = (sx + tx) / 2.0;
                (sx, sy, mid_x, sy, mid_x, ty, tx, ty)
            }
        };

        routed.push(RoutedEdge {
            index: ei,
            x1,
            y1,
            cx1,
            cy1,
            cx2,
            cy2,
            x2,
            y2,
            label_x: (x1 + x2) / 2.0,
            label_y: (y1 + y2) / 2.0,
        });
    }

    GraphLayout {
        width: canvas_w,
        height: canvas_h,
        nodes: positioned,
        edges: routed,
    }
}

fn barycenter(
    node_idx: usize,
    parent_map: &HashMap<usize, Vec<usize>>,
    pos_in_layer: &HashMap<usize, f64>,
) -> f64 {
    let Some(parents) = parent_map.get(&node_idx) else {
        return f64::MAX;
    };
    let sum: f64 = parents
        .iter()
        .filter_map(|p| pos_in_layer.get(p))
        .sum();
    let count = parents
        .iter()
        .filter(|p| pos_in_layer.contains_key(p))
        .count();
    if count == 0 {
        f64::MAX
    } else {
        sum / (count as f64)
    }
}

use graph_core::CallGraph;

use crate::svg::render_svg;
use crate::RenderOptions;

/// Renders a self-contained interactive HTML viewer with pan/zoom and a node inspector panel.
pub fn render_html(graph: &CallGraph, opts: &RenderOptions) -> String {
    let svg_markup = render_svg(graph, opts);
    let graph_json = serde_json::to_string(graph).unwrap_or_else(|_| "{}".to_string());
    let title = html_escape(&graph.title);

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width, initial-scale=1"/>
<title>{title} — Soroban Call Graph</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{ background: #0b1120; color: #e2e8f0; font-family: Inter, system-ui, -apple-system, sans-serif; height: 100vh; display: flex; flex-direction: column; overflow: hidden; }}
  header {{ height: 48px; background: #0f172a; border-bottom: 1px solid #1e293b; display: flex; align-items: center; justify-content: space-between; padding: 0 16px; font-size: 13px; }}
  .brand {{ font-weight: 700; color: #38bdf8; letter-spacing: 0.02em; }}
  .controls {{ display: flex; gap: 8px; }}
  button {{ background: #1e293b; color: #e2e8f0; border: 1px solid #334155; border-radius: 6px; padding: 5px 10px; font-size: 12px; cursor: pointer; }}
  button:hover {{ background: #334155; }}
  .main {{ flex: 1; display: flex; overflow: hidden; }}
  .canvas-wrap {{ flex: 1; position: relative; overflow: hidden; cursor: grab; }}
  .canvas-wrap:active {{ cursor: grabbing; }}
  #viewport {{ transform-origin: 0 0; width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; }}
  aside {{ width: 340px; background: #0f172a; border-left: 1px solid #1e293b; padding: 16px; overflow-y: auto; font-size: 13px; }}
  aside h2 {{ font-size: 14px; margin-bottom: 12px; color: #f8fafc; }}
  .kv {{ margin-bottom: 10px; }}
  .kv label {{ display: block; font-size: 11px; color: #94a3b8; text-transform: uppercase; margin-bottom: 2px; }}
  .kv code, .kv pre {{ display: block; background: #1e293b; padding: 6px 8px; border-radius: 6px; font-size: 12px; word-break: break-all; white-space: pre-wrap; }}
  .err-box {{ background: #450a0a; border: 1px solid #ef4444; color: #fecaca; padding: 8px; border-radius: 6px; margin-bottom: 10px; }}
  .hint {{ color: #64748b; font-size: 12px; margin-top: 8px; }}
</style>
</head>
<body>
<header>
  <div class="brand">stellar-contract-graph &middot; {title}</div>
  <div class="controls">
    <button onclick="resetView()">Reset Zoom</button>
    <button onclick="zoomBy(1.2)">+</button>
    <button onclick="zoomBy(0.8)">-</button>
  </div>
</header>
<div class="main">
  <div class="canvas-wrap" id="wrap">
    <div id="viewport">{svg_markup}</div>
  </div>
  <aside id="inspector">
    <h2>Node Inspector</h2>
    <p class="hint">Click any contract node in the graph to inspect its Contract ID, arguments, return value, fee share, and errors. Scroll to zoom; drag to pan.</p>
  </aside>
</div>
<script>
const GRAPH = {graph_json};
let scale = 1, tx = 0, ty = 0, dragging = false, sx = 0, sy = 0;
const vp = document.getElementById('viewport');
const wrap = document.getElementById('wrap');

function applyTransform() {{
  vp.style.transform = `translate(${{tx}}px, ${{ty}}px) scale(${{scale}})`;
}}
function resetView() {{ scale = 1; tx = 0; ty = 0; applyTransform(); }}
function zoomBy(f) {{ scale = Math.min(4, Math.max(0.25, scale * f)); applyTransform(); }}

wrap.addEventListener('wheel', e => {{
  e.preventDefault();
  zoomBy(e.deltaY < 0 ? 1.1 : 0.9);
}}, {{ passive: false }});

wrap.addEventListener('mousedown', e => {{
  if (e.target.closest('.graph-node')) return;
  dragging = true; sx = e.clientX - tx; sy = e.clientY - ty;
}});
window.addEventListener('mousemove', e => {{
  if (!dragging) return;
  tx = e.clientX - sx; ty = e.clientY - sy; applyTransform();
}});
window.addEventListener('mouseup', () => dragging = false);

document.querySelectorAll('.graph-node').forEach(el => {{
  el.addEventListener('click', () => {{
    const id = el.getAttribute('data-node-id');
    const node = (GRAPH.nodes || []).find(n => n.id === id);
    if (!node) return;
    const insp = document.getElementById('inspector');
    let html = `<h2>${{esc(node.label)}}</h2>`;
    if (node.error) html += `<div class="err-box"><strong>${{esc(node.status.toUpperCase())}}</strong>: ${{esc(node.error)}}</div>`;
    html += field('Contract ID', node.contract_id);
    if (node.function) html += field('Function', node.function + '()');
    if (node.args_preview) html += field('Arguments', node.args_preview);
    if (node.return_preview) html += field('Return Value', node.return_preview);
    if (node.fee && node.fee.fee_stroops != null) {{
      html += field('Fee Share', `${{node.fee.fee_stroops}} stroops (${{node.fee.share_percent ?? 0}}%) [${{node.fee.source}}]`);
    }}
    if (node.fee && node.fee.cpu_insns != null) html += field('CPU Instructions', String(node.fee.cpu_insns));
    if (node.source_location) html += field('Source', node.source_location);
    if (node.exported_functions && node.exported_functions.length) html += field('Exported Functions', node.exported_functions.join(', '));
    if (node.events && node.events.length) html += field('Events', node.events.join('\n'));
    insp.innerHTML = html;
  }});
}});

function field(label, val) {{
  return `<div class="kv"><label>${{esc(label)}}</label><code>${{esc(String(val))}}</code></div>`;
}}
function esc(s) {{
  return s.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');
}}
</script>
</body>
</html>"##
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

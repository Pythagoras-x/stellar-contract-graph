use graph_core::CallGraph;

use crate::svg::render_svg;
use crate::RenderOptions;

/// Renders a self-contained interactive HTML viewer with pan/zoom, search, execution timeline,
/// SVG/JSON export, and a node inspector panel.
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
  header {{ height: 50px; background: #0f172a; border-bottom: 1px solid #1e293b; display: flex; align-items: center; justify-content: space-between; padding: 0 16px; font-size: 13px; gap: 12px; }}
  .brand {{ font-weight: 700; color: #38bdf8; letter-spacing: 0.02em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
  .controls {{ display: flex; align-items: center; gap: 8px; flex-shrink: 0; }}
  #search {{ background: #1e293b; color: #e2e8f0; border: 1px solid #334155; border-radius: 6px; padding: 5px 10px; font-size: 12px; width: 210px; outline: none; }}
  #search:focus {{ border-color: #38bdf8; }}
  button {{ background: #1e293b; color: #e2e8f0; border: 1px solid #334155; border-radius: 6px; padding: 5px 10px; font-size: 12px; cursor: pointer; }}
  button:hover {{ background: #334155; }}
  .main {{ flex: 1; display: flex; overflow: hidden; }}
  .canvas-wrap {{ flex: 1; position: relative; overflow: hidden; cursor: grab; }}
  .canvas-wrap:active {{ cursor: grabbing; }}
  #viewport {{ transform-origin: 0 0; width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; }}
  .graph-node.dimmed {{ opacity: 0.2; }}
  .graph-node.selected rect:first-of-type {{ stroke: #38bdf8 !important; stroke-width: 2.8 !important; }}
  aside {{ width: 360px; background: #0f172a; border-left: 1px solid #1e293b; display: flex; flex-direction: column; overflow: hidden; font-size: 13px; }}
  .panel {{ padding: 14px 16px; overflow-y: auto; }}
  #inspector {{ flex: 1; border-bottom: 1px solid #1e293b; }}
  #timeline-wrap {{ height: 42%; display: flex; flex-direction: column; overflow: hidden; }}
  #timeline-wrap h2 {{ padding: 12px 16px 8px; font-size: 13px; color: #94a3b8; text-transform: uppercase; letter-spacing: 0.04em; border-bottom: 1px solid #1e293b; }}
  #timeline {{ flex: 1; overflow-y: auto; padding: 8px; }}
  .tl-item {{ display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 8px; border-radius: 6px; cursor: pointer; font-size: 12px; margin-bottom: 4px; border: 1px solid transparent; }}
  .tl-item:hover {{ background: #1e293b; }}
  .tl-item.active {{ background: #1e293b; border-color: #38bdf8; }}
  .tl-title {{ overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
  .badge {{ font-size: 10px; font-weight: 700; padding: 2px 6px; border-radius: 999px; flex-shrink: 0; }}
  .b-success {{ background: #064e3b; color: #34d399; }}
  .b-caught_error {{ background: #431407; color: #fb923c; }}
  .b-failed {{ background: #450a0a; color: #f87171; }}
  .b-panicked {{ background: #7f1d1d; color: #fecaca; }}
  .b-unresolved {{ background: #451a03; color: #fbbf24; }}
  aside h2 {{ font-size: 14px; margin-bottom: 10px; color: #f8fafc; }}
  .kv {{ margin-bottom: 10px; }}
  .kv label {{ display: block; font-size: 11px; color: #94a3b8; text-transform: uppercase; margin-bottom: 2px; }}
  .kv code, .kv pre {{ display: block; background: #1e293b; padding: 6px 8px; border-radius: 6px; font-size: 12px; word-break: break-all; white-space: pre-wrap; }}
  .err-box {{ background: #450a0a; border: 1px solid #ef4444; color: #fecaca; padding: 8px; border-radius: 6px; margin-bottom: 10px; }}
  .caught-box {{ background: #431407; border: 1px solid #f97316; color: #fed7aa; padding: 8px; border-radius: 6px; margin-bottom: 10px; }}
  .hint {{ color: #64748b; font-size: 12px; margin-top: 8px; }}
</style>
</head>
<body>
<header>
  <div class="brand">stellar-contract-graph &middot; {title}</div>
  <div class="controls">
    <input id="search" type="search" placeholder="Filter nodes (ID, fn, error)..."/>
    <button onclick="downloadSvg()">Download SVG</button>
    <button onclick="downloadJson()">Download JSON</button>
    <button onclick="resetView()">Reset Zoom</button>
    <button onclick="zoomBy(1.2)">+</button>
    <button onclick="zoomBy(0.8)">-</button>
  </div>
</header>
<div class="main">
  <div class="canvas-wrap" id="wrap">
    <div id="viewport">{svg_markup}</div>
  </div>
  <aside>
    <div id="inspector" class="panel">
      <h2>Node Inspector</h2>
      <p class="hint">Click any contract node or timeline entry to inspect its Contract ID, arguments, return value, fee share, and errors. Scroll to zoom; drag to pan.</p>
    </div>
    <div id="timeline-wrap">
      <h2>Execution Timeline</h2>
      <div id="timeline"></div>
    </div>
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

function selectNode(id) {{
  const node = (GRAPH.nodes || []).find(n => n.id === id);
  if (!node) return;

  document.querySelectorAll('.graph-node').forEach(el => {{
    el.classList.toggle('selected', el.getAttribute('data-node-id') === id);
  }});
  document.querySelectorAll('.tl-item').forEach(el => {{
    el.classList.toggle('active', el.getAttribute('data-node-id') === id);
  }});

  const insp = document.getElementById('inspector');
  let html = `<h2>${{esc(node.label)}}</h2>`;
  if (node.error) {{
    const boxCls = node.status === 'caught_error' ? 'caught-box' : 'err-box';
    const label = node.status === 'caught_error' ? 'CAUGHT ERROR' : node.status.toUpperCase();
    html += `<div class="${{boxCls}}"><strong>${{esc(label)}}</strong>: ${{esc(node.error)}}</div>`;
  }}
  html += field('Contract ID', node.contract_id);
  html += field('Status', node.status);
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
}}

document.querySelectorAll('.graph-node').forEach(el => {{
  el.addEventListener('click', () => selectNode(el.getAttribute('data-node-id')));
}});

const tl = document.getElementById('timeline');
(GRAPH.nodes || []).forEach(node => {{
  const row = document.createElement('div');
  row.className = 'tl-item';
  row.setAttribute('data-node-id', node.id);
  const indent = '&nbsp;'.repeat((node.depth || 0) * 2);
  const fnPart = node.function ? `::${{esc(node.function)}}()` : '';
  const badgeCls = 'b-' + (node.status || 'success');
  const badgeText = node.status === 'caught_error' ? 'CAUGHT' : (node.status || 'ok').toUpperCase();
  row.innerHTML = `<span class="tl-title">${{indent}}${{esc(node.label)}}${{fnPart}}</span><span class="badge ${{badgeCls}}">${{esc(badgeText)}}</span>`;
  row.addEventListener('click', () => selectNode(node.id));
  tl.appendChild(row);
}});

document.getElementById('search').addEventListener('input', e => {{
  const q = e.target.value.trim().toLowerCase();
  const matching = new Set();
  (GRAPH.nodes || []).forEach(n => {{
    const hay = [n.label, n.contract_id, n.function, n.error, n.args_preview].filter(Boolean).join(' ').toLowerCase();
    if (!q || hay.includes(q)) matching.add(n.id);
  }});
  document.querySelectorAll('.graph-node').forEach(el => {{
    el.classList.toggle('dimmed', !matching.has(el.getAttribute('data-node-id')));
  }});
  document.querySelectorAll('.tl-item').forEach(el => {{
    el.style.display = matching.has(el.getAttribute('data-node-id')) ? 'flex' : 'none';
  }});
}});

function downloadBlob(content, mime, filename) {{
  const blob = new Blob([content], {{ type: mime }});
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url; a.download = filename; a.click();
  URL.revokeObjectURL(url);
}}
function downloadSvg() {{
  const svg = vp.querySelector('svg');
  if (svg) downloadBlob(svg.outerHTML, 'image/svg+xml', 'call-graph.svg');
}}
function downloadJson() {{
  downloadBlob(JSON.stringify(GRAPH, null, 2), 'application/json', 'call-graph.json');
}}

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

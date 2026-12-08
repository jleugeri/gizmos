// Small SVG drawing of an fsm config's state graph: layered from the initial state (breadth
// first), one row per layer. Edges: solid = button action, dashed = `after` (timed), dotted =
// `always` (eventless); `[guard]` appended to labels; self-loops for internal transitions.

import { formatGuard } from './fsm-syntax.js';

const NS = 'http://www.w3.org/2000/svg';
const NODE_W = 112;
const NODE_H = 34;
const ROW_H = 92;
const COL_W = 138;
const PAD = 26;
const TOP = 52; // room for self-loops above the first row

function svgEl(tag, attrs = {}, text) {
  const n = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== undefined && v !== null) n.setAttribute(k, String(v));
  if (text !== undefined) n.textContent = text;
  return n;
}

const clip = (s, n) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** Every outgoing edge of a state: { to, kind: action|after|always, label }. */
export function stateEdges(id, st) {
  const out = [];
  const guard = (t) => (t.guard ? ` [${formatGuard(t.guard)}]` : '');
  for (const [action, spec] of Object.entries(st.transitions || {})) {
    for (const t of Array.isArray(spec) ? spec : [spec]) {
      out.push({ to: t.to || id, kind: 'action', label: `${t.label || action}${guard(t)}` });
    }
  }
  for (const t of st.after || []) out.push({ to: t.to || id, kind: 'after', label: `⏱ ${t.delay_s ?? 0}s${guard(t)}` });
  for (const t of st.always || []) out.push({ to: t.to || id, kind: 'always', label: `${t.guard ? formatGuard(t.guard) : 'always'}` });
  return out;
}

/** Breadth-first layers from the initial state; unreachable states go in a last layer. */
function layers(cfg) {
  const ids = Object.keys(cfg.states);
  const layerOf = new Map();
  const start = cfg.states[cfg.initial] ? cfg.initial : ids[0];
  const rows = [];
  if (start !== undefined) {
    layerOf.set(start, 0);
    const queue = [start];
    while (queue.length) {
      const id = queue.shift();
      const l = layerOf.get(id);
      (rows[l] = rows[l] || []).push(id);
      for (const e of stateEdges(id, cfg.states[id])) {
        if (cfg.states[e.to] && !layerOf.has(e.to)) {
          layerOf.set(e.to, l + 1);
          queue.push(e.to);
        }
      }
    }
  }
  const lost = ids.filter((id) => !layerOf.has(id));
  if (lost.length) rows.push(lost);
  return { rows, unreachable: new Set(lost) };
}

/** Point where the ray from the node centre towards (tx, ty) leaves the node box. */
function boxExit(c, tx, ty) {
  const dx = tx - c.x;
  const dy = ty - c.y;
  if (!dx && !dy) return { x: c.x, y: c.y };
  const s = Math.min(dx ? NODE_W / 2 / Math.abs(dx) : Infinity, dy ? NODE_H / 2 / Math.abs(dy) : Infinity);
  return { x: c.x + dx * s, y: c.y + dy * s };
}

/**
 * Build the graph. Returns `{ svg, setLive(stateId) }`; `onPick(stateId)` fires on node clicks.
 */
export function stateGraphSvg(cfg, { onPick } = {}) {
  const { rows, unreachable } = layers(cfg);
  const cols = Math.max(1, ...rows.map((r) => r.length));
  const width = Math.max(cols * COL_W, 2 * COL_W) + 2 * PAD + 120; // side margins for back edges
  const height = TOP + (rows.length - 1) * ROW_H + NODE_H / 2 + PAD;
  const pos = new Map();
  rows.forEach((row, ri) => {
    const span = row.length * COL_W;
    row.forEach((id, ci) => pos.set(id, { x: (width - span) / 2 + COL_W * (ci + 0.5), y: TOP + ri * ROW_H }));
  });

  const svg = svgEl('svg', { viewBox: `0 0 ${width} ${height}`, class: 'studio-fsm-svg', width: '100%' });
  svg.style.maxHeight = `${Math.max(height, 140)}px`;
  const marker = svgEl('marker', { id: 'fsmArrow', viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto-start-reverse' });
  marker.append(svgEl('path', { d: 'M0,0 L10,5 L0,10 z', class: 'fsm-arrowhead' }));
  const defs = svgEl('defs');
  defs.append(marker);
  svg.append(defs);

  const edgeLayer = svgEl('g');
  const labelLayer = svgEl('g');
  const nodeLayer = svgEl('g');
  svg.append(edgeLayer, labelLayer, nodeLayer);

  // One arrow per transition; parallel ones (same from → to) fan out.
  const backIdx = new Map();
  for (const [from, st] of Object.entries(cfg.states)) {
    const pairIdx = new Map();
    const groups = stateEdges(from, st).map((e) => {
      const to = cfg.states[e.to] ? e.to : null;
      const k = pairIdx.get(to) || 0;
      pairIdx.set(to, k + 1);
      return { to, kind: e.kind, labels: [e.label], k };
    });
    const a = pos.get(from);
    let loopIdx = 0;
    for (const g of groups) {
      const full = g.labels.join(', ');
      const text = clip(full, 26);
      const cls = `fsm-edge ${g.kind}${g.to ? '' : ' broken'}`;
      let d;
      let lx;
      let ly;
      if (!g.to) {
        // Target missing: short stub with a cross.
        d = `M${a.x + NODE_W / 2},${a.y} l18,0`;
        lx = a.x + NODE_W / 2 + 22;
        ly = a.y - 4;
      } else if (g.to === from) {
        // Self-loop over the top of the node (internal transitions and explicit self-targets).
        const k = loopIdx++;
        const x0 = a.x - 22 + k * 14;
        const y0 = a.y - NODE_H / 2;
        const h = 26 + k * 6;
        d = `M${x0},${y0} C${x0 - 14},${y0 - h} ${x0 + 30},${y0 - h} ${x0 + 16},${y0}`;
        lx = x0 + 8;
        ly = y0 - h + 2;
      } else {
        const b = pos.get(g.to);
        const span = Math.round((a.y - b.y) / ROW_H);
        if (span > 0) {
          // Back edge (to an earlier row): a nested arc out of whichever side the two states
          // lean towards, so it does not cross the states in between.
          backIdx.set(g.to, (backIdx.get(g.to) || 0) + 1);
          const n = backIdx.get(g.to) - 1;
          const side = (a.x + b.x) / 2 < width / 2 - 1 ? -1 : 1;
          const p0 = { x: a.x + (side * NODE_W) / 2, y: a.y + 4 };
          const p1 = { x: b.x + (side * NODE_W) / 2, y: b.y + 4 + n * 4 };
          const edge = side < 0 ? Math.min(a.x, b.x) : Math.max(a.x, b.x);
          const cx = edge + side * (NODE_W / 2 + 26 + 18 * span + 10 * n);
          const cy = (p0.y + p1.y) / 2;
          d = `M${p0.x},${p0.y} C${cx},${p0.y} ${cx},${p1.y} ${p1.x},${p1.y}`;
          lx = 0.125 * p0.x + 0.75 * cx + 0.125 * p1.x;
          ly = cy;
        } else {
          const dx = b.x - a.x;
          const dy = b.y - a.y;
          const len = Math.hypot(dx, dy) || 1;
          // Bend left of the travel direction so A→B and B→A separate; each further
          // transition between the same two states bends wider.
          const bend = 16 + g.k * 22 + (span < 0 ? (-span - 1) * 30 : 0);
          const nx = (-dy / len) * bend;
          const ny = (dx / len) * bend;
          const cx = (a.x + b.x) / 2 + nx;
          const cy = (a.y + b.y) / 2 + ny;
          const p0 = boxExit(a, cx, cy);
          const p1 = boxExit(b, cx, cy);
          d = `M${p0.x},${p0.y} Q${cx},${cy} ${p1.x},${p1.y}`;
          lx = 0.25 * p0.x + 0.5 * cx + 0.25 * p1.x;
          ly = 0.25 * p0.y + 0.5 * cy + 0.25 * p1.y;
        }
      }
      const path = svgEl('path', { d, class: cls, 'marker-end': g.to ? 'url(#fsmArrow)' : null });
      path.append(svgEl('title', {}, `${from} → ${g.to || '(missing state)'}: ${full}`));
      edgeLayer.append(path);
      const label = svgEl('text', { x: lx, y: ly, class: `fsm-edge-label ${g.kind}`, 'text-anchor': 'middle', 'dominant-baseline': 'middle' }, text);
      label.append(svgEl('title', {}, full));
      labelLayer.append(label);
    }
  }

  // Entry arrow into the initial state.
  const init = pos.get(cfg.initial);
  if (init) {
    edgeLayer.append(
      svgEl('path', { d: `M${init.x - NODE_W / 2 - 22},${init.y} L${init.x - NODE_W / 2},${init.y}`, class: 'fsm-edge action', 'marker-end': 'url(#fsmArrow)' })
    );
  }

  const nodes = new Map();
  for (const [id, p] of pos) {
    const st = cfg.states[id];
    const g = svgEl('g', { class: `fsm-node${unreachable.has(id) ? ' unreachable' : ''}${id === cfg.initial ? ' initial' : ''}`, transform: `translate(${p.x - NODE_W / 2},${p.y - NODE_H / 2})` });
    g.append(svgEl('rect', { width: NODE_W, height: NODE_H, rx: 8 }));
    g.append(svgEl('text', { x: NODE_W / 2, y: st.label && st.label !== id ? 14 : NODE_H / 2, 'text-anchor': 'middle', 'dominant-baseline': 'middle', class: 'fsm-node-label' }, clip(st.label || id, 16)));
    if (st.label && st.label !== id) {
      g.append(svgEl('text', { x: NODE_W / 2, y: 26, 'text-anchor': 'middle', 'dominant-baseline': 'middle', class: 'fsm-node-id' }, clip(id, 18)));
    }
    g.append(svgEl('title', {}, `${id}${unreachable.has(id) ? ' (unreachable from the initial state)' : ''}`));
    g.addEventListener('click', () => onPick?.(id));
    nodeLayer.append(g);
    nodes.set(id, g);
  }

  return {
    svg,
    setLive(stateId) {
      for (const [id, g] of nodes) g.classList.toggle('live', id === stateId);
    },
  };
}

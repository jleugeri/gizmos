// fsm editor's views (editor.js mounts them).
//   graph        the machine, drawn by the package (gizmo-player's fsm_graph): drag a state to move
//                it, drag from the handle on a state's edge to draw a transition (onto a state, or
//                onto empty space for a new one), click a state or a transition to select it.
//                It pans (drag the background, wheel) and zooms (⌘/Ctrl + wheel, the zoom
//                buttons), as schem's editor does. Over it, the memory panel: each variable, its
//                start value and what the selected state does to it (its label, unit and readout
//                behind ⋯); faint lines link the selected state to the variables it sets, the
//                selected transition to those its condition reads.
//   machine      initial state, slide time, step order
//   state        the selected state: id, label, caption, the picture keys it sets
//   transition   the selected transition: from, to, trigger, label, condition
//
// A machine: `states` (by id; `pos` is where a state sits), `transitions` (a list: `from`, `to`,
// one of `on` / `after` / `always`, an optional condition `if`, `label`) and `vars`. A
// condition is a tree (gizmo-player's `Cond`): a number, a variable name, or
// `{ op, a, b }` (`not`: only `a`).

import { el, field, parseConfig, writeConfig, tableEditor } from '../ui.js';

const NODE_W = 112; // as fsm_graph.rs draws a state

const STARTER = {
  initial: 'idle',
  transition_s: 0.25,
  vars: { n: 0 },
  states: {
    idle: { label: 'Idle', caption: '{n} pulses so far', set: {}, pos: [110, 80] },
    active: { label: 'Active', caption: 'Pulse {n}', set: { n: { op: '+=', value: 1 } }, pos: [330, 80] },
  },
  transitions: [
    { from: 'idle', to: 'active', on: 'pulse' },
    { from: 'active', to: 'idle', after: 1 },
  ],
};

/** A walkthrough of `n` steps: Prev/Next transitions along a `sequence` (the step slider). */
function walkthrough(n) {
  const ids = Array.from({ length: n }, (_, i) => `s${i + 1}`);
  const states = {};
  const transitions = [];
  ids.forEach((id, i) => {
    states[id] = { label: `Step ${i + 1}`, caption: '', set: {}, pos: [110 + 190 * i, 80] };
    if (i + 1 < n) transitions.push({ from: id, to: ids[i + 1], on: 'next_step', label: 'Next' });
    if (i > 0) transitions.push({ from: id, to: ids[i - 1], on: 'prev_step', label: 'Prev' });
  });
  return { initial: ids[0], transition_s: 0.4, sequence: ids, action_order: ['prev_step', 'next_step'], states, transitions };
}

// ---------------------------------------------------------------------------
// Variables
// ---------------------------------------------------------------------------

/** `{ name: number | { value, label, unit, readout } }` ⇄ table rows. */
function varRows(vars) {
  return Object.entries(vars || {}).map(([name, d]) =>
    typeof d === 'number'
      ? { name, value: d, label: '', unit: '', readout: true }
      : { name, value: d.value ?? 0, label: d.label || '', unit: d.unit || '', readout: d.readout !== false }
  );
}

function varsFromRows(rows) {
  const out = {};
  for (const r of rows) {
    const name = String(r.name || '').trim();
    if (!name) continue;
    out[name] =
      !r.label && !r.unit && r.readout
        ? Number(r.value) || 0
        : {
            value: Number(r.value) || 0,
            ...(r.label ? { label: r.label } : {}),
            ...(r.unit ? { unit: r.unit } : {}),
            ...(r.readout ? {} : { readout: false }),
          };
  }
  return out;
}

const startOf = (d) => (typeof d === 'number' ? d : d?.value ?? 0);

function setStart(cfg, name, v) {
  const d = cfg.vars[name];
  if (typeof d === 'object' && d) d.value = v;
  else cfg.vars[name] = v;
}

/** Rename a variable everywhere it is read or set. */
function renameVar(cfg, from, to) {
  if (!to || to === from || !/^[A-Za-z_]\w*$/.test(to) || cfg.vars?.[to] !== undefined) return false;
  const vars = {};
  for (const [k, v] of Object.entries(cfg.vars)) vars[k === from ? to : k] = v;
  cfg.vars = vars;
  for (const st of Object.values(cfg.states)) {
    if (!st.set) continue;
    const set = {};
    for (const [k, v] of Object.entries(st.set)) set[k === from ? to : k] = v.value === from ? { ...v, value: to } : v;
    st.set = set;
  }
  const re = (c) =>
    c === from ? to : c && typeof c === 'object' ? { ...c, a: re(c.a), ...(c.b !== undefined ? { b: re(c.b) } : {}) } : c;
  for (const t of cfg.transitions || []) if (t.if !== undefined) t.if = re(t.if);
  return true;
}

/** Variables a condition reads. */
function condVars(c, out = new Set()) {
  if (typeof c === 'string') out.add(c);
  else if (c && typeof c === 'object') {
    condVars(c.a, out);
    condVars(c.b, out);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Set values: `set: { key: { op, value: number | "variable" } }`
// ---------------------------------------------------------------------------

const SET_OPS = ['=', '+=', '-=', '*=', '/='].map((o) => [o, o]);
const NUM_RE = /^-?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i;
const NAME_RE = /^[A-Za-z_][\w.:()]*$/;

/** Number, or a declared variable name: `{ value }` or `{ error }`. */
function parseOperand(text, varNames) {
  const t = String(text ?? '').trim();
  if (NUM_RE.test(t)) return { value: Number(t) };
  if (!t) return { error: 'enter a number or a memory' };
  if (!NAME_RE.test(t)) return { error: `“${t}” is not a number or a name` };
  if (!varNames.includes(t)) return { error: `“${t}” is not a memory` };
  return { value: t };
}

/** Text input that only commits when `check(text)` returns no error; red with a tooltip otherwise. */
function checkedInput(value, check, commit, attrs = {}) {
  const inp = el('input', { type: 'text', value, ...attrs });
  const mark = () => {
    const err = check(inp.value);
    inp.classList.toggle('err', Boolean(err));
    inp.title = err || attrs.title || '';
    return err;
  };
  mark();
  inp.addEventListener('input', mark);
  inp.addEventListener('change', () => {
    if (!mark()) commit(inp.value);
  });
  return inp;
}

// Picture keys of the instance's SVG (from its keyframes), cached per source.
const keyCache = new Map();

function keyframeSource(inst) {
  const v = inst.views.find((x) => x.kind === 'svg');
  return v?.assets.keyframes ? { text: v.assets.keyframes } : v?.assets.keyframesUrl ? { url: v.assets.keyframesUrl } : null;
}

/** Where each key of a drawing starts (the engine's rule: 0, within the key's stops). */
function keyBases(inst) {
  const src = keyframeSource(inst);
  const text = src?.text ?? (src?.url ? keyTextCache.get(src.url) : null);
  const out = {};
  try {
    for (const [k, frames] of Object.entries(JSON.parse(text || '{}').keys || {})) {
      const cs = (frames || []).map((f) => Number(f.coord)).filter(Number.isFinite);
      out[k] = cs.length ? Math.min(Math.max(0, Math.min(...cs)), Math.max(...cs)) : 0;
    }
  } catch {}
  return out;
}
const keyTextCache = new Map();

const keysOf = (text) => {
  try {
    return Object.keys(JSON.parse(text).keys || {});
  } catch {
    return [];
  }
};

/** What the drawing says its keys are (`quantities`: unit, range, label; a schematic's probes). */
function pictureQuantities(inst) {
  const src = keyframeSource(inst);
  try {
    return (src?.text && JSON.parse(src.text).quantities) || {};
  } catch {
    return {};
  }
}

const GREEK = { alpha: 'α', beta: 'β', gamma: 'γ', delta: 'δ', epsilon: 'ε', eta: 'η', theta: 'θ', lambda: 'λ', mu: 'μ', pi: 'π', rho: 'ρ', sigma: 'σ', tau: 'τ', phi: 'φ', omega: 'ω', Delta: 'Δ', Omega: 'Ω' };

/** A TeX label as plain text, for places that can't render TeX (an `<option>`):
 * `V_{\mathrm{in}}` → `V_in`, `I_{M_p}` → `I_Mp`, `\tau` → `τ`. */
export function texText(tex) {
  let t = String(tex ?? '');
  for (let i = 0; i < 4; i++) {
    t = t.replace(/\\(?:mathrm|text|textrm|mathit|mathbf|operatorname)\s*\{([^{}]*)\}/g, '$1');
    t = t.replace(/([_^])\{([^{}]*)\}/g, (m, op, inner) => op + inner.replace(/[_^{}]/g, ''));
  }
  t = t.replace(/\\([A-Za-z]+)/g, (m, w) => GREEK[w] ?? (w === 'cdot' ? '·' : w === 'times' ? '×' : w));
  return t.replace(/[{}]/g, '').replace(/\\[,;! ]/g, ' ');
}

/** A key's name in the Set table: `V_in · v(in) (V)` for a quantity, else the key (plain text:
 * it goes into drop-downs). */
const keyLabel = (k, q) => {
  if (!q) return k;
  const l = q.label ? texText(q.label) : '';
  return `${l && l !== k ? `${l} · ` : ''}${k}${q.unit ? ` (${q.unit})` : ''}`;
};

/** Keys now if known; otherwise null and `onLoad` runs once they are. */
function pictureKeys(inst, onLoad) {
  const src = keyframeSource(inst);
  if (!src) return [];
  if (src.text) return keysOf(src.text);
  if (keyCache.has(src.url)) return keyCache.get(src.url);
  fetch(src.url)
    .then((r) => (r.ok ? r.text() : '{}'))
    .then((t) => {
      keyTextCache.set(src.url, t);
      keyCache.set(src.url, keysOf(t));
      onLoad();
    });
  return null;
}

// ---------------------------------------------------------------------------
// Machine helpers
// ---------------------------------------------------------------------------

function renameState(cfg, from, to) {
  if (!to || to === from || cfg.states[to]) return false;
  const states = {};
  for (const [id, st] of Object.entries(cfg.states)) states[id === from ? to : id] = st;
  cfg.states = states;
  if (cfg.initial === from) cfg.initial = to;
  if (cfg.sequence) cfg.sequence = cfg.sequence.map((x) => (x === from ? to : x));
  for (const t of cfg.transitions || []) {
    if (t.from === from) t.from = to;
    if (t.to === from) t.to = to;
  }
  return true;
}

function deleteState(cfg, id) {
  delete cfg.states[id];
  cfg.transitions = (cfg.transitions || []).filter((t) => t.from !== id && t.to !== id);
  if (cfg.sequence) cfg.sequence = cfg.sequence.filter((x) => x !== id);
}

function newStateId(cfg) {
  let n = Object.keys(cfg.states).length + 1;
  while (cfg.states[`s${n}`]) n++;
  return [`s${n}`, n];
}

/** Events a transition can wait for: the gizmo's actions plus every event the machine uses. */
function eventOptions(ctx, cfg) {
  const out = new Map();
  for (const a of ctx.caps?.actions || []) if (a.id !== 'reset') out.set(a.id, a.label || a.id);
  for (const t of cfg.transitions || []) if (t.on && !out.has(t.on)) out.set(t.on, t.label || t.on);
  return out;
}

/** The machine, or null (no states yet). */
function machineOf(ctx) {
  const cfg = parseConfig(ctx);
  if (!cfg || !cfg.states || typeof cfg.states !== 'object') return null;
  if (!Array.isArray(cfg.transitions)) cfg.transitions = [];
  return cfg;
}

function startButtons(ctx) {
  const graph = el('button', { type: 'button' }, 'Start a state graph');
  graph.addEventListener('click', () => writeConfig(ctx, structuredClone(STARTER)));
  const steps = el('button', { type: 'button' }, 'Start a linear walkthrough');
  steps.addEventListener('click', () => writeConfig(ctx, walkthrough(3)));
  return el('div', { class: 'studio-btn-row' }, [graph, steps]);
}

// ---------------------------------------------------------------------------
// Graph: drag states, draw transitions, select
// ---------------------------------------------------------------------------

const SVG_NS = 'http://www.w3.org/2000/svg';
const svgEl = (tag, attrs = {}) => {
  const n = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  return n;
};

/** Every state gets the position it is drawn at, so moving one leaves the others in place. */
function pinPositions(cfg, svg) {
  for (const g of svg.querySelectorAll('[data-state]')) {
    const st = cfg.states[g.dataset.state];
    if (st && !Array.isArray(st.pos)) st.pos = [Number(g.dataset.x), Number(g.dataset.y)];
  }
}

const snap = (v) => Math.round(v / 2) * 2;

/** Draw `cfg` into `world` at 1:1 in its own coordinates (the SVG sits at its viewBox's origin,
 * so a redraw with a larger viewBox does not move what is drawn), keeping `viewBox` if given
 * (while dragging). */
function drawInto(world, ctx, cfg, viewBox) {
  world.innerHTML = ctx.draw('graph', cfg);
  const svg = world.querySelector('svg');
  svg.classList.add('studio-fsm-svg');
  if (viewBox) svg.setAttribute('viewBox', viewBox);
  const vb = svg.viewBox.baseVal;
  svg.setAttribute('width', String(vb.width));
  svg.setAttribute('height', String(vb.height));
  Object.assign(svg.style, { position: 'absolute', left: `${vb.x}px`, top: `${vb.y}px`, overflow: 'visible' });
  for (const g of svg.querySelectorAll('[data-state]')) g.classList.toggle('live', g.dataset.state === ctx.selected);
  for (const g of svg.querySelectorAll('[data-transition]')) g.classList.toggle('sel', Number(g.dataset.transition) === ctx.selectedTransition);
  return svg;
}

// Per editor session: where the graph is looked at (`x`, `y`: the graph's origin on screen, `k`:
// zoom) and how the memory panel is (collapsed, rows opened), kept across redraws.
const views = new WeakMap();
const viewOf = (ctx) => {
  if (!views.has(ctx)) views.set(ctx, { cam: null, memClosed: false, memOpen: new Set() });
  return views.get(ctx);
};
const ZOOM_MIN = 0.2;
const ZOOM_MAX = 4;

function graphView(container, ctx) {
  const cfg = machineOf(ctx);
  if (!cfg) return container.append(startButtons(ctx));
  const view = viewOf(ctx);
  const world = el('div', { class: 'studio-fsm-world' });
  const box = el('div', { class: 'studio-fsm-graph' }, [world]);
  const lines = svgEl('svg', { class: 'studio-fsm-links' });
  const zoomLabel = el('button', { type: 'button', class: 'studio-zoom-pct', title: 'Fit the graph' }, '100%');
  const zoomBtn = (label, title, f) => {
    const b = el('button', { type: 'button', title, 'aria-label': title }, label);
    b.addEventListener('click', f);
    return b;
  };
  const add = el('button', { type: 'button', class: 'primary', title: 'A new state, below the others' }, '+ State');
  const empty = !Object.keys(cfg.states).length;
  const stage = el('div', { class: 'studio-fsm-stage' }, [
    box,
    lines,
    memoryTable(ctx, cfg, () => drawLinks(stage, lines, ctx, cfg)),
    el('div', { class: 'studio-fsm-tools' }, [add]),
    el('div', { class: 'studio-fsm-zoom' }, [
      zoomBtn('−', 'Zoom out', () => zoomBy(1 / 1.25)),
      zoomLabel,
      zoomBtn('+', 'Zoom in', () => zoomBy(1.25)),
    ]),
    el(
      'div',
      { class: 'studio-fsm-hint' },
      empty
        ? 'No states yet: + State adds the first.'
        : 'Drag a state to move it, its ● onto a state to add a transition; drag the background to pan, ⌘/Ctrl + wheel to zoom.'
    ),
  ]);
  let svg;
  try {
    svg = drawInto(world, ctx, cfg);
  } catch (e) {
    box.textContent = `The graph cannot be drawn: ${e.message || e}`;
    container.append(stage);
    return;
  }

  // The camera: the graph's point (u, v) shows at (x + k·u, y + k·v) in the box.
  const apply = () => {
    const c = view.cam;
    world.style.transform = `translate(${c.x}px, ${c.y}px) scale(${c.k})`;
    zoomLabel.textContent = `${Math.round(c.k * 100)}%`;
    drawLinks(stage, lines, ctx, cfg);
  };
  const fit = () => {
    const r = box.getBoundingClientRect();
    const vb = svg.viewBox.baseVal;
    if (!r.width || !r.height || !vb.width) return;
    const k = Math.min(Math.max(Math.min((r.width - 40) / vb.width, (r.height - 40) / vb.height, 1), ZOOM_MIN), ZOOM_MAX);
    view.cam = { k, x: (r.width - vb.width * k) / 2 - vb.x * k, y: (r.height - vb.height * k) / 2 - vb.y * k };
    apply();
  };
  const zoomAt = (px, py, f) => {
    const c = view.cam;
    const k = Math.min(Math.max(c.k * f, ZOOM_MIN), ZOOM_MAX);
    view.cam = { k, x: px - ((px - c.x) * k) / c.k, y: py - ((py - c.y) * k) / c.k };
    apply();
  };
  function zoomBy(f) {
    const r = box.getBoundingClientRect();
    zoomAt(r.width / 2, r.height / 2, f);
  }
  zoomLabel.addEventListener('click', fit);
  // The graph's coordinates of a pointer event.
  const at = (ev) => {
    const r = box.getBoundingClientRect();
    const c = view.cam || { x: 0, y: 0, k: 1 };
    return { x: (ev.clientX - r.left - c.x) / c.k, y: (ev.clientY - r.top - c.y) / c.k };
  };
  box.addEventListener(
    'wheel',
    (ev) => {
      if (!view.cam) return;
      ev.preventDefault();
      const r = box.getBoundingClientRect();
      if (ev.ctrlKey || ev.metaKey) zoomAt(ev.clientX - r.left, ev.clientY - r.top, Math.exp(-ev.deltaY * 0.008));
      else {
        view.cam = { ...view.cam, x: view.cam.x - ev.deltaX, y: view.cam.y - ev.deltaY };
        apply();
      }
    },
    { passive: false }
  );

  // The handle to draw a transition from: on the right edge of the state under the pointer.
  let handleFor = null;
  const placeHandle = (id) => {
    svg.querySelector('.fsm-handle')?.remove();
    handleFor = id;
    const g = id && svg.querySelector(`[data-state="${CSS.escape(id)}"]`);
    if (!g) return;
    const h = svgEl('circle', { class: 'fsm-handle', cx: Number(g.dataset.x) + NODE_W / 2, cy: Number(g.dataset.y), r: 6 });
    h.append(Object.assign(svgEl('title'), { textContent: 'Drag onto a state to add a transition' }));
    svg.append(h);
  };

  let gesture = null; // { kind: 'move' | 'wire' | 'pan', id, start, … }
  // Pressing captures the pointer, so the browser sends the click that follows to the box, not
  // what was pressed: a press without a drag selects on release, and that click is ignored.
  let swallowClick = false;
  const nodeAt = (ev) => document.elementFromPoint(ev.clientX, ev.clientY)?.closest?.('[data-state]');

  box.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0 && ev.button !== 1) return;
    swallowClick = false;
    const viewBox = svg.getAttribute('viewBox');
    const g = ev.button === 0 && ev.target.closest?.('[data-state]');
    if (ev.button === 0 && ev.target.closest?.('.fsm-handle') && handleFor) {
      const n = svg.querySelector(`[data-state="${CSS.escape(handleFor)}"]`);
      const line = svgEl('path', { class: 'fsm-wire', 'marker-end': 'url(#fsmArrow)' });
      svg.append(line);
      gesture = { kind: 'wire', id: handleFor, start: { x: Number(n.dataset.x) + NODE_W / 2, y: Number(n.dataset.y) }, line, viewBox };
    } else if (g) {
      pinPositions(cfg, svg);
      const id = g.dataset.state;
      gesture = { kind: 'move', id, start: at(ev), pos: [...cfg.states[id].pos], moved: false, viewBox };
    } else if (ev.button === 1 || !ev.target.closest?.('[data-transition]')) {
      // The background (or the middle button anywhere): pan.
      if (!view.cam) return;
      gesture = { kind: 'pan', start: { x: ev.clientX, y: ev.clientY }, cam: { ...view.cam }, moved: false };
      box.classList.add('panning');
    } else return;
    try {
      box.setPointerCapture(ev.pointerId);
    } catch {
      // A pointer the browser does not know (a synthetic event): no capture needed.
    }
    ev.preventDefault();
  });

  box.addEventListener('pointermove', (ev) => {
    if (!gesture) {
      const g = ev.target.closest?.('[data-state]');
      if (g && g.dataset.state !== handleFor) placeHandle(g.dataset.state);
      else if (!g && !ev.target.closest?.('.fsm-handle') && handleFor) placeHandle(null);
      return;
    }
    if (gesture.kind === 'pan') {
      const dx = ev.clientX - gesture.start.x;
      const dy = ev.clientY - gesture.start.y;
      if (!gesture.moved && Math.hypot(dx, dy) < 4) return;
      gesture.moved = true;
      view.cam = { ...gesture.cam, x: gesture.cam.x + dx, y: gesture.cam.y + dy };
      apply();
      return;
    }
    const p = at(ev);
    if (gesture.kind === 'wire') {
      gesture.line.setAttribute('d', `M${gesture.start.x},${gesture.start.y} L${p.x},${p.y}`);
      return;
    }
    const dx = p.x - gesture.start.x;
    const dy = p.y - gesture.start.y;
    if (!gesture.moved && Math.hypot(dx, dy) < 3) return;
    gesture.moved = true;
    cfg.states[gesture.id].pos = [snap(gesture.pos[0] + dx), snap(gesture.pos[1] + dy)];
    svg = drawInto(world, ctx, cfg, gesture.viewBox);
    drawLinks(stage, lines, ctx, cfg);
  });

  box.addEventListener('pointerup', (ev) => {
    if (!gesture) return;
    const g = gesture;
    gesture = null;
    if (g.kind === 'pan') {
      box.classList.remove('panning');
      // A drag is not a click (which would clear the selection).
      swallowClick = g.moved;
      return;
    }
    if (g.kind === 'move') {
      if (g.moved) writeConfig(ctx, cfg);
      else {
        swallowClick = true;
        ctx.select(g.id);
      }
      return;
    }
    g.line.remove();
    const events = eventOptions(ctx, cfg);
    let to = nodeAt(ev)?.dataset.state;
    if (!to) {
      // Onto empty space: a new state there.
      const p = at(ev);
      const [id, n] = newStateId(cfg);
      pinPositions(cfg, svg);
      cfg.states[id] = { label: `State ${n}`, caption: '', set: {}, pos: [snap(p.x), snap(p.y)] };
      to = id;
    }
    const [on, label] = [...events.entries()][0] || ['next', 'Next'];
    cfg.transitions.push({ from: g.id, to, on, ...(label && label !== on ? { label } : {}) });
    ctx.selectTransition(cfg.transitions.length - 1, false);
    writeConfig(ctx, cfg);
  });
  box.addEventListener('pointercancel', () => {
    gesture?.line?.remove();
    box.classList.remove('panning');
    gesture = null;
  });

  // Click a state or a transition to select it; empty space clears the selection.
  box.addEventListener('click', (ev) => {
    if (swallowClick) {
      swallowClick = false;
      return;
    }
    const s = ev.target.closest?.('[data-state]');
    const t = ev.target.closest?.('[data-transition]');
    if (s) ctx.select(s.dataset.state);
    else if (t) ctx.selectTransition(Number(t.dataset.transition));
    else if (ctx.selected || ctx.selectedTransition !== null) ctx.select(null);
  });

  add.addEventListener('click', () => {
    pinPositions(cfg, svg);
    const ys = Object.values(cfg.states).map((s) => s.pos?.[1] ?? 0);
    const [id, n] = newStateId(cfg);
    cfg.states[id] = { label: `State ${n}`, caption: '', set: {}, pos: [110, ys.length ? Math.max(...ys) + 92 : 80] };
    // The first state is where the machine starts.
    if (!cfg.states[cfg.initial]) cfg.initial = id;
    // Out of view: fitted again, so it shows.
    const r = box.getBoundingClientRect();
    const c = view.cam;
    const [x, y] = cfg.states[id].pos;
    if (c && (y * c.k + c.y > r.height - 70 || x * c.k + c.x > r.width - 70 || x * c.k + c.x < 0)) view.cam = null;
    ctx.select(id, false);
    writeConfig(ctx, cfg);
  });
  container.append(stage);
  // Fitted when first shown; after that, where the reader left it.
  requestAnimationFrame(() => (view.cam ? apply() : fit()));
}

// ---------------------------------------------------------------------------
// Memory table, and the faint lines to it
// ---------------------------------------------------------------------------

function memoryTable(ctx, cfg, relink) {
  const view = viewOf(ctx);
  const st = ctx.selected && cfg.states[ctx.selected];
  const tr = ctx.selectedTransition !== null ? cfg.transitions[ctx.selectedTransition] : null;
  const reads = tr ? condVars(tr.if) : new Set();
  const names = Object.keys(cfg.vars || {});
  const save = () => writeConfig(ctx, cfg);
  // Label, unit and readout: a memory with none of them is stored as its start value alone.
  const setLook = (name, patch) => {
    const [r] = varRows({ [name]: cfg.vars[name] });
    cfg.vars[name] = varsFromRows([{ ...r, ...patch }])[name];
    save();
  };
  const lookInput = (name, key, attrs) => {
    const [r] = varRows({ [name]: cfg.vars[name] });
    const inp = el('input', { type: 'text', value: r[key], ...attrs });
    inp.addEventListener('change', () => setLook(name, { [key]: inp.value.trim() }));
    return inp;
  };
  // What the selected state does to a key or memory: nothing, or an operation.
  const opCellOf = (name) => {
    if (!st) return null;
    const cur = st.set?.[name];
    const op = el('select', { title: `What ${st.label || ctx.selected} does to it` }, [['', '—'], ...SET_OPS].map(([v, l]) => el('option', { value: v }, l)));
    op.value = cur ? cur.op || '=' : '';
    op.addEventListener('change', () => {
      st.set = st.set || {};
      if (!op.value) delete st.set[name];
      else st.set[name] = { op: op.value, value: cur?.value ?? (op.value === '=' ? 0 : 1) };
      save();
    });
    const val = checkedInput(
      cur ? String(cur.value) : '',
      (v) => (cur ? parseOperand(v, names).error : null),
      (v) => {
        st.set[name] = { op: op.value, value: parseOperand(v, names).value };
        save();
      },
      { placeholder: '', list: 'fsmVarNames', disabled: !cur }
    );
    return el('span', { class: 'studio-cell-pair' }, [op, val]);
  };
  // The drawing's keys first: predefined memories (start at the drawing's base; not renamed or
  // removed here).
  const bases = keyBases(ctx.inst);
  const keyRows = (pictureKeys(ctx.inst, () => ctx.render()) || [])
    .filter((k) => !names.includes(k))
    .map((name) => {
      const opCell = opCellOf(name);
      const row = el('div', { class: 'studio-mem-row studio-mem-key', dataset: { var: name }, title: 'From the drawing: a picture key, read like a memory' }, [
        el('code', { class: 'studio-mem-name' }, name),
        el('span', { class: 'studio-hint', title: 'Its start: the drawing’s base' }, name in bases ? String(bases[name]) : 'base'),
        ...(opCell ? [opCell] : []),
        el('span'),
        el('span'),
      ]);
      row.classList.toggle('set', Boolean(st?.set?.[name]));
      row.classList.toggle('read', reads.has(name));
      return row;
    });
  const rows = names.flatMap((name) => {
    const nameInp = el('input', { type: 'text', value: name, class: 'studio-mem-name', title: 'Its name in conditions and captions' });
    nameInp.addEventListener('change', () => {
      const to = nameInp.value.trim();
      if ((pictureKeys(ctx.inst, () => {}) || []).includes(to)) {
        nameInp.value = name;
        ctx.setStatus(`“${to}” is a key of the drawing: a memory needs a name of its own`, true);
      } else if (renameVar(cfg, name, to)) save();
      else {
        nameInp.value = name;
        ctx.setStatus(`“${to}” is not a free memory name`, true);
      }
    });
    const start = el('input', { type: 'number', step: 'any', value: String(startOf(cfg.vars[name])), title: 'Its value at the start' });
    start.addEventListener('change', () => {
      setStart(cfg, name, Number(start.value) || 0);
      save();
    });
    const opCell = opCellOf(name);
    const opened = view.memOpen.has(name);
    const more = el('button', { type: 'button', class: 'studio-x', title: 'Label, unit, shown in the bar', 'aria-expanded': String(opened) }, opened ? '▴' : '⋯');
    more.addEventListener('click', () => {
      if (opened) view.memOpen.delete(name);
      else view.memOpen.add(name);
      ctx.render();
    });
    const del = el('button', { type: 'button', class: 'studio-x', title: `Remove ${name}` }, '×');
    del.addEventListener('click', () => {
      delete cfg.vars[name];
      for (const s of Object.values(cfg.states)) if (s.set) delete s.set[name];
      save();
    });
    const row = el('div', { class: 'studio-mem-row', dataset: { var: name } }, [nameInp, start, ...(opCell ? [opCell] : []), more, del]);
    row.classList.toggle('set', Boolean(st?.set?.[name]));
    row.classList.toggle('read', reads.has(name));
    if (!opened) return [row];
    const show = el('input', { type: 'checkbox' });
    show.checked = varRows({ [name]: cfg.vars[name] })[0].readout;
    show.addEventListener('change', () => setLook(name, { readout: show.checked }));
    const look = el('div', { class: 'studio-mem-look' }, [
      el('label', { title: 'Its name in the control bar and captions (TeX)' }, ['Label ', lookInput(name, 'label', { placeholder: name })]),
      el('label', {}, ['Unit ', lookInput(name, 'unit', { placeholder: '' })]),
      el('label', { title: 'Show it as a number in the control bar' }, [show, ' In the bar']),
    ]);
    return [row, look];
  });
  const add = el('button', { type: 'button', class: 'studio-x', title: 'A new memory' }, '+');
  add.addEventListener('click', () => {
    cfg.vars = cfg.vars || {};
    let n = names.length + 1;
    while (cfg.vars[`m${n}`] !== undefined) n++;
    cfg.vars[`m${n}`] = 0;
    view.memClosed = false;
    save();
  });
  const toggle = el('button', { type: 'button', class: 'studio-mem-toggle', title: view.memClosed ? 'Show the memories' : 'Fold the memories away' }, `${view.memClosed ? '▸' : '▾'} Memory${names.length ? ` (${names.length})` : ''}`);
  toggle.addEventListener('click', () => {
    view.memClosed = !view.memClosed;
    ctx.render();
  });
  const cols =
    (names.length || keyRows.length) && !view.memClosed
      ? el('div', { class: 'studio-mem-row studio-mem-cols' }, [
          el('span', {}, 'name'),
          el('span', {}, 'start'),
          ...(st ? [el('span', { title: `What entering ${st.label || ctx.selected} does to it` }, `entering ${st.label || ctx.selected}`)] : []),
          el('span'),
          el('span'),
        ])
      : null;
  const head = el('div', { class: 'studio-mem-hdr' }, [
    toggle,
    el('span', { class: 'studio-mem-in' }),
    add,
  ]);
  const panel = el('div', { class: `studio-mem${view.memClosed ? ' closed' : ''}${st ? ' with-op' : ''}` }, [
    el('datalist', { id: 'fsmVarNames' }, names.map((n) => el('option', { value: n }))),
    head,
    ...(view.memClosed ? [] : [cols, ...keyRows, ...rows].filter(Boolean)),
  ]);
  panel.addEventListener('scroll', () => relink?.());
  return panel;
}

/** Faint lines: the selected state to the memories it sets, the selected transition to those its
 * condition reads. */
function drawLinks(stage, lines, ctx, cfg) {
  lines.replaceChildren();
  const svg = stage.querySelector('.studio-fsm-svg');
  if (!svg || !stage.isConnected) return;
  const sr = stage.getBoundingClientRect();
  lines.setAttribute('width', String(sr.width));
  lines.setAttribute('height', String(sr.height));
  let from = null;
  let names = [];
  if (ctx.selected && cfg.states[ctx.selected]) {
    from = svg.querySelector(`[data-state="${CSS.escape(ctx.selected)}"] rect`);
    names = Object.keys(cfg.states[ctx.selected].set || {}).filter((k) => cfg.vars?.[k] !== undefined);
  } else if (ctx.selectedTransition !== null && cfg.transitions[ctx.selectedTransition]) {
    from = svg.querySelector(`[data-transition="${ctx.selectedTransition}"] text`);
    names = [...condVars(cfg.transitions[ctx.selectedTransition].if)];
  }
  if (!from) return;
  const fr = from.getBoundingClientRect();
  const panel = stage.querySelector('.studio-mem')?.getBoundingClientRect();
  for (const name of names) {
    const row = stage.querySelector(`.studio-mem-row[data-var="${CSS.escape(name)}"]`);
    if (!row || !panel) continue;
    const rr = row.getBoundingClientRect();
    // Rows scrolled out of the panel get no line.
    if (rr.bottom < panel.top || rr.top > panel.bottom) continue;
    const x0 = rr.right - sr.left;
    const y0 = rr.top + rr.height / 2 - sr.top;
    // To the state's nearer side.
    const x1 = (fr.left + fr.right) / 2 > rr.right ? fr.left - sr.left : fr.right - sr.left;
    const y1 = fr.top + fr.height / 2 - sr.top;
    const mx = (x0 + x1) / 2;
    lines.append(svgEl('path', { d: `M${x0},${y0} C${mx},${y0} ${mx},${y1} ${x1},${y1}` }));
  }
}

// ---------------------------------------------------------------------------
// Condition builder: `a [op] b`, each side a memory, a number or a nested condition
// ---------------------------------------------------------------------------

const OPS = [
  ['>=', '≥'],
  ['>', '>'],
  ['<=', '≤'],
  ['<', '<'],
  ['==', '='],
  ['!=', '≠'],
  ['and', '∧ and'],
  ['or', '∨ or'],
  ['not', '¬ not'],
];
const KINDS = [
  ['var', 'x', 'a memory'],
  ['val', '#', 'a number'],
  ['sub', '( )', 'a condition'],
];

const kindOf = (v) => (typeof v === 'string' ? 'var' : v && typeof v === 'object' ? 'sub' : 'val');

/** A fresh condition: the first memory compared with 0. */
const freshCond = (names) => ({ op: names.length ? '>' : '==', a: names[0] ?? 0, b: 0 });

/** An editor for operand `v`; `set(next)` replaces it. */
function operandBox(v, names, set) {
  const kind = el(
    'select',
    { class: 'studio-cond-kind', title: 'A memory (x), a number (#) or a condition ( )' },
    KINDS.map(([k, l, t]) => el('option', { value: k, title: t }, l))
  );
  kind.value = kindOf(v);
  kind.addEventListener('change', () => set(kind.value === 'var' ? names[0] ?? '' : kind.value === 'val' ? 0 : freshCond(names)));
  let body;
  if (kind.value === 'var') {
    const unknown = v && !names.includes(v);
    body = el('select', { class: unknown || !v ? 'err' : '' }, [
      ...(v ? [] : [el('option', { value: '' }, names.length ? '(pick)' : '(no memory or key yet)')]),
      ...names.map((n) => el('option', { value: n }, n)),
      ...(unknown ? [el('option', { value: v }, `${v} (?)`)] : []),
    ]);
    body.value = v;
    body.addEventListener('change', () => set(body.value));
  } else if (kind.value === 'val') {
    body = el('input', { type: 'number', step: 'any', value: String(v ?? 0), class: 'studio-cond-num' });
    body.addEventListener('change', () => set(Number(body.value) || 0));
  } else {
    body = el('span', { class: 'studio-cond-paren' }, ['(', condBox(v, names, set), ')']);
  }
  return el('span', { class: 'studio-cond-operand' }, [kind, body]);
}

/** An editor for the condition node `c` (`{ op, a, b }`). */
function condBox(c, names, set) {
  const op = el('select', { class: 'studio-cond-op' }, OPS.map(([v, l]) => el('option', { value: v }, l)));
  op.value = c.op;
  op.addEventListener('change', () => {
    if (op.value === 'not') set({ op: 'not', a: c.a });
    else set({ op: op.value, a: c.a, b: c.b !== undefined ? c.b : 0 });
  });
  const a = operandBox(c.a, names, (v) => set({ ...c, a: v }));
  if (c.op === 'not') return el('span', { class: 'studio-cond' }, [op, a]);
  const b = operandBox(c.b, names, (v) => set({ ...c, b: v }));
  return el('span', { class: 'studio-cond' }, [a, op, b]);
}

/** The transition's condition: none (always taken), or a condition box. */
function conditionField(t, names, save) {
  if (t.if === undefined || t.if === null) {
    const add = el('button', { type: 'button' }, '+ Condition');
    add.addEventListener('click', () => {
      t.if = freshCond(names);
      save();
    });
    return el('div', { class: 'studio-cond-root' }, [el('span', { class: 'studio-hint' }, 'Always taken. '), add]);
  }
  const top = t.if && typeof t.if === 'object' ? t.if : { op: '!=', a: t.if, b: 0 };
  const clear = el('button', { type: 'button', class: 'studio-x', title: 'No condition' }, '×');
  clear.addEventListener('click', () => {
    delete t.if;
    save();
  });
  return el('div', { class: 'studio-cond-root' }, [
    condBox(top, names, (next) => {
      t.if = next;
      save();
    }),
    clear,
  ]);
}

// ---------------------------------------------------------------------------
// Sidebar panels
// ---------------------------------------------------------------------------

/** Sidebar: the machine's settings. */
function machineView(container, ctx) {
  const cfg = machineOf(ctx);
  if (!cfg) return;
  const save = () => writeConfig(ctx, cfg);
  const initial = el('select', {}, Object.keys(cfg.states).map((id) => el('option', { value: id }, cfg.states[id].label || id)));
  initial.value = cfg.initial || '';
  initial.addEventListener('change', () => {
    cfg.initial = initial.value;
    save();
  });
  const tween = el('input', { type: 'number', step: '0.05', min: '0', value: String(cfg.transition_s ?? 0.2) });
  tween.addEventListener('change', () => {
    cfg.transition_s = Math.max(0, parseFloat(tween.value) || 0);
    save();
  });
  const seq = el('input', { type: 'text', placeholder: 'e.g. s1, s2, s3 (blank = none)', value: (cfg.sequence || []).join(', ') });
  seq.addEventListener('change', () => {
    const ids = seq.value.split(/[\s,]+/).filter(Boolean);
    const bad = ids.find((x) => !cfg.states[x]);
    if (bad) {
      seq.classList.add('err');
      ctx.setStatus(`Step order: no state “${bad}”`, true);
      return;
    }
    if (ids.length) cfg.sequence = ids;
    else delete cfg.sequence;
    save();
  });
  container.append(
    field('Starts in', initial),
    field('Slide time between pictures (s)', tween),
    field('Step order (optional: adds a Step slider)', seq)
  );
}

function closeButton(ctx) {
  const close = el('button', { type: 'button', class: 'studio-close', title: 'Done' }, '×');
  close.addEventListener('click', () => ctx.select(null));
  return close;
}

/** Sidebar: the selected state. */
function stateView(container, ctx) {
  const cfg = machineOf(ctx);
  const id = ctx.selected;
  const st = cfg?.states[id];
  if (!st) return;
  const save = () => writeConfig(ctx, cfg);
  const varNames = Object.keys(cfg.vars || {});
  const keys = pictureKeys(ctx.inst, () => ctx.render()) || [];
  const quantities = pictureQuantities(ctx.inst);

  const idInp = el('input', { type: 'text', value: id });
  idInp.addEventListener('change', () => {
    const to = idInp.value.trim();
    if (renameState(cfg, id, to)) {
      ctx.select(to, false);
      save();
    } else {
      idInp.value = id;
      ctx.setStatus(`State id “${to}” is empty or taken`, true);
    }
  });
  const label = el('input', { type: 'text', value: st.label || '' });
  label.addEventListener('change', () => {
    st.label = label.value;
    save();
  });
  const caption = el('textarea', { class: 'studio-json-small', rows: 2, spellcheck: 'true' });
  caption.value = st.caption || '';
  caption.addEventListener('change', () => {
    st.caption = caption.value;
    save();
  });

  // What this state sets on entering it: picture keys and memories, in one table (keys are
  // predefined memories; the runtime tells them apart by name).
  const srows = Object.entries(st.set || {})
    .map(([target, v]) => ({ target, op: v?.op || '=', operand: String(v?.value ?? 0) }));
  const writeKeys = () => {
    const set = {};
    for (const r of srows) {
      const k = String(r.target || '').trim();
      if (!k) continue;
      const p = parseOperand(r.operand, varNames);
      // An operand that does not parse yet keeps its text, so nothing typed is lost.
      set[k] = { op: r.op || '=', value: p.error ? String(r.operand ?? '').trim() : p.value };
    }
    st.set = set;
  };
  const setTable = tableEditor(
    srows,
    [
      {
        key: 'target',
        label: 'Key or memory',
        type: 'custom',
        width: '1.3fr',
        render: (r, changed) => {
          const opt = ([v, l]) => el('option', { value: v, disabled: v !== r.target && srows.some((x) => x !== r && x.target === v) }, l);
          const keyOpts = keys.filter((k) => !varNames.includes(k)).map((k) => [k, keyLabel(k, quantities[k])]);
          const known = [...keys, ...varNames];
          const sel = el('select', {}, [
            el('optgroup', { label: 'From the drawing' }, keyOpts.map(opt)),
            el('optgroup', { label: 'Memory' }, varNames.map((n) => opt([n, n]))),
            ...(r.target && !known.includes(r.target) ? [opt([r.target, r.target])] : []),
          ]);
          sel.value = r.target;
          sel.addEventListener('change', () => {
            r.target = sel.value;
            changed();
          });
          return sel;
        },
      },
      { key: 'op', label: '', type: 'select', options: SET_OPS, width: '52px' },
      {
        key: 'operand',
        label: 'Value',
        type: 'custom',
        width: '1fr',
        render: (r, changed) => {
          const q = quantities[r.target];
          const [lo, hi] = q?.range || [];
          // A key set to a memory follows it live: say so (the key is not listed again).
          const follows = !varNames.includes(r.target) && (r.op || '=') === '=' && varNames.includes(String(r.operand).trim());
          const inp = checkedInput(
            r.operand,
            (v) => parseOperand(v, varNames).error,
            (v) => {
              r.operand = v.trim();
              changed();
            },
            q
              ? { list: 'fsmVarNames', placeholder: `${lo} … ${hi} ${q.unit}`, title: `In ${q.unit}: its drawing spans ${lo} to ${hi} ${q.unit} (a number or a memory)` }
              : { list: 'fsmVarNames', title: 'A number or a memory' }
          );
          return follows
            ? el('span', { class: 'studio-follows', title: `The key follows memory ${String(r.operand).trim()} while the state lasts` }, [inp, el('span', { class: 'studio-hint' }, 'follows memory')])
            : inp;
        },
      },
    ],
    {
      onChange: () => {
        writeKeys();
        save();
      },
      makeRow: () => {
        const free = [...keys, ...varNames].find((t) => !srows.some((r) => r.target === t));
        if (free === undefined) {
          ctx.setStatus(keys.length || varNames.length ? 'This state already sets every key and memory' : 'The drawing has no keys and there are no memories', true);
          return null;
        }
        return { target: free, op: '=', operand: '0' };
      },
    }
  );

  // What it does to each memory, on entering it (the same as the memory panel's column).
  const addMem = el('button', { type: 'button', title: 'A new memory (it shows in the Memory panel too)' }, '+ Memory');
  addMem.addEventListener('click', () => {
    cfg.vars = cfg.vars || {};
    let n = varNames.length + 1;
    while (cfg.vars[`m${n}`] !== undefined) n++;
    cfg.vars[`m${n}`] = 0;
    save();
  });
  const memSection = [el('div', { class: 'studio-btn-row' }, [addMem])];

  const starts = el('button', { type: 'button', disabled: id === cfg.initial }, 'Start here');
  starts.addEventListener('click', () => {
    cfg.initial = id;
    save();
  });
  const del = el('button', { type: 'button', disabled: Object.keys(cfg.states).length <= 1 || id === cfg.initial }, 'Delete state');
  del.addEventListener('click', () => {
    deleteState(cfg, id);
    ctx.select(null, false);
    save();
  });

  // `append` would print null children as text: leave them out.
  container.append(
    ...[
      el('div', { class: 'studio-state-head' }, [
        el('strong', {}, st.label || id),
        el('code', {}, ` ${id}`),
        id === cfg.initial ? el('span', { class: 'studio-badge' }, 'initial') : null,
        closeButton(ctx),
      ]),
      el('div', { class: 'studio-row2' }, [field('Id', idInp), field('Label', label)]),
      field('Caption (TeX, {memory or key})', caption),
      el('div', { class: 'studio-th', title: 'On entering it: picture keys (from the drawing) and memories' }, 'Sets'),
      setTable,
      ...memSection,
      el('div', { class: 'studio-btn-row' }, [starts, del]),
    ].filter(Boolean)
  );
}

/** Sidebar: the selected transition. */
function transitionView(container, ctx) {
  const cfg = machineOf(ctx);
  const i = ctx.selectedTransition;
  const t = cfg && i !== null ? cfg.transitions[i] : null;
  if (!t) return;
  const save = () => writeConfig(ctx, cfg);
  const names = Object.keys(cfg.vars || {});
  const pick = (key) => {
    const sel = el('select', {}, Object.keys(cfg.states).map((s) => el('option', { value: s }, cfg.states[s].label || s)));
    sel.value = t[key];
    sel.addEventListener('change', () => {
      t[key] = sel.value;
      save();
    });
    return sel;
  };

  // The trigger: an event, a delay or "as soon as".
  const AFTER = '__after';
  const ALWAYS = '__always';
  const NEW = '__new';
  const events = eventOptions(ctx, cfg);
  const trig = el('select', {}, [
    ...[...events].map(([id, l]) => el('option', { value: id }, l === id ? id : `${l} (${id})`)),
    el('option', { value: AFTER }, 'after (s)'),
    el('option', { value: ALWAYS }, 'as soon as the condition holds'),
    el('option', { value: NEW }, 'New event…'),
  ]);
  trig.value = t.on ?? (t.after !== undefined ? AFTER : ALWAYS);
  trig.addEventListener('change', () => {
    let on = null;
    if (trig.value === NEW) {
      on = (window.prompt('Event id (letters, digits, _)') || '').trim();
      if (!/^[A-Za-z_]\w*$/.test(on)) {
        if (on) ctx.setStatus(`“${on}” is not a valid event id`, true);
        return ctx.render();
      }
    }
    delete t.on;
    delete t.after;
    delete t.always;
    if (trig.value === AFTER) t.after = 1;
    else if (trig.value === ALWAYS) t.always = true;
    else t.on = on ?? trig.value;
    save();
  });
  const triggerRow = [field('When', trig)];
  if (t.after !== undefined) {
    const secs = el('input', { type: 'number', min: '0', step: '0.1', value: String(t.after) });
    secs.addEventListener('change', () => {
      t.after = Math.max(0, parseFloat(secs.value) || 0);
      save();
    });
    triggerRow.push(field('Seconds in the state', secs));
  }
  if (t.on !== undefined) {
    const label = el('input', { type: 'text', value: t.label || '', placeholder: t.on });
    label.addEventListener('change', () => {
      if (label.value.trim()) t.label = label.value.trim();
      else delete t.label;
      save();
    });
    triggerRow.push(field('Button text', label));
  }

  const del = el('button', { type: 'button' }, 'Delete transition');
  del.addEventListener('click', () => {
    cfg.transitions.splice(i, 1);
    ctx.select(null, false);
    save();
  });
  const reverse = el('button', { type: 'button', disabled: t.from === t.to }, 'Reverse');
  reverse.addEventListener('click', () => {
    [t.from, t.to] = [t.to, t.from];
    save();
  });

  container.append(
    el('div', { class: 'studio-state-head' }, [el('strong', {}, 'Transition'), el('code', {}, ` ${t.from} → ${t.to}`), closeButton(ctx)]),
    el('div', { class: 'studio-row2' }, [field('From', pick('from')), field('To', pick('to'))]),
    ...triggerRow,
    el('div', { class: 'studio-th' }, 'If'),
    // Conditions read memories, then the drawing's keys (predefined memories).
    conditionField(t, [...names, ...(pictureKeys(ctx.inst, () => ctx.render()) || []).filter((k) => !names.includes(k))], save),
    el('div', { class: 'studio-btn-row' }, [reverse, del])
  );
}

/** The views, by id: `render(container, ctx)`. */
export const fsmViews = { graph: graphView, machine: machineView, state: stateView, transition: transitionView, };

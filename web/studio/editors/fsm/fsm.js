// fsm editor's views (editor.js mounts them).
//   graph        the machine, drawn by the package (gizmo-player's fsm_graph): drag a state to move
//                it, drag from the handle on a state's edge to draw a transition (onto a state, or
//                onto empty space for a new one), click a state or a transition to select it.
//                Beside it, the memory table: each variable, its start value and what the
//                selected state does to it; faint lines link the selected state to the variables
//                it sets, the selected transition to those its condition reads.
//   machine      initial state, slide time, step order
//   state        the selected state: id, label, caption, the picture keys it sets
//   transition   the selected transition: from, to, trigger, label, condition
//   variables    the variables' labels, units and readouts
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

/** A key's name in the Set table: `V_{x} · v(x) (V)` for a quantity, else the key. */
const keyLabel = (k, q) => (q ? `${q.label && q.label !== k ? `${q.label} · ` : ''}${k} (${q.unit})` : k);

/** Keys now if known; otherwise null and `onLoad` runs once they are. */
function pictureKeys(inst, onLoad) {
  const src = keyframeSource(inst);
  if (!src) return [];
  if (src.text) return keysOf(src.text);
  if (keyCache.has(src.url)) return keyCache.get(src.url);
  fetch(src.url)
    .then((r) => (r.ok ? r.text() : '{}'))
    .then((t) => {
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

/** The point of a pointer event in the SVG's user coordinates. */
function svgPoint(svg, ev) {
  const p = svg.createSVGPoint();
  p.x = ev.clientX;
  p.y = ev.clientY;
  const m = svg.getScreenCTM();
  return m ? p.matrixTransform(m.inverse()) : { x: 0, y: 0 };
}

/** Every state gets the position it is drawn at, so moving one leaves the others in place. */
function pinPositions(cfg, svg) {
  for (const g of svg.querySelectorAll('[data-state]')) {
    const st = cfg.states[g.dataset.state];
    if (st && !Array.isArray(st.pos)) st.pos = [Number(g.dataset.x), Number(g.dataset.y)];
  }
}

const snap = (v) => Math.round(v / 2) * 2;

/** Draw `cfg` into `box` (an SVG at 1:1), keeping `viewBox` if given (while dragging). */
function drawInto(box, ctx, cfg, viewBox) {
  box.innerHTML = ctx.draw('graph', cfg);
  const svg = box.querySelector('svg');
  svg.classList.add('studio-fsm-svg');
  if (viewBox) svg.setAttribute('viewBox', viewBox);
  const vb = svg.viewBox.baseVal;
  svg.setAttribute('width', String(vb.width));
  svg.setAttribute('height', String(vb.height));
  svg.style.overflow = 'visible';
  for (const g of svg.querySelectorAll('[data-state]')) g.classList.toggle('live', g.dataset.state === ctx.selected);
  for (const g of svg.querySelectorAll('[data-transition]')) g.classList.toggle('sel', Number(g.dataset.transition) === ctx.selectedTransition);
  return svg;
}

function graphView(container, ctx) {
  const cfg = machineOf(ctx);
  if (!cfg) return container.append(startButtons(ctx));
  const box = el('div', { class: 'studio-fsm-graph' });
  const lines = svgEl('svg', { class: 'studio-fsm-links' });
  const stage = el('div', { class: 'studio-fsm-stage' }, [box, memoryTable(ctx, cfg)]);
  stage.append(lines);
  let svg;
  try {
    svg = drawInto(box, ctx, cfg);
  } catch (e) {
    box.textContent = `The graph cannot be drawn: ${e.message || e}`;
    container.append(stage);
    return;
  }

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

  let gesture = null; // { kind: 'move' | 'wire', id, start, … }
  const nodeAt = (ev) => document.elementFromPoint(ev.clientX, ev.clientY)?.closest?.('[data-state]');

  box.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    const viewBox = svg.getAttribute('viewBox');
    if (ev.target.closest?.('.fsm-handle') && handleFor) {
      const g = svg.querySelector(`[data-state="${CSS.escape(handleFor)}"]`);
      const line = svgEl('path', { class: 'fsm-wire', 'marker-end': 'url(#fsmArrow)' });
      svg.append(line);
      gesture = { kind: 'wire', id: handleFor, start: { x: Number(g.dataset.x) + NODE_W / 2, y: Number(g.dataset.y) }, line, viewBox };
    } else {
      const g = ev.target.closest?.('[data-state]');
      if (!g) return;
      pinPositions(cfg, svg);
      const id = g.dataset.state;
      gesture = { kind: 'move', id, start: svgPoint(svg, ev), pos: [...cfg.states[id].pos], moved: false, viewBox };
    }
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
    const p = svgPoint(svg, ev);
    if (gesture.kind === 'wire') {
      gesture.line.setAttribute('d', `M${gesture.start.x},${gesture.start.y} L${p.x},${p.y}`);
      return;
    }
    const dx = p.x - gesture.start.x;
    const dy = p.y - gesture.start.y;
    if (!gesture.moved && Math.hypot(dx, dy) < 3) return;
    gesture.moved = true;
    cfg.states[gesture.id].pos = [snap(gesture.pos[0] + dx), snap(gesture.pos[1] + dy)];
    svg = drawInto(box, ctx, cfg, gesture.viewBox);
    drawLinks(stage, lines, ctx, cfg);
  });

  box.addEventListener('pointerup', (ev) => {
    if (!gesture) return;
    const g = gesture;
    gesture = null;
    if (g.kind === 'move') {
      // Not moved: a click, which selects the state (below).
      if (g.moved) writeConfig(ctx, cfg);
      return;
    }
    g.line.remove();
    const events = eventOptions(ctx, cfg);
    let to = nodeAt(ev)?.dataset.state;
    if (!to) {
      // Onto empty space: a new state there.
      const p = svgPoint(svg, ev);
      const [id, n] = newStateId(cfg);
      pinPositions(cfg, svg);
      cfg.states[id] = { label: `State ${n}`, caption: '', set: {}, pos: [snap(p.x), snap(p.y)] };
      to = id;
    }
    cfg.transitions.push({ from: g.id, to, on: [...events.keys()][0] || 'next' });
    ctx.selectTransition(cfg.transitions.length - 1, false);
    writeConfig(ctx, cfg);
  });
  box.addEventListener('pointercancel', () => {
    gesture?.line?.remove();
    gesture = null;
  });

  // Click a state or a transition to select it; empty space clears the selection.
  box.addEventListener('click', (ev) => {
    const s = ev.target.closest?.('[data-state]');
    const t = ev.target.closest?.('[data-transition]');
    if (s) ctx.select(s.dataset.state);
    else if (t) ctx.selectTransition(Number(t.dataset.transition));
    else if (ctx.selected || ctx.selectedTransition !== null) ctx.select(null);
  });

  const add = el('button', { type: 'button' }, '+ State');
  add.addEventListener('click', () => {
    pinPositions(cfg, svg);
    const ys = Object.values(cfg.states).map((s) => s.pos?.[1] ?? 0);
    const [id, n] = newStateId(cfg);
    cfg.states[id] = { label: `State ${n}`, caption: '', set: {}, pos: [110, (ys.length ? Math.max(...ys) : 0) + 92] };
    ctx.select(id, false);
    writeConfig(ctx, cfg);
  });
  container.append(
    stage,
    el('div', { class: 'studio-btn-row' }, [
      add,
      el('span', { class: 'studio-hint' }, 'Drag a state to move it; drag its handle (●) onto a state to add a transition. Click either to edit it.'),
    ])
  );
  requestAnimationFrame(() => drawLinks(stage, lines, ctx, cfg));
}

// ---------------------------------------------------------------------------
// Memory table, and the faint lines to it
// ---------------------------------------------------------------------------

function memoryTable(ctx, cfg) {
  const st = ctx.selected && cfg.states[ctx.selected];
  const tr = ctx.selectedTransition !== null ? cfg.transitions[ctx.selectedTransition] : null;
  const reads = tr ? condVars(tr.if) : new Set();
  const names = Object.keys(cfg.vars || {});
  const save = () => writeConfig(ctx, cfg);
  const head = el('div', { class: 'studio-mem-row studio-mem-head' }, [
    el('span', {}, 'Memory'),
    el('span', {}, 'Start'),
    el('span', {}, st ? `In ${st.label || ctx.selected}` : ''),
    el('span'),
  ]);
  const rows = names.map((name) => {
    const nameInp = el('input', { type: 'text', value: name, class: 'studio-mem-name' });
    nameInp.addEventListener('change', () => {
      const to = nameInp.value.trim();
      if (renameVar(cfg, name, to)) save();
      else {
        nameInp.value = name;
        ctx.setStatus(`“${to}” is not a free memory name`, true);
      }
    });
    const start = el('input', { type: 'number', step: 'any', value: String(startOf(cfg.vars[name])) });
    start.addEventListener('change', () => {
      setStart(cfg, name, Number(start.value) || 0);
      save();
    });
    // What the selected state does to it: nothing, or an operation.
    let opCell = el('span');
    if (st) {
      const cur = st.set?.[name];
      const op = el('select', {}, [['', '—'], ...SET_OPS].map(([v, l]) => el('option', { value: v }, l)));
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
      opCell = el('span', { class: 'studio-cell-pair' }, [op, val]);
    }
    const del = el('button', { type: 'button', class: 'studio-x', title: `Remove ${name}` }, '×');
    del.addEventListener('click', () => {
      delete cfg.vars[name];
      for (const s of Object.values(cfg.states)) if (s.set) delete s.set[name];
      save();
    });
    const row = el('div', { class: 'studio-mem-row', dataset: { var: name } }, [nameInp, start, opCell, del]);
    row.classList.toggle('set', Boolean(st?.set?.[name]));
    row.classList.toggle('read', reads.has(name));
    return row;
  });
  const add = el('button', { type: 'button' }, '+ Memory');
  add.addEventListener('click', () => {
    cfg.vars = cfg.vars || {};
    let n = names.length + 1;
    while (cfg.vars[`m${n}`] !== undefined) n++;
    cfg.vars[`m${n}`] = 0;
    save();
  });
  return el('div', { class: 'studio-mem' }, [
    el('datalist', { id: 'fsmVarNames' }, names.map((n) => el('option', { value: n }))),
    head,
    ...rows,
    el('div', { class: 'studio-btn-row' }, [add]),
  ]);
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
  const x0 = fr.right - sr.left;
  const y0 = fr.top + fr.height / 2 - sr.top;
  for (const name of names) {
    const row = stage.querySelector(`.studio-mem-row[data-var="${CSS.escape(name)}"]`);
    if (!row) continue;
    const rr = row.getBoundingClientRect();
    const x1 = rr.left - sr.left;
    const y1 = rr.top + rr.height / 2 - sr.top;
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
      ...(v ? [] : [el('option', { value: '' }, names.length ? '(pick)' : '(no memory yet)')]),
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

/** Sidebar: how the memories show (label, unit, readout); names and start values are in the
 * memory table beside the graph. */
function variablesView(container, ctx) {
  const cfg = machineOf(ctx);
  if (!cfg) return;
  const vrows = varRows(cfg.vars);
  if (!vrows.length) return container.append(el('span', { class: 'studio-hint' }, 'Add memory in the table beside the graph.'));
  container.append(
    tableEditor(
      vrows,
      [
        { key: 'name', label: 'Memory', width: '1fr', type: 'custom', render: (r) => el('code', {}, r.name) },
        { key: 'label', label: 'Label', width: '1fr' },
        { key: 'unit', label: 'Unit', width: '0.6fr' },
        { key: 'readout', label: 'Show', type: 'bool', width: '34px', title: 'Show as a number in the control bar' },
      ],
      {
        onChange: () => {
          cfg.vars = varsFromRows(vrows);
          if (!Object.keys(cfg.vars).length) delete cfg.vars;
          writeConfig(ctx, cfg);
        },
      }
    )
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

  // The picture keys this state sets (what it does to memory is in the memory table).
  const srows = Object.entries(st.set || {})
    .filter(([k]) => !varNames.includes(k))
    .map(([target, v]) => ({ target, op: v?.op || '=', operand: String(v?.value ?? 0) }));
  const writeKeys = () => {
    const set = {};
    for (const [k, v] of Object.entries(st.set || {})) if (varNames.includes(k)) set[k] = v;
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
        label: 'Picture key',
        type: 'custom',
        width: '1.3fr',
        render: (r, changed) => {
          const opts = keys.map((k) => [k, keyLabel(k, quantities[k])]);
          if (r.target && !keys.includes(r.target)) opts.push([r.target, r.target]);
          const sel = el('select', {}, opts.map(([v, l]) =>
            el('option', { value: v, disabled: v !== r.target && srows.some((x) => x !== r && x.target === v) }, l)));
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
          return checkedInput(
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
        },
      },
    ],
    {
      onChange: () => {
        writeKeys();
        save();
      },
      makeRow: () => {
        const free = keys.find((t) => !srows.some((r) => r.target === t));
        if (free === undefined) {
          ctx.setStatus(keys.length ? 'This state already sets every picture key' : 'The drawing has no keys', true);
          return null;
        }
        return { target: free, op: '=', operand: '0' };
      },
    }
  );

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
      field('Caption (TeX, {memory})', caption),
      el('div', { class: 'studio-th' }, 'Sets in the picture'),
      setTable,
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
    conditionField(t, names, save),
    el('div', { class: 'studio-btn-row' }, [reverse, del])
  );
}

/** The views, by id: `render(container, ctx)`. */
export const fsmViews = { graph: graphView, machine: machineView, state: stateView, transition: transitionView, variables: variablesView };

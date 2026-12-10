// fsm editor's views (editor.js mounts them): the graph, the machine's settings, the selected
// state, the variables. Each state is: label, caption, Set rows (picture keys and variables), and
// one transitions table (button / after N s / as soon as, with an optional condition). The graph
// draws one arrow per transition. Linear `steps` configs (the old stepper) are converted
// to an equivalent graph with a `sequence`. Older configs keep working: `values` and simple
// `on_enter` effects become Set rows; anything else is kept and flagged.

import { el, field, parseConfig, writeConfig, tableEditor } from '../ui.js';
import { parseGuard, formatGuard, guardVars } from './fsm-syntax.js';
import { stateGraphSvg } from './fsm-graph.js';

const STARTER = {
  initial: 'idle',
  transition_s: 0.25,
  vars: { n: 0 },
  states: {
    idle: {
      label: 'Idle',
      caption: '{n} pulses so far',
      set: {},
      transitions: { pulse: { to: 'active' } },
    },
    active: {
      label: 'Active',
      caption: 'Pulse {n}',
      set: { n: { op: '+=', value: 1 } },
      after: [{ delay_s: 1, to: 'idle' }],
    },
  },
};

/**
 * Old linear `steps` config → the same machine as a graph: Prev/Next transitions along the list
 * (wrapping if `wrap`), and `sequence` for the step slider/readout. Mirrors the engine's own
 * conversion, so behaviour is unchanged.
 */
export function stepsToGraph(cfg) {
  const { steps, wrap, ...rest } = cfg;
  const n = steps.length;
  const states = {};
  steps.forEach((st, i) => {
    const transitions = {};
    if (i > 0 || wrap) transitions.prev_step = { to: steps[(i - 1 + n) % n].id };
    if (i + 1 < n || wrap) transitions.next_step = { to: steps[(i + 1) % n].id };
    states[st.id] = { label: st.label, caption: st.caption || '', set: Object.fromEntries(Object.entries(st.values || {}).map(([k, v]) => [k, { op: '=', value: v }])), transitions };
  });
  return { ...rest, initial: steps[0]?.id, sequence: steps.map((s) => s.id), states };
}

const LINEAR_STARTER = stepsToGraph({
  transition_s: 0.4,
  wrap: false,
  steps: [1, 2, 3].map((i) => ({ id: `s${i}`, label: `Step ${i}`, caption: '', values: {} })),
});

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

// ---------------------------------------------------------------------------
// Set rows: `set: { target: { op: "=" | "+=" | "-=" | "*=" | "/=", value: number | "variable" } }`
// ---------------------------------------------------------------------------

const SET_OPS = ['=', '+=', '-=', '*=', '/='].map((o) => [o, o]);
const NUM_RE = /^-?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i;
const NAME_RE = /^[A-Za-z_][\w.:()]*$/;

/** Number, or a declared variable name: `{ value }` or `{ error }`. */
function parseOperand(text, varNames) {
  const t = String(text ?? '').trim();
  if (NUM_RE.test(t)) return { value: Number(t) };
  if (!t) return { error: 'enter a number or a variable' };
  if (!NAME_RE.test(t)) return { error: `“${t}” is not a number or a variable name` };
  if (!varNames.includes(t)) return { error: `“${t}” is not a declared variable` };
  return { value: t };
}

/** Any stored form (number, {op, value}, older strings) as `{ op, operand }`. */
function setEntry(target, v) {
  if (typeof v === 'number') return { op: '=', operand: String(v) };
  if (v && typeof v === 'object') return { op: v.op || '=', operand: String(v.value ?? 0) };
  const t = String(v ?? '').trim();
  const pre = t.match(/^([+\-*/]?=)\s*(.*)$/);
  if (pre) return { op: pre[1], operand: pre[2] };
  const rel = t.match(/^([A-Za-z_][\w.:()]*)\s*([+-])\s*(\d+(?:\.\d+)?)$/);
  if (rel && rel[1] === target) return { op: `${rel[2]}=`, operand: rel[3] };
  return { op: '=', operand: t };
}

/** Older `on_enter` effects that are plain assignments, as Set entries (else null). */
function effectAsSet(e) {
  if (e.set !== undefined && e.from) return [e.set, { op: '=', value: e.from }];
  if (e.set !== undefined) return [e.set, { op: '=', value: e.value ?? 0 }];
  if (e.add !== undefined && e.min === undefined && e.max === undefined) {
    const v = e.value ?? 1;
    return [e.add, { op: v < 0 ? '-=' : '+=', value: Math.abs(v) }];
  }
  return null;
}

/** A state's rows: `set`, then older `values` and convertible `on_enter` effects. */
function setRows(st) {
  const rows = [];
  const seen = new Set();
  const push = (target, value) => {
    if (seen.has(target)) return;
    seen.add(target);
    rows.push({ target, ...setEntry(target, value) });
  };
  for (const [k, v] of Object.entries(st.set || {})) push(k, v);
  for (const [k, v] of Object.entries(st.values || {})) push(k, v);
  const legacy = [];
  for (const e of st.on_enter || []) {
    const kv = effectAsSet(e);
    if (kv) push(kv[0], kv[1]);
    else legacy.push(e);
  }
  return { rows, legacy };
}

function writeSet(st, rows, legacy, varNames) {
  const set = {};
  for (const r of rows) {
    const k = String(r.target || '').trim();
    if (!k) continue;
    const p = parseOperand(r.operand, varNames);
    // An operand that does not parse yet keeps its text, so nothing typed is lost.
    set[k] = { op: r.op || '=', value: p.error ? String(r.operand ?? '').trim() : p.value };
  }
  st.set = set;
  delete st.values;
  if (legacy.length) st.on_enter = legacy;
  else delete st.on_enter;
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
    return Object.keys(JSON.parse(text).keys || {}).filter((k) => !k.endsWith(':phase'));
  } catch {
    return [];
  }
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
      keyCache.set(src.url, keysOf(t));
      onLoad();
    });
  return null;
}

// ---------------------------------------------------------------------------
// Transitions: one table for buttons, timers and conditions
// ---------------------------------------------------------------------------

const AFTER = '__after';
const ALWAYS = '__always';
const NEW_EVENT = '__new';

function transitionRows(st) {
  const rows = [];
  for (const [action, spec] of Object.entries(st.transitions || {})) {
    for (const t of Array.isArray(spec) ? spec : [spec]) rows.push({ ...t, when: 'button', trigger: action });
  }
  for (const t of st.after || []) rows.push({ ...t, when: 'after', trigger: String(t.delay_s ?? 1) });
  for (const t of st.always || []) rows.push({ ...t, when: 'always', trigger: '' });
  return rows;
}

function cleanTransition(t) {
  const { when, trigger, ...c } = t;
  for (const k of ['label', 'to', 'guard']) if (c[k] === '' || c[k] === null || c[k] === undefined) delete c[k];
  if (c.effects && !c.do) c.do = c.effects;
  delete c.effects;
  if (!c.do?.length) delete c.do;
  delete c.delay_s;
  return c;
}

function writeTransitions(st, rows) {
  const buttons = {};
  const after = [];
  const always = [];
  for (const r of rows) {
    const c = cleanTransition(r);
    if (r.when === 'after') after.push({ delay_s: Math.max(0, parseFloat(r.trigger) || 0), ...c });
    else if (r.when === 'always') always.push(c);
    else {
      const id = String(r.trigger || '').trim();
      if (id) (buttons[id] = buttons[id] || []).push(c);
    }
  }
  for (const k of Object.keys(buttons)) if (buttons[k].length === 1) buttons[k] = buttons[k][0];
  st.transitions = buttons;
  if (after.length) st.after = after;
  else delete st.after;
  if (always.length) st.always = always;
  else delete st.always;
}

/** Events a transition can wait for: the gizmo's actions plus every event the config uses. */
function eventOptions(ctx, cfg) {
  const out = new Map();
  for (const a of ctx.caps?.actions || []) if (a.id !== 'reset') out.set(a.id, a.label || a.id);
  for (const st of Object.values(cfg.states)) for (const id of Object.keys(st.transitions || {})) if (!out.has(id)) out.set(id, id);
  return out;
}

/** The Event cell: event dropdown (+ seconds for “after”). */
function eventCell(row, changed, events, setStatus) {
  const opts = [...events].map(([id, label]) => el('option', { value: id }, label === id ? id : `${label} (${id})`));
  if (row.when === 'button' && row.trigger && !events.has(row.trigger)) opts.push(el('option', { value: row.trigger }, row.trigger));
  const sel = el('select', {}, [
    ...opts,
    el('option', { value: AFTER }, 'after (s)'),
    el('option', { value: ALWAYS }, 'as soon as'),
    el('option', { value: NEW_EVENT }, 'New event…'),
  ]);
  const cur = row.when === 'after' ? AFTER : row.when === 'always' ? ALWAYS : row.trigger;
  sel.value = cur;
  sel.addEventListener('change', () => {
    if (sel.value === AFTER) Object.assign(row, { when: 'after', trigger: row.when === 'after' ? row.trigger : '1' });
    else if (sel.value === ALWAYS) Object.assign(row, { when: 'always', trigger: '' });
    else if (sel.value === NEW_EVENT) {
      const id = (window.prompt('Event id (letters, digits, _)') || '').trim();
      if (!/^[A-Za-z_]\w*$/.test(id)) {
        if (id) setStatus(`“${id}” is not a valid event id`, true);
        sel.value = cur;
        return;
      }
      Object.assign(row, { when: 'button', trigger: id });
    } else Object.assign(row, { when: 'button', trigger: sel.value });
    changed();
  });
  if (row.when !== 'after') return sel;
  const secs = el('input', { type: 'number', min: '0', step: '0.1', value: row.trigger, class: 'studio-secs', title: 'Seconds' });
  secs.addEventListener('change', () => {
    row.trigger = String(Math.max(0, parseFloat(secs.value) || 0));
    changed();
  });
  return el('span', { class: 'studio-cell-pair' }, [sel, secs]);
}

function renameState(cfg, from, to) {
  if (!to || to === from || cfg.states[to]) return false;
  const states = {};
  for (const [id, st] of Object.entries(cfg.states)) states[id === from ? to : id] = st;
  cfg.states = states;
  if (cfg.initial === from) cfg.initial = to;
  if (cfg.sequence) cfg.sequence = cfg.sequence.map((x) => (x === from ? to : x));
  for (const st of Object.values(cfg.states)) {
    const all = [
      ...Object.values(st.transitions || {}).flatMap((s) => (Array.isArray(s) ? s : [s])),
      ...(st.after || []),
      ...(st.always || []),
    ];
    for (const t of all) if (t.to === from) t.to = to;
  }
  return true;
}

// The views draw from `ctx`: `inst.configText` (the block's JSON), `inst.views` (keyframes, for
// picture keys), `caps` (the instance's actions), `selected` / `select(id)`, `setStatus`, `render()`.

/** The machine, or null after drawing what to do instead (no states yet, an old step list). */
function machineOf(container, ctx) {
  const cfg = parseConfig(ctx);
  if (!cfg) return null;
  if (Array.isArray(cfg.steps)) {
    ctx.setStatus('Converted the linear step list to a state graph (same behaviour)');
    writeConfig(ctx, stepsToGraph(cfg));
    return null;
  }
  if (cfg.states && typeof cfg.states === 'object') return cfg;
  return null;
}

function startButtons(ctx) {
  const graph = el('button', { type: 'button' }, 'Start a state graph');
  graph.addEventListener('click', () => writeConfig(ctx, structuredClone(STARTER)));
  const steps = el('button', { type: 'button' }, 'Start a linear walkthrough');
  steps.addEventListener('click', () => writeConfig(ctx, structuredClone(LINEAR_STARTER)));
  return el('div', { class: 'studio-btn-row' }, [graph, steps]);
}

/** Main view: the graph; clicking a state selects it. */
function graphView(container, ctx) {
  const cfg = machineOf(container, ctx);
  if (!cfg) return container.append(startButtons(ctx));
  const stateIds = Object.keys(cfg.states);
  const graph = stateGraphSvg(cfg, { onPick: (id) => ctx.select(id) });
  if (ctx.selected) graph.setLive(ctx.selected);
  const add = el('button', { type: 'button' }, '+ State');
  add.addEventListener('click', () => {
    let n = stateIds.length + 1;
    while (cfg.states[`s${n}`]) n++;
    cfg.states[`s${n}`] = { label: `State ${n}`, caption: '', set: {}, transitions: {} };
    ctx.select(`s${n}`, false);
    writeConfig(ctx, cfg);
  });
  container.append(
    el('div', { class: 'studio-fsm-graph' }, [graph.svg]),
    el('div', { class: 'studio-btn-row' }, [add, el('span', { class: 'studio-hint' }, 'Click a state to edit it.')])
  );
}

/** Sidebar: the machine's settings. */
function machineView(container, ctx) {
  const cfg = machineOf(container, ctx);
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

/** Sidebar: the variables. */
function variablesView(container, ctx) {
  const cfg = machineOf(container, ctx);
  if (!cfg) return;
  const vrows = varRows(cfg.vars);
  container.append(
    tableEditor(
      vrows,
      [
        { key: 'name', label: 'Name', width: '1fr' },
        { key: 'value', label: 'Start', type: 'num', width: '0.7fr' },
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
        makeRow: () => ({ name: `v${vrows.length + 1}`, value: 0, label: '', unit: '', readout: true }),
      }
    )
  );
}

/** Sidebar: the selected state. */
function stateView(container, ctx) {
  const cfg = machineOf(container, ctx);
  const id = ctx.selected;
  const st = cfg?.states[id];
  if (!st) return;
  const save = () => writeConfig(ctx, cfg);
  const varNames = Object.keys(cfg.vars || {});
  const stateIds = Object.keys(cfg.states);
  const keys = pictureKeys(ctx.inst, () => ctx.render()) || [];
  const toOpts = [['', '(stay)'], ...stateIds.map((s) => [s, cfg.states[s].label || s])];
  const events = eventOptions(ctx, cfg);
  const targetOpts = (extra) => {
    const names = [...varNames.map((n) => [n, `${n} (variable)`]), ...keys.map((k) => [k, k])];
    for (const t of extra) if (t && !names.some(([n]) => n === t)) names.push([t, t]);
    return names;
  };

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

  const { rows: srows, legacy } = setRows(st);
  const setTable = tableEditor(
    srows,
    [
      {
        // One row per key: `set` maps a key to its value, so a key another row sets is not offered.
        key: 'target',
        label: 'Key or variable',
        type: 'custom',
        width: '1.3fr',
        render: (r, changed) => {
          const sel = el('select', {}, targetOpts(srows.map((x) => x.target)).map(([v, l]) =>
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
        render: (r, changed) =>
          checkedInput(
            r.operand,
            (v) => parseOperand(v, varNames).error,
            (v) => {
              r.operand = v.trim();
              changed();
            },
            { list: 'fsmVarNames', title: 'A number or a variable' }
          ),
      },
    ],
    {
      onChange: () => {
        writeSet(st, srows, legacy, varNames);
        save();
      },
      makeRow: () => {
        const free = [...keys, ...varNames].find((t) => !srows.some((r) => r.target === t));
        if (free === undefined) {
          ctx.setStatus('This state already sets every key and variable', true);
          return null;
        }
        return { target: free, op: '=', operand: '0' };
      },
    }
  );

  const trows = transitionRows(st);
  const hasEffects = trows.some((t) => (t.do || t.effects)?.length);
  const guardError = (v) => {
    try {
      const bad = guardVars(parseGuard(v)).find((n) => !varNames.includes(n));
      return bad ? `“${bad}” is not a declared variable` : null;
    } catch (err) {
      return err.message;
    }
  };
  const transitions = tableEditor(
    trows,
    [
      { key: 'trigger', label: 'Event', type: 'custom', width: '1.3fr', render: (t, changed) => eventCell(t, changed, events, ctx.setStatus) },
      {
        key: 'guard',
        label: 'If',
        type: 'custom',
        width: '1.2fr',
        render: (t, changed) =>
          checkedInput(
            formatGuard(t.guard),
            guardError,
            (v) => {
              t.guard = parseGuard(v);
              changed();
            },
            { placeholder: 'always', title: 'Optional condition, e.g. n >= 3 && armed' }
          ),
      },
      { key: 'to', label: 'Go to', type: 'select', options: toOpts, width: '1fr', get: (t) => t.to || '' },
    ],
    {
      onChange: () => {
        writeTransitions(st, trows);
        save();
      },
      makeRow: () => ({ when: 'button', trigger: [...events.keys()][0] || 'next', to: id }),
    }
  );

  const del = el('button', { type: 'button', disabled: stateIds.length <= 1 || id === cfg.initial }, 'Delete state');
  del.addEventListener('click', () => {
    delete cfg.states[id];
    ctx.select(null, false);
    save();
  });
  const close = el('button', { type: 'button', class: 'studio-close', title: 'Done with this state' }, '×');
  close.addEventListener('click', () => ctx.select(null));

  // `append` would print null children as text: leave them out.
  container.append(
    ...[
      el('datalist', { id: 'fsmVarNames' }, varNames.map((n) => el('option', { value: n }))),
      el('div', { class: 'studio-state-head' }, [
        el('strong', {}, st.label || id),
        el('code', {}, ` ${id}`),
        id === cfg.initial ? el('span', { class: 'studio-badge' }, 'initial') : null,
        close,
      ]),
      el('div', { class: 'studio-row2' }, [field('Id', idInp), field('Label', label)]),
      field('Caption (TeX, {variable})', caption),
      el('div', { class: 'studio-th' }, 'Set'),
      setTable,
      legacy.length ? el('div', { class: 'studio-hint' }, `${legacy.length} older on-enter effect(s) kept as is.`) : null,
      st.on_exit?.length ? el('div', { class: 'studio-hint' }, 'Older on-exit effects kept as is.') : null,
      el('div', { class: 'studio-th' }, 'Transitions'),
      transitions,
      hasEffects ? el('div', { class: 'studio-hint' }, 'Some transitions carry older effects; they are kept.') : null,
      el('div', { class: 'studio-btn-row' }, [del]),
    ].filter(Boolean)
  );
}

/** The views, by id: `render(container, ctx)`. */
export const fsmViews = { graph: graphView, machine: machineView, state: stateView, variables: variablesView };

// Studio's state-machine editor for `player/fsm@1` blocks, as an in-page editor (docs/packages.md,
// "In-page editors"): a session per block whose views Studio mounts as panels.
//   graph       the machine as a graph with its memory table (main pane); select a state or a
//               transition by clicking it
//   machine     initial state, slide time, step order
//   state       the selected state: shown only while one is selected
//   transition  the selected transition: shown only while one is selected
//   variables   how the memories show (label, unit, readout)

import { fsmViews } from './fsm.js';

export const types = ['player/fsm@1'];

export const views = [
  { id: 'graph', label: 'State machine', place: 'main' },
  { id: 'machine', label: 'Machine', place: 'sidebar' },
  { id: 'state', label: 'State', place: 'sidebar' },
  { id: 'transition', label: 'Transition', place: 'sidebar' },
  { id: 'variables', label: 'Memory', place: 'sidebar' },
];

let styled = false;
function style() {
  if (styled) return;
  styled = true;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: new URL('./fsm.css', import.meta.url).href }));
}

// The drawing's keyframes (for picture keys), from what Studio generated: `views/<slot>/keyframes.json`.
function keyframeViews(generated) {
  const out = [];
  for (const [path, bytes] of generated || []) {
    if (/^views\/[^/]+\/keyframes\.json$/.test(path)) out.push({ kind: 'svg', assets: { keyframes: new TextDecoder().decode(bytes) } });
  }
  return out;
}

/**
 * `value` is the block, `onChange(value)` gets every edit, `context()` returns `{ interface,
 * generated }` (the instance's actions; its generated files), `draw(name, value)` the package's
 * drawing (SVG; the graph), `show(view, visible)` hides or shows a view's panel.
 */
export async function open({ value, onChange, context, draw: packageDraw, show = () => {} }) {
  style();
  const mounted = new Map(); // view id → element
  const inst = { configText: JSON.stringify(value ?? {}, null, 2), views: [] };
  let last = JSON.stringify(value ?? {});
  let caps = null;
  let seen = '';
  let selected = null; // a state id
  let selectedTransition = null; // an index into `transitions`
  let message = { text: '', error: false };

  const refreshContext = () => {
    const c = context?.() || {};
    caps = c.interface || null;
    inst.views = keyframeViews(c.generated);
    const now = JSON.stringify([caps?.actions || [], inst.views]);
    const changed = now !== seen;
    seen = now;
    return changed;
  };

  const draw = (id, host) => {
    const box = document.createElement('div');
    box.className = `studio-fsm-view studio-fsm-view-${id}`;
    fsmViews[id](box, ctx);
    if (id === 'graph') box.append(Object.assign(document.createElement('div'), { className: `studio-status${message.error ? ' err' : ''}`, textContent: message.text }));
    host.replaceChildren(box);
  };
  const showPanels = () => {
    show('state', !!selected);
    show('transition', selectedTransition !== null);
  };
  const render = () => {
    showPanels();
    for (const [id, host] of mounted) draw(id, host);
  };

  const ctx = {
    inst,
    draw: packageDraw,
    get caps() {
      return caps;
    },
    get selected() {
      return selected;
    },
    get selectedTransition() {
      return selectedTransition;
    },
    /** Select state `id` (null: nothing); `redraw` false when an edit follows anyway. */
    select(id, redraw = true) {
      selected = id;
      selectedTransition = null;
      if (redraw) render();
    },
    /** Select transition `i`. */
    selectTransition(i, redraw = true) {
      selectedTransition = i;
      selected = null;
      if (redraw) render();
    },
    setStatus(text, error = false) {
      message = { text: text || '', error };
      const el = mounted.get('graph')?.querySelector('.studio-status');
      if (el) {
        el.textContent = message.text;
        el.classList.toggle('err', error);
      }
    },
    commit() {
      try {
        const v = JSON.parse(inst.configText);
        last = JSON.stringify(v);
        onChange(v);
        message = { text: '', error: false };
      } catch (err) {
        message = { text: `Config JSON error: ${err.message}`, error: true };
      }
      render();
    },
    render,
  };

  refreshContext();
  try {
    selected = JSON.parse(inst.configText).initial || null;
  } catch {
    selected = null;
  }

  return {
    mount(id, host) {
      if (!fsmViews[id]) throw new Error(`the fsm editor has no view \`${id}\``);
      mounted.set(id, host);
      draw(id, host);
      showPanels();
      return () => {
        mounted.delete(id);
        host.replaceChildren();
      };
    },
    update(next) {
      const contextChanged = refreshContext();
      const text = JSON.stringify(next ?? {});
      if (text !== last) {
        last = text;
        inst.configText = JSON.stringify(next ?? {}, null, 2);
        if (selected && !(next?.states && selected in next.states)) selected = null;
        if (selectedTransition !== null && !next?.transitions?.[selectedTransition]) selectedTransition = null;
      } else if (!contextChanged) return;
      render();
    },
    close() {
      mounted.clear();
    },
  };
}

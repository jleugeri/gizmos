// Studio's svg keyframe editor for `gizmo/keyed-svg@1` blocks (`{ svg, keyframes }`), as an
// in-page editor (docs/packages.md, "In-page editors"):
//   drawing   the drawing (main): load an SVG or keyframes; click an element to select it
//   keys      the keys, each with a slider over its stops; 👁 shows a key on the drawing
//   element   the selected element: the keys that drive it, and a key for it (only while selected)
//   advanced  base values and all keyframes as JSON

export const types = ['gizmo/keyed-svg@1'];

export const views = [
  { id: 'drawing', label: 'Drawing', place: 'main' },
  { id: 'element', label: 'Element', place: 'sidebar' },
  { id: 'keys', label: 'Keys', place: 'sidebar' },
  { id: 'advanced', label: 'Keyframes JSON', place: 'sidebar' },
];

let styled = false;
function style() {
  if (styled) return;
  styled = true;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: new URL('./keyed-svg.css', import.meta.url).href }));
}

const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else if (k === 'value') e.value = v;
    else if (v != null && v !== false) e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...kids.flat(Infinity).filter((k) => k != null && k !== false));
  return e;
};

function normalize(v) {
  const out = v && typeof v === 'object' ? structuredClone(v) : {};
  if (out.svg == null) out.svg = '';
  if (!out.keyframes || typeof out.keyframes !== 'object') out.keyframes = {};
  out.keyframes.base ??= {};
  out.keyframes.keys ??= {};
  return out;
}

const rgba = (c) => `rgba(${Math.round(c[0] * 255)},${Math.round(c[1] * 255)},${Math.round(c[2] * 255)},${c[3] ?? 1})`;
function attrValue(v) {
  if (Array.isArray(v) && (v.length === 3 || v.length === 4) && v.every((x) => typeof x === 'number' && x <= 1)) return rgba(v);
  if (v && typeof v === 'object' && ('tx' in v || 'rot' in v || 'sx' in v)) {
    const { tx = 0, ty = 0, rot = 0, sx = 1, sy = 1, px = 0, py = 0 } = v;
    return `translate(${tx} ${ty}) rotate(${rot} ${px} ${py}) scale(${sx} ${sy})`;
  }
  return Array.isArray(v) ? v.join(' ') : String(v);
}
/** A key's values at `coord`, as the engine computes them (gizmo-keyframes `Key::eval`): between
 * the two stops around it, numbers (and lists and transforms of numbers) mixed, others taken from
 * the lower stop. */
function keyAt(stops, coord) {
  const list = (Array.isArray(stops) ? stops : []).slice().sort((a, b) => (a.coord ?? 0) - (b.coord ?? 0));
  if (!list.length) return {};
  let [a, b, t] = [list[0], list[0], 0];
  if (list.length > 1 && coord > (list[0].coord ?? 0)) {
    const last = list[list.length - 1];
    if (coord >= (last.coord ?? 0)) [a, b] = [last, last];
    else {
      const i = list.findLastIndex((s) => (s.coord ?? 0) <= coord);
      [a, b] = [list[i], list[i + 1]];
      t = (coord - (a.coord ?? 0)) / Math.max(1e-6, (b.coord ?? 0) - (a.coord ?? 0));
    }
  }
  const mix = (x, y) => {
    if (typeof x === 'number' && typeof y === 'number') return x + (y - x) * t;
    if (Array.isArray(x) && Array.isArray(y) && x.length === y.length) return x.map((u, k) => mix(u, y[k]));
    if (x && y && typeof x === 'object' && typeof y === 'object' && !Array.isArray(x)) {
      return Object.fromEntries(Object.keys(x).map((k) => [k, k in y ? mix(x[k], y[k]) : x[k]]));
    }
    return x;
  };
  const out = {};
  for (const [k, v] of Object.entries(a.values || {})) out[k] = k in (b.values || {}) ? mix(v, b.values[k]) : v;
  return out;
}

/** A value as typed: JSON where it parses (numbers, lists, objects), text otherwise. */
function parseValue(text) {
  const t = text.trim();
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}
const showValue = (v) => (typeof v === 'string' ? v : JSON.stringify(v));

function apply(root, values) {
  for (const [param, v] of Object.entries(values || {})) {
    const dot = param.lastIndexOf('.');
    if (dot < 0 || param.startsWith('@ann:')) continue;
    const el = root.querySelector(`[id="${CSS.escape(param.slice(0, dot))}"]`);
    const attr = param.slice(dot + 1);
    if (!el) continue;
    if (attr === 'text') el.textContent = String(v);
    else el.setAttribute(attr, attrValue(v));
  }
}

/** `value` is the block; `onChange(value)` gets every edit; `show(view, on)` hides or shows a panel. */
export function open({ value: initial, onChange, show = () => {} }) {
  style();
  let value = normalize(initial);
  let last = JSON.stringify(initial ?? null);
  let issues = [];
  const looks = new Map(); // key → where its slider is, for keys shown on the drawing (their 👁)
  let selected = null; // element id
  const mounted = new Map(); // view → element

  const svgIds = () => (typeof value.svg === 'string' ? [...value.svg.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]) : []);
  const redraw = (...ids) => {
    show('element', !!selected);
    for (const id of ids.length ? ids : mounted.keys()) if (mounted.has(id)) VIEWS[id](mounted.get(id));
    markIssues();
  };
  const changed = (...ids) => {
    last = JSON.stringify(value);
    onChange(structuredClone(value));
    redraw(...ids);
  };
  const select = (id) => {
    selected = id;
    redraw('drawing', 'element');
  };

  // --- drawing ---------------------------------------------------------------------------------

  /** Ask for a file and hand it to `read`. */
  function pickFile(accept, read) {
    const input = h('input', { type: 'file', accept });
    input.addEventListener('change', () => {
      const f = input.files[0];
      if (f) read(f);
    });
    input.click();
  }

  // Ways to fill the block, for Studio's block menu (`sources('drawing')`).
  const sources = () => [
    { label: 'Load SVG…', title: 'Replace the drawing with an SVG file; the keys stay', run: () => pickFile('.svg', async (f) => {
      value.svg = await f.text();
      selected = null;
      changed();
    }) },
    { label: 'Load keyframes…', title: 'Replace the keys with a keyframes JSON file', run: () => pickFile('.json', async (f) => {
      try {
        value.keyframes = normalize({ keyframes: JSON.parse(await f.text()) }).keyframes;
        looks.clear();
        changed();
      } catch (err) {
        alert(`${f.name}: ${err.message}`);
      }
    }) },
  ];

  // The drawing's line in the tab's header (`tools('drawing')`): its size, the keys shown, the
  // element under the mouse.
  const info = h('span', { class: 'ks-dim' });
  const hover = h('span', { class: 'ks-dim ks-mono' });
  const tools = () => [info, hover];

  function drawingView(el) {
    const box = h('div', { class: 'ks-svg' });
    info.textContent = '';
    hover.textContent = '';
    el.replaceChildren(h('div', { class: 'ks-ed ks-drawing-view' }, h('div', { class: 'ks-drawing' }, box)));
    if (typeof value.svg !== 'string') {
      box.append(h('div', { class: 'ks-note' }, `The drawing is a file of the instance (${value.svg?.asset ?? '?'}). Pick “Load SVG…” in the menu above to hold one here instead.`));
      return;
    }
    if (!value.svg.trim()) return box.append(h('div', { class: 'ks-note' }, 'No drawing yet: pick “Load SVG…” in the menu above.'));
    const doc = new DOMParser().parseFromString(value.svg, 'image/svg+xml');
    const svg = doc.documentElement;
    if (svg.nodeName !== 'svg' || doc.querySelector('parsererror')) return box.append(h('div', { class: 'ks-note' }, 'The SVG does not parse.'));
    for (const s of svg.querySelectorAll('script, foreignObject')) s.remove();
    // Scaled to the view: needs a viewBox (from its own size if it has none).
    const [w, ht] = [parseFloat(svg.getAttribute('width')), parseFloat(svg.getAttribute('height'))];
    if (!svg.hasAttribute('viewBox') && w > 0 && ht > 0) svg.setAttribute('viewBox', `0 0 ${w} ${ht}`);
    apply(svg, value.keyframes.base);
    for (const [k, c] of looks) apply(svg, keyAt(value.keyframes.keys[k], c));
    const node = document.importNode(svg, true);
    if (selected) node.querySelector(`[id="${CSS.escape(selected)}"]`)?.classList.add('ks-selected');
    box.append(node);
    info.textContent = `${(value.svg.length / 1024).toFixed(1)} kB, ${svgIds().length} element ids${looks.size ? ` · showing ${[...looks].map(([k, c]) => `${k} at ${+c.toFixed(2)}`).join(', ')}` : ''}`;
    box.addEventListener('mouseover', (e) => {
      const t = e.target.closest('[id]');
      hover.textContent = t && box.contains(t) && t !== node ? `#${t.id}` : '';
    });
    box.addEventListener('click', (e) => {
      const t = e.target.closest('[id]');
      select(t && t !== node && box.contains(t) ? t.id : null);
    });
  }

  // --- keys ------------------------------------------------------------------------------------

  function addKey(id) {
    let n = id ? `${id}` : 'key';
    for (let i = 2; n in value.keyframes.keys; i++) n = `${id || 'key'}${i}`;
    const target = id || svgIds()[0] || 'element';
    value.keyframes.keys[n] = [
      { name: 'off', coord: 0, values: { [`${target}.opacity`]: 0 } },
      { name: 'on', coord: 1, values: { [`${target}.opacity`]: 1 } },
    ];
    changed();
  }

  /** Where a key's stops run, for its slider. */
  const rangeOf = (stops) => {
    const cs = (Array.isArray(stops) ? stops : []).map((x) => x.coord ?? 0);
    return cs.length ? [Math.min(...cs), Math.max(...cs)] : [0, 1];
  };

  /** Show key `name` at `coord` on the drawing, and move its slider there. */
  function look(name, coord) {
    looks.set(name, coord);
    redraw('drawing');
    const box = mounted.get('keys')?.querySelector(`[data-key="${CSS.escape(name)}"]`);
    if (!box) return;
    box.querySelector('.ks-eye')?.classList.add('ks-on');
    const slider = box.querySelector('.ks-slider input');
    if (slider && +slider.value !== coord) slider.value = coord;
    const out = box.querySelector('.ks-slider output');
    if (out) out.textContent = +coord.toFixed(2);
    for (const r of box.querySelectorAll('.ks-stop')) r.classList.toggle('ks-on', +r.dataset.coord === coord);
  }

  /** A stop's values, one row each: element, attribute, value. */
  function valuesTable(stop) {
    const ids = svgIds();
    const table = h('div', { class: 'ks-vals' });
    const entries = Object.entries(stop.values || {});
    const write = () => {
      stop.values = Object.fromEntries(entries.filter(([k]) => k));
      changed('drawing');
    };
    entries.forEach((entry, k) => {
      const dot = entry[0].lastIndexOf('.');
      const [id, attr] = dot < 0 ? [entry[0], ''] : [entry[0].slice(0, dot), entry[0].slice(dot + 1)];
      const elSel = h('select', { title: 'Element' }, (ids.includes(id) ? ids : [id, ...ids]).map((x) => h('option', { value: x }, `#${x}`)));
      elSel.value = id;
      const attrIn = h('input', { value: attr, placeholder: 'attribute', title: 'Attribute (opacity, fill, transform, text, …)' });
      const valIn = h('input', { value: showValue(entry[1]), title: 'Value: a number, a list like [1, 0, 0, 1] for a colour, or text' });
      const rename = () => {
        entry[0] = `${elSel.value}.${attrIn.value.trim()}`;
        write();
      };
      elSel.addEventListener('change', rename);
      attrIn.addEventListener('change', rename);
      valIn.addEventListener('change', () => {
        entry[1] = parseValue(valIn.value);
        write();
      });
      const del = h('button', { type: 'button', title: 'Remove this value' }, '×');
      del.addEventListener('click', () => {
        entries.splice(k, 1);
        write();
        redraw('keys');
      });
      table.append(elSel, attrIn, valIn, del);
    });
    const add = h('button', { type: 'button', class: 'ks-add-val', title: 'Set another attribute at this stop' }, '+ value');
    add.addEventListener('click', () => {
      const id = selected || ids[0] || 'element';
      let key = `${id}.opacity`;
      for (let n = 2; entries.some(([k]) => k === key); n++) key = `${id}.attr${n}`;
      entries.push([key, 1]);
      write();
      redraw('keys');
    });
    return [table, add];
  }

  function stopRow(name, stop, i) {
    const on = looks.has(name) && looks.get(name) === (stop.coord ?? 0);
    const row = h('div', { class: `ks-stop${on ? ' ks-on' : ''}`, 'data-stop': `${name}/${i}`, 'data-coord': stop.coord ?? 0 });
    const n = h('input', { value: stop.name ?? '', placeholder: 'stop name', title: 'Stop name' });
    n.addEventListener('change', () => {
      stop.name = n.value;
      changed('advanced');
    });
    const c = h('input', { type: 'number', step: 'any', value: stop.coord ?? 0, title: 'Where on the key this stop sits' });
    c.addEventListener('change', () => {
      stop.coord = parseFloat(c.value) || 0;
      changed('advanced', 'keys');
    });
    const del = h('button', { type: 'button', title: 'Remove this stop' }, '×');
    del.addEventListener('click', () => {
      value.keyframes.keys[name].splice(i, 1);
      changed();
    });
    // Working on a stop shows it.
    row.addEventListener('focusin', () => look(name, stop.coord ?? 0));
    row.append(n, c, del, ...valuesTable(stop));
    return row;
  }

  function keyBox(name, stops) {
    const key = h('div', { class: 'ks-key', 'data-key': name });
    const nameIn = h('input', { value: name, title: 'Key name (the signal that drives it)' });
    nameIn.addEventListener('change', () => {
      const n = nameIn.value.trim();
      if (!n || n === name || n in value.keyframes.keys) return (nameIn.value = name);
      value.keyframes.keys = Object.fromEntries(Object.entries(value.keyframes.keys).map(([k, v]) => [k === name ? n : k, v]));
      if (looks.has(name)) {
        looks.set(n, looks.get(name));
        looks.delete(name);
      }
      changed();
    });
    const eye = h('button', { type: 'button', class: `ks-eye${looks.has(name) ? ' ks-on' : ''}`, title: 'Show this key on the drawing, where its slider is' }, '👁');
    eye.addEventListener('click', () => {
      if (looks.has(name)) looks.delete(name);
      else looks.set(name, +slider.value);
      redraw('drawing', 'keys');
    });
    const del = h('button', { type: 'button', title: 'Remove this key', onclick: () => {
      delete value.keyframes.keys[name];
      looks.delete(name);
      changed();
    } }, '×');
    const stopsOf = Array.isArray(stops) ? stops : [];
    const [lo, hi] = rangeOf(stopsOf);
    const at = looks.get(name) ?? lo;
    const slider = h('input', { type: 'range', min: lo, max: hi, step: (hi - lo) / 200 || 'any', value: at, title: 'Move along the key (shows it on the drawing)' });
    const out = h('output', {}, String(+at.toFixed(2)));
    slider.addEventListener('input', () => look(name, +slider.value));
    // Stops as ticks under the slider: click one to go there.
    const ticks = h('div', { class: 'ks-ticks' }, stopsOf.map((st) => h('button', {
      type: 'button',
      class: 'ks-tick',
      style: `left: ${hi > lo ? (((st.coord ?? 0) - lo) / (hi - lo)) * 100 : 0}%`,
      title: `${st.name || 'stop'} (${st.coord ?? 0})`,
      onclick: () => look(name, st.coord ?? 0),
    }, st.name || '·')));
    const add = h('button', { type: 'button', onclick: () => {
      const lastStop = stopsOf[stopsOf.length - 1];
      stopsOf.push({ name: `stop${stopsOf.length + 1}`, coord: lastStop ? (lastStop.coord ?? 0) + 1 : 0, values: lastStop ? structuredClone(lastStop.values || {}) : {} });
      value.keyframes.keys[name] = stopsOf;
      changed();
    } }, '+ stop');
    key.append(
      h('div', { class: 'ks-key-head' }, nameIn, eye, del),
      stopsOf.length > 1 ? h('div', { class: 'ks-slider' }, h('div', { class: 'ks-track' }, slider, ticks), out) : null,
      ...stopsOf.map((s, i) => stopRow(name, s, i)),
      add);
    return key;
  }

  function keysView(el) {
    const keys = Object.entries(value.keyframes.keys);
    el.replaceChildren(h('div', { class: 'ks-ed ks-side' },
      h('div', { class: 'ks-head' }, h('strong', {}, `Keys (${keys.length})`), h('button', { type: 'button', onclick: () => addKey(null) }, '+ key')),
      keys.length ? keys.map(([n, s]) => keyBox(n, s)) : h('div', { class: 'ks-dim' }, 'No keys yet. Click an element of the drawing to add a key for it.')));
  }

  // --- the selected element -------------------------------------------------------------------

  function elementView(el) {
    if (!selected) return el.replaceChildren();
    const prefix = `${selected}.`;
    const touches = (vals) => Object.keys(vals || {}).filter((p) => p.startsWith(prefix));
    const driving = Object.entries(value.keyframes.keys).filter(([, stops]) => (Array.isArray(stops) ? stops : []).some((s) => touches(s.values).length));
    const base = touches(value.keyframes.base);
    const close = h('button', { type: 'button', class: 'ks-close', title: 'Deselect', onclick: () => select(null) }, '×');
    el.replaceChildren(h('div', { class: 'ks-ed ks-side' },
      h('div', { class: 'ks-head' }, h('strong', {}, `#${selected}`), close),
      driving.length
        ? h('div', {}, 'Driven by ', driving.map(([n], k) => [k ? ', ' : '', h('code', {}, n)]), '.')
        : h('div', { class: 'ks-dim' }, 'No key drives it.'),
      base.length ? h('div', { class: 'ks-dim' }, `Base values: ${base.map((p) => p.slice(prefix.length)).join(', ')}`) : null,
      h('div', { class: 'ks-row' }, h('button', { type: 'button', onclick: () => addKey(selected) }, `+ key for #${selected}`))));
  }

  // --- advanced --------------------------------------------------------------------------------

  function advancedView(el) {
    const base = h('textarea', { spellcheck: 'false', rows: 5 });
    base.value = JSON.stringify(value.keyframes.base, null, 2);
    base.addEventListener('change', () => {
      try {
        value.keyframes.base = JSON.parse(base.value);
        changed('drawing', 'element');
      } catch {
        base.classList.add('ks-err');
      }
    });
    const all = h('textarea', { spellcheck: 'false', rows: 12 });
    all.value = JSON.stringify(value.keyframes, null, 2);
    all.addEventListener('change', () => {
      try {
        value.keyframes = normalize({ keyframes: JSON.parse(all.value) }).keyframes;
        looks.clear();
        changed();
      } catch {
        all.classList.add('ks-err');
      }
    });
    el.replaceChildren(h('div', { class: 'ks-ed ks-side' },
      h('details', { class: 'ks-adv' }, h('summary', {}, 'Base values'), base),
      h('details', { class: 'ks-adv' }, h('summary', {}, 'All keyframes'), all)));
  }

  const VIEWS = { drawing: drawingView, keys: keysView, element: elementView, advanced: advancedView };

  // --- issues: marked on their key or stop ------------------------------------------------------

  function markIssues() {
    for (const root of mounted.values()) {
      for (const e of root.querySelectorAll('.ks-bad')) e.classList.remove('ks-bad');
      for (const i of issues) {
        const m = /^\/keyframes\/keys\/([^/]+)(?:\/(\d+))?/.exec(i.at || '');
        if (!m) continue;
        const name = m[1].replace(/~1/g, '/').replace(/~0/g, '~');
        const sel = m[2] != null ? `[data-stop="${CSS.escape(`${name}/${m[2]}`)}"]` : `[data-key="${CSS.escape(name)}"]`;
        root.querySelector(sel)?.classList.add('ks-bad');
      }
    }
  }

  return {
    mount(id, el) {
      if (!VIEWS[id]) throw new Error(`the svg keyframe editor has no view \`${id}\``);
      mounted.set(id, el);
      VIEWS[id](el);
      show('element', !!selected);
      markIssues();
      return () => {
        mounted.delete(id);
        el.replaceChildren();
      };
    },
    update(next) {
      const text = JSON.stringify(next ?? null);
      if (text === last) return;
      last = text;
      value = normalize(next);
      for (const k of looks.keys()) if (!(k in value.keyframes.keys)) looks.delete(k);
      redraw();
    },
    /** Controls for the header of view `id`'s tab. */
    tools(id) {
      return id === 'drawing' ? tools() : [];
    },
    /** Ways to fill the block, for Studio's block menu. */
    sources(id) {
      return id === 'drawing' ? sources() : [];
    },
    issues(list) {
      issues = list || [];
      markIssues();
    },
    close() {
      mounted.clear();
    },
  };
}

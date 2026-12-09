// The svg keyframe editor: Studio's preinstalled editor for `gizmo/keyed-svg@1` blocks
// (`{ svg, keyframes }`), over editor protocol v1. Shows the drawing, edits keys and their stops,
// and previews a stop on the drawing.

import { connect } from './protocol.js';

const $ = (id) => document.getElementById(id);
let value = { svg: '', keyframes: { base: {}, keys: {} } };
let issues = [];
let shown = null; // [key, stop index] previewed on the drawing

const studio = connect({
  types: ['gizmo/keyed-svg@1'],
  load(m) {
    value = normalize(m.value);
    issues = m.issues || [];
    render();
  },
  issues(list) {
    issues = list;
    renderIssues();
    markIssues();
  },
});

function normalize(v) {
  const out = v && typeof v === 'object' ? structuredClone(v) : {};
  if (out.svg == null) out.svg = '';
  if (!out.keyframes || typeof out.keyframes !== 'object') out.keyframes = {};
  out.keyframes.base ??= {};
  out.keyframes.keys ??= {};
  return out;
}

function changed({ redraw = false, rekeys = false } = {}) {
  studio.change(structuredClone(value));
  if (redraw) renderDrawing();
  if (rekeys) renderKeys();
  $('allKf').value = JSON.stringify(value.keyframes, null, 2);
  $('base').value = JSON.stringify(value.keyframes.base, null, 2);
}

// --- drawing ---------------------------------------------------------------------------------

const rgba = (c) => `rgba(${Math.round(c[0] * 255)},${Math.round(c[1] * 255)},${Math.round(c[2] * 255)},${c[3] ?? 1})`;
function attrValue(v) {
  if (Array.isArray(v) && (v.length === 3 || v.length === 4) && v.every((x) => typeof x === 'number' && x <= 1)) return rgba(v);
  if (v && typeof v === 'object' && ('tx' in v || 'rot' in v || 'sx' in v)) {
    const { tx = 0, ty = 0, rot = 0, sx = 1, sy = 1, px = 0, py = 0 } = v;
    return `translate(${tx} ${ty}) rotate(${rot} ${px} ${py}) scale(${sx} ${sy})`;
  }
  return Array.isArray(v) ? v.join(' ') : String(v);
}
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

function svgIds() {
  const t = typeof value.svg === 'string' ? value.svg : '';
  return [...t.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]);
}

function renderDrawing() {
  const box = $('drawing');
  if (typeof value.svg !== 'string') {
    box.innerHTML = `<div class="ks-note">The drawing is a file of the instance (${value.svg?.asset ?? '?'}). Load an SVG to hold it here instead.</div>`;
    $('svgInfo').textContent = '';
    return;
  }
  if (!value.svg.trim()) {
    box.innerHTML = '<div class="ks-note">No drawing yet: load an SVG.</div>';
    $('svgInfo').textContent = '';
    return;
  }
  const doc = new DOMParser().parseFromString(value.svg, 'image/svg+xml');
  const svg = doc.documentElement;
  if (svg.nodeName !== 'svg' || doc.querySelector('parsererror')) {
    box.innerHTML = '<div class="ks-note">The SVG does not parse.</div>';
    return;
  }
  for (const s of svg.querySelectorAll('script, foreignObject')) s.remove();
  apply(svg, value.keyframes.base);
  if (shown) apply(svg, value.keyframes.keys[shown[0]]?.[shown[1]]?.values);
  box.replaceChildren(document.importNode(svg, true));
  $('svgInfo').textContent = `${(value.svg.length / 1024).toFixed(1)} kB, ${svgIds().length} element ids`;
}

$('drawing').addEventListener('mouseover', (e) => {
  const el = e.target.closest('[id]');
  $('hover').textContent = el && el.id ? `#${el.id}` : '';
});

// --- keys ------------------------------------------------------------------------------------

const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else if (v != null && v !== false) e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...kids.filter((k) => k != null));
  return e;
};

function renderKeys() {
  const box = $('keys');
  box.replaceChildren();
  for (const [name, stops] of Object.entries(value.keyframes.keys)) {
    const key = h('div', { class: 'ks-key', 'data-key': name });
    const nameIn = h('input', { value: name, title: 'Key name (the signal that drives it)' });
    nameIn.addEventListener('change', () => {
      const n = nameIn.value.trim();
      if (!n || n === name || n in value.keyframes.keys) return (nameIn.value = name);
      value.keyframes.keys = Object.fromEntries(Object.entries(value.keyframes.keys).map(([k, v]) => [k === name ? n : k, v]));
      changed({ rekeys: true });
    });
    const del = h('button', { type: 'button', title: 'Remove this key', onclick: () => { delete value.keyframes.keys[name]; changed({ rekeys: true, redraw: true }); } }, '×');
    key.append(h('div', { class: 'ks-key-head' }, nameIn, del));
    (Array.isArray(stops) ? stops : []).forEach((stop, i) => key.append(stopRow(name, stop, i)));
    key.append(h('button', { type: 'button', onclick: () => addStop(name) }, '+ stop'));
    box.append(key);
  }
  markIssues();
}

function stopRow(name, stop, i) {
  const row = h('div', { class: 'ks-stop', 'data-stop': `${name}/${i}` });
  if (shown && shown[0] === name && shown[1] === i) row.classList.add('ks-on');
  const n = h('input', { value: stop.name ?? '', placeholder: 'stop name', title: 'Stop name' });
  n.addEventListener('change', () => { stop.name = n.value; changed(); });
  const c = h('input', { type: 'number', step: 'any', value: stop.coord ?? 0, title: 'Where on the key this stop sits' });
  c.addEventListener('change', () => { stop.coord = parseFloat(c.value) || 0; changed(); });
  const show = h('button', { type: 'button', title: 'Show this stop on the drawing' }, '👁');
  show.addEventListener('click', () => {
    shown = shown && shown[0] === name && shown[1] === i ? null : [name, i];
    renderDrawing();
    renderKeys();
  });
  const del = h('button', { type: 'button', title: 'Remove this stop' }, '×');
  del.addEventListener('click', () => { value.keyframes.keys[name].splice(i, 1); shown = null; changed({ rekeys: true, redraw: true }); });
  const vals = h('textarea', { spellcheck: 'false', rows: Math.max(2, Object.keys(stop.values || {}).length + 1), title: '"<element-id>.<attribute>": value' });
  vals.value = JSON.stringify(stop.values || {}, null, 1).replace(/\n\s*/g, '\n');
  vals.addEventListener('change', () => {
    try {
      stop.values = JSON.parse(vals.value);
      vals.style.outline = '';
      changed({ redraw: true });
    } catch {
      vals.style.outline = '2px solid var(--err)';
    }
  });
  row.append(n, c, show, del, vals);
  return row;
}

function addStop(name) {
  const stops = value.keyframes.keys[name];
  const last = stops[stops.length - 1];
  stops.push({ name: `stop${stops.length + 1}`, coord: last ? (last.coord ?? 0) + 1 : 0, values: last ? structuredClone(last.values || {}) : {} });
  changed({ rekeys: true });
}

$('addKey').addEventListener('click', () => {
  let n = 'key';
  for (let i = 2; n in value.keyframes.keys; i++) n = `key${i}`;
  const id = svgIds()[0] || 'element';
  value.keyframes.keys[n] = [
    { name: 'off', coord: 0, values: { [`${id}.opacity`]: 0 } },
    { name: 'on', coord: 1, values: { [`${id}.opacity`]: 1 } },
  ];
  changed({ rekeys: true });
});

$('base').addEventListener('change', () => {
  try {
    value.keyframes.base = JSON.parse($('base').value);
    changed({ redraw: true });
  } catch {}
});
$('allKf').addEventListener('change', () => {
  try {
    value.keyframes = JSON.parse($('allKf').value);
    shown = null;
    changed({ redraw: true, rekeys: true });
  } catch {}
});

// --- files -----------------------------------------------------------------------------------

$('loadSvg').addEventListener('click', () => $('svgFile').click());
$('loadKf').addEventListener('click', () => $('kfFile').click());
$('svgFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  value.svg = await f.text();
  e.target.value = '';
  changed({ redraw: true });
});
$('kfFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  try {
    value.keyframes = JSON.parse(await f.text());
    shown = null;
    changed({ redraw: true, rekeys: true });
  } catch (err) {
    alert(`${f.name}: ${err.message}`);
  }
  e.target.value = '';
});

// --- issues ----------------------------------------------------------------------------------

function renderIssues() {
  $('issues').replaceChildren(...issues.map((i) => h('div', { class: `ks-issue ${i.severity}` }, `${i.at || '/'}: ${i.message}`)));
}

function markIssues() {
  for (const e of document.querySelectorAll('.ks-bad')) e.classList.remove('ks-bad');
  for (const i of issues) {
    const m = /^\/keyframes\/keys\/([^/]+)(?:\/(\d+))?/.exec(i.at);
    if (!m) continue;
    const name = m[1].replace(/~1/g, '/').replace(/~0/g, '~');
    const sel = m[2] != null ? `[data-stop="${CSS.escape(`${name}/${m[2]}`)}"]` : `[data-key="${CSS.escape(name)}"]`;
    document.querySelector(sel)?.classList.add('ks-bad');
  }
}

function render() {
  renderDrawing();
  renderKeys();
  renderIssues();
  $('allKf').value = JSON.stringify(value.keyframes, null, 2);
  $('base').value = JSON.stringify(value.keyframes.base, null, 2);
}

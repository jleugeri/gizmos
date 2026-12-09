// Gizmo Studio for package instances (docs/packages.md).
//
// A session holds instances of any packages Studio has: `{ slug, doc, assets }`, where `doc` is
// the instance document and `assets` a Map path → Uint8Array of its files. The package's manifest
// decides the UI: its `main` blocks are tabs next to Preview, its `sidebar` blocks boxes in the
// sidebar. Each block opens in an editor for its type (chosen per block, remembered here): a
// preinstalled frame editor, one the package suggests, one added by URL, or a form from the type's
// schema. After every change Studio validates, generates and refreshes the preview, and gives each
// issue to the block that owns its pointer.

import { definePackageInstance, initGizmos, unmountGizmos, assetPathsOf } from '../gizmo-host.js';
import { buildTar, parseTar } from './tar.js';
import { adaptedOf, escapeToken, getAt, relativeTo, routeIssues, setAt } from './doc.js';
import { initialValue, schemaForm } from './forms.js';
import { openFrameEditor } from './frames.js';
import { studioPackages, uploadedPackages, urlPackages } from './packages.js';

const $ = (id) => document.getElementById(id);
const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k != null) e.append(k);
  return e;
};
const enc = new TextEncoder();
const dec = new TextDecoder();

/** Editors that come with Studio, by the types they handle. */
const PREINSTALLED = [
  { url: new URL('./editors/keyed-svg.html', import.meta.url).href, label: 'SVG keyframes', types: ['gizmo/keyed-svg@1'] },
  { url: new URL('./editors/fsm/index.html', import.meta.url).href, label: 'State machine', types: ['player/fsm@1'] },
];
const FILE_EDITOR = 'file';
const FORM_EDITOR = 'form';

const S = {
  sources: [], // package sources (packages.js)
  uploads: [], // { name, files: [[path, bytes]] } for the session
  urls: [], // package URLs for the session
  instances: [], // { slug, doc, assets: Map }
  active: 0,
  tab: 'preview',
  // Results for the active instance.
  issues: [],
  generated: null, // Map path → Uint8Array
  iface: null,
};

let current = null; // the open editor: { block, form?, frame?, close() }
const blobUrls = [];

function status(msg, err = false) {
  $('status').textContent = msg;
  $('status').classList.toggle('err', err);
}

// --- packages ----------------------------------------------------------------------------------

const idOf = (doc) => {
  const g = doc?.gizmo || '';
  const at = g.lastIndexOf('@');
  return at > 0 ? g.slice(0, at) : g;
};
/** The source of package `id`: one with the version an instance records (`version`), else the
 *  one added last (an uploaded or URL build overrides Studio's own). */
function sourceOf(id, version = null) {
  const has = (s, v) => s.manifests.some((m) => m.id === id && (v == null || m.version === v));
  const last = (v) => [...S.sources].reverse().find((s) => has(s, v));
  return (version != null && last(version)) || last(null) || null;
}
const versionOf = (doc) => {
  const g = doc?.gizmo || '';
  return g.includes('@') ? g.slice(g.lastIndexOf('@') + 1) : null;
};
const manifestOf = (id, version = null) => sourceOf(id, version)?.manifests.find((m) => m.id === id) || null;
const inst = () => S.instances[S.active] || null;

async function addSource(load, what) {
  try {
    const src = await load();
    S.sources = S.sources.filter((s) => s.key !== src.key);
    S.sources.push(src);
    status(`${what}: ${src.manifests.map((m) => m.label).join(', ') || 'no packages'}`);
    return src;
  } catch (e) {
    status(`${what}: ${e.message || e}`, true);
    return null;
  }
}

// --- updates: validate, generate, interface ----------------------------------------------------

let updateTimer = 0;
function changed() {
  clearTimeout(updateTimer);
  updateTimer = setTimeout(async () => {
    await update();
    scheduleSave();
  }, 300);
}

async function update() {
  const i = inst();
  if (!i) return;
  const id = idOf(i.doc);
  const src = sourceOf(id, versionOf(i.doc));
  if (!src) {
    S.issues = [{ severity: 'error', at: '/gizmo', message: `this Studio has no package \`${id}\` (add it under Packages…)` }];
    S.generated = null;
    S.iface = null;
  } else {
    S.issues = src.validate(id, i.doc, i.assets);
    const g = S.issues.some((x) => x.severity === 'error') ? null : src.generate(id, i.doc, i.assets);
    S.generated = g?.ok || null;
    if (g?.issues) S.issues.push(...g.issues);
    const f = S.generated ? src.interface(id, i.doc, i.assets) : null;
    S.iface = f?.ok || null;
  }
  i.bad = S.issues.some((x) => x.severity === 'error');
  refreshIssues();
  if (S.tab === 'preview') renderPreview();
  current?.frame?.sendContext?.();
}

function blocksOf(m) {
  return m ? m.blocks.map((b) => b.at) : [];
}

function refreshIssues() {
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const routed = routeIssues(S.issues, blocksOf(m));
  if (current) {
    const own = (routed.get(current.block.at) || []).map((x) => ({ ...x, at: relativeTo(x.at, current.block.at) }));
    current.form?.setIssues(own);
    current.frame?.setIssues(own);
    current.fileIssues?.(own);
  }
  for (const [at, f] of sideForms) {
    f.setIssues((routed.get(at) || []).map((x) => ({ ...x, at: relativeTo(x.at, at) })));
    f.box.classList.toggle('bad', (routed.get(at) || []).some((x) => x.severity === 'error'));
  }
  renderTabs(routed);
  renderProblems(routed);
  renderInstanceBar();
  const n = S.issues.filter((x) => x.severity === 'error').length;
  status(n ? `${n} problem(s)` : S.issues.length ? `OK, ${S.issues.length} warning(s)` : 'OK');
}

// --- main pane -----------------------------------------------------------------------------------

function renderTabs(routed = routeIssues(S.issues, blocksOf(manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc))))) {
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const tabs = [...(m?.blocks || []).filter((b) => b.place === 'main').map((b) => ({ id: b.at, label: b.label })), { id: 'preview', label: 'Preview' }];
  if (!tabs.some((t) => t.id === S.tab)) S.tab = 'preview';
  $('tabs').replaceChildren(
    ...tabs.map((t) => {
      const own = routed.get(t.id) || [];
      const errs = own.filter((x) => x.severity === 'error').length;
      const warns = own.length - errs;
      return h('button', { type: 'button', role: 'tab', class: t.id === S.tab ? 'on' : '', onclick: () => openTab(t.id) },
        t.label,
        errs ? h('span', { class: 'ps-count' }, String(errs)) : warns ? h('span', { class: 'ps-count warn' }, String(warns)) : null);
    })
  );
}

function closeEditor() {
  current?.close?.();
  current = null;
}

function openTab(id) {
  S.tab = id;
  closeEditor();
  renderTabs();
  if (id === 'preview') return renderPreview();
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  const block = m.blocks.find((b) => b.at === id);
  openBlock($('pane'), block, { main: true });
  refreshIssues();
}

function revokeBlobs() {
  while (blobUrls.length) URL.revokeObjectURL(blobUrls.pop());
}

let previewSeq = 0;
async function renderPreview() {
  const pane = $('pane');
  const seq = ++previewSeq;
  unmountGizmos(pane);
  revokeBlobs();
  const i = inst();
  if (!i) return pane.replaceChildren(h('div', { class: 'ps-note' }, 'No instance yet: create one with “+ New”.'));
  if (!S.generated) {
    return pane.replaceChildren(h('div', { class: 'ps-note' }, 'Nothing to show until the problems are fixed (see the sidebar).'));
  }
  const fig = h('figure', { class: 'gizmo' });
  pane.replaceChildren(h('div', { class: 'ps-preview' }, fig));
  const files = S.generated;
  const type = (p) => (p.endsWith('.svg') ? 'image/svg+xml' : p.endsWith('.json') ? 'application/json' : 'application/octet-stream');
  try {
    await definePackageInstance(fig, {
      module: sourceOf(idOf(i.doc), versionOf(i.doc)).key,
      doc: i.doc,
      assets: i.assets,
      file: async (p) => {
        if (!files.has(p)) throw new Error(`the package generated no ${p}`);
        const u = URL.createObjectURL(new Blob([files.get(p)], { type: type(p) }));
        blobUrls.push(u);
        return u;
      },
      text: async (p) => {
        if (!files.has(p)) throw new Error(`the package generated no ${p}`);
        return dec.decode(files.get(p));
      },
    });
    if (seq !== previewSeq) return;
    await initGizmos(pane);
  } catch (e) {
    if (seq === previewSeq) pane.replaceChildren(h('div', { class: 'ps-note' }, `Preview failed: ${e.message || e}`));
  }
}

// --- editors -------------------------------------------------------------------------------------

const hostOf = (u) => {
  try {
    const x = new URL(u, location.href);
    return x.origin === location.origin ? x.pathname : x.host + x.pathname;
  } catch {
    return u;
  }
};
const prefKey = (pkg, at) => `gizmo-studio:editor:${pkg}:${at}`;
const userEditorsKey = (type) => `gizmo-studio:editors:${type}`;
const userEditors = (type) => JSON.parse(localStorage.getItem(userEditorsKey(type)) || '[]');

function editorsFor(block) {
  const list = [];
  if (block.type === 'gizmo/asset@1') list.push({ id: FILE_EDITOR, label: 'File', from: 'Studio' });
  for (const e of PREINSTALLED) if (e.types.includes(block.type)) list.push({ id: e.url, url: e.url, label: e.label, from: 'Studio' });
  for (const src of S.sources) {
    for (const e of src.editors || []) {
      if (e.types.includes(block.type) && !list.some((x) => x.id === e.url)) list.push({ id: e.url, url: e.url, label: e.label, from: src.label });
    }
  }
  for (const u of block.suggested_editors || []) if (!list.some((e) => e.id === u)) list.push({ id: u, url: u, label: hostOf(u), from: 'suggested by the package' });
  for (const u of userEditors(block.type)) if (!list.some((e) => e.id === u)) list.push({ id: u, url: u, label: hostOf(u), from: 'added by you' });
  list.push({ id: FORM_EDITOR, label: 'Form', from: 'Studio, from the type’s schema' });
  return list;
}

function chosenEditor(block, main) {
  const list = editorsFor(block);
  const pref = localStorage.getItem(prefKey(idOf(inst().doc), block.at));
  if (pref && list.some((e) => e.id === pref)) return list.find((e) => e.id === pref);
  return main ? list[0] : list.find((e) => e.id === FILE_EDITOR) || list.find((e) => e.id === FORM_EDITOR);
}

function editorSelect(block, chosen, onPick) {
  const list = editorsFor(block);
  const sel = h('select', { title: `Editors for ${block.type}` },
    list.map((e) => h('option', { value: e.id, title: e.url || '' }, `${e.label} — ${e.from}`)),
    h('option', { value: '+url' }, 'Add an editor by URL…'));
  sel.value = chosen.id;
  sel.addEventListener('change', () => {
    let id = sel.value;
    if (id === '+url') {
      const u = prompt(`URL of an editor for ${block.type} (it speaks Studio's editor protocol v1):`);
      if (!u) return (sel.value = chosen.id);
      const href = new URL(u, location.href).href;
      localStorage.setItem(userEditorsKey(block.type), JSON.stringify([...new Set([...userEditors(block.type), href])]));
      id = href;
    }
    localStorage.setItem(prefKey(idOf(inst().doc), block.at), id);
    onPick();
  });
  return sel;
}

function setBlock(at, value) {
  const i = inst();
  i.doc = setAt(i.doc, at, value);
  changed();
}

/** Fill `block` by adaptor `a` from now on (setting its source block first if it is unset). */
function adaptFrom(block, a, main) {
  const i = inst();
  const src = manifestOf(idOf(i.doc), versionOf(i.doc))?.blocks.find((b) => b.at === a.from);
  if (getAt(i.doc, a.from) == null && src) i.doc = setAt(i.doc, a.from, initialValue(src.schema));
  setBlock(block.at, { adapted: { by: a.id, from: a.from } });
  main ? openTab(block.at) : renderSide();
}

/** Replace adapted `block` by a held copy of what its adaptor makes now. */
function editCopy(block, main) {
  const i = inst();
  const id = idOf(i.doc);
  const r = sourceOf(id, versionOf(i.doc)).resolve(id, i.doc, i.assets);
  if (!r.ok) return status(`Cannot copy ${block.at}: ${(r.issues || []).map((x) => x.message).join('; ')}`, true);
  setBlock(block.at, getAt(r.ok, block.at));
  main ? openTab(block.at) : renderSide();
}

/** Open `block`'s chosen editor in `container` (the main pane, or a sidebar box body). */
function openBlock(container, block, { main }) {
  const i = inst();
  const value = getAt(i.doc, block.at);
  const chosen = chosenEditor(block, main);
  const head = h('div', { class: 'ps-editor-head' },
    h('span', { class: 'ps-dim' }, block.type),
    editorSelect(block, chosen, () => (main ? openTab(block.at) : renderSide())));
  const body = h('div', { class: 'ps-editor-body' });
  container.replaceChildren(...(main ? [head, body] : [body]));
  if (!main) container.parentElement.querySelector('header')?.append(head.lastChild);
  const ed = { block, close() {} };
  const adapted = adaptedOf(value);
  // A block that adaptors can fill: switch between holding it and generating it.
  const ways = block.adaptors || [];
  if (ways.length && !adapted) {
    head.append(h('select', {
      title: 'Generate this block from another one instead of holding it',
      onchange: (e) => {
        const a = ways[+e.target.value];
        if (a) adaptFrom(block, a, main);
      },
    }, h('option', { value: '' }, 'Generate from…'), ways.map((a, k) => h('option', { value: k }, `${a.from} (${a.id})`))));
  }
  if (adapted) {
    body.append(h('div', { class: 'ps-note' },
      `Generated from ${adapted.from} by ${adapted.by}: edit ${adapted.from}. `,
      h('button', {
        type: 'button',
        title: 'Hold a copy of the current output instead; it stops following its source',
        onclick: () => editCopy(block, main),
      }, 'Edit a copy')));
  } else if (value == null && block.optional) {
    body.append(h('div', { class: 'ps-note' }, 'Not set. ',
      h('button', { type: 'button', onclick: () => { setBlock(block.at, initialValue(block.schema)); main ? openTab(block.at) : renderSide(); } }, 'Set it')));
  } else if (chosen.id === FILE_EDITOR) {
    Object.assign(ed, fileEditor(body, block, value));
  } else if (chosen.id === FORM_EDITOR) {
    const form = schemaForm(block.schema, value ?? undefined, { onChange: (v) => setBlock(block.at, v) });
    body.append(form.el);
    ed.form = form;
  } else {
    ed.frame = openFrameEditor(body, {
      url: chosen.url,
      block,
      value: value ?? null,
      schema: block.schema,
      onChange: (v) => setBlock(block.at, v),
      context: () => ({ doc: inst().doc, interface: S.iface }),
    });
    ed.close = () => ed.frame.close();
  }
  if (main) current = ed;
  return ed;
}

/** A `gizmo/asset@1` block: pick one of the instance's files (of an accepted format), or add one. */
function fileEditor(body, block, value) {
  const i = inst();
  const accepts = block.accepts || [];
  const sel = h('select', {}, h('option', { value: '' }, '(none)'), [...i.assets.keys()].map((p) => h('option', { value: p }, p)));
  sel.value = value?.asset || '';
  const fmt = h('select', { title: 'The file’s format' }, (accepts.length ? accepts : [value?.type || '']).map((t) => h('option', { value: t }, t || '(any)')));
  if (value?.type) fmt.value = value.type;
  const put = () => setBlock(block.at, sel.value ? { asset: sel.value, ...(fmt.value ? { type: fmt.value } : {}) } : null);
  sel.addEventListener('change', put);
  fmt.addEventListener('change', put);
  const input = h('input', { type: 'file', hidden: true });
  input.addEventListener('change', async () => {
    const f = input.files[0];
    if (!f) return;
    const path = `assets/${f.name}`;
    i.assets.set(path, new Uint8Array(await f.arrayBuffer()));
    sel.append(h('option', { value: path }, path));
    sel.value = path;
    put();
    renderSide();
  });
  const issuesBox = h('div');
  body.append(h('div', { class: 'ps-box-body' },
    h('div', { class: 'ps-row' }, sel, fmt),
    h('div', { class: 'ps-row' }, h('button', { type: 'button', onclick: () => input.click() }, 'Add a file…'), input),
    accepts.length ? h('div', { class: 'ps-hint' }, `Takes ${accepts.join(', ')}.`) : null,
    issuesBox));
  const setIssues = (list) => issuesBox.replaceChildren(...list.map((x) => h('div', { class: `pf-issue pf-${x.severity}` }, x.message)));
  return { fileIssues: setIssues, setIssues };
}

// --- sidebar -----------------------------------------------------------------------------------

const sideForms = new Map(); // block pointer → { setIssues, box }

function box(title, ...body) {
  return h('section', { class: 'ps-box' }, h('header', {}, title), h('div', { class: 'ps-box-body' }, ...body));
}

function renderSide() {
  for (const f of sideForms.values()) f.close?.();
  sideForms.clear();
  const side = $('side');
  const i = inst();
  if (!i) return side.replaceChildren(box('Start', h('p', { class: 'ps-hint' }, 'Create an instance of a gizmo with “+ New”, or import a .tar.')));
  const id = idOf(i.doc);
  const m = manifestOf(id, versionOf(i.doc));
  const slug = h('input', { value: i.slug, pattern: '[a-z0-9][a-z0-9-]*' });
  slug.addEventListener('change', () => {
    const s = slug.value.trim();
    if (/^[a-z0-9][a-z0-9-]*$/.test(s) && !S.instances.some((x) => x !== i && x.slug === s)) {
      i.slug = s;
      renderInstanceBar();
      scheduleSave();
    } else slug.value = i.slug;
  });
  const caption = h('textarea', { rows: 2, placeholder: 'Shown under the figure', spellcheck: 'true' });
  caption.value = i.doc.caption || '';
  caption.addEventListener('change', () => setBlock('/caption', caption.value || undefined));
  const del = h('button', { type: 'button', title: 'Remove this instance from the session' }, 'Remove');
  del.addEventListener('click', () => {
    if (!confirm(`Remove “${i.slug}” from this session?`)) return;
    S.instances.splice(S.active, 1);
    S.active = Math.max(0, S.active - 1);
    selectInstance(S.active);
  });
  const boxes = [
    box(h('span', {}, 'Instance'),
      h('label', { class: 'ps-field' }, 'Name', slug),
      h('label', { class: 'ps-field' }, 'Caption', caption),
      h('div', { class: 'ps-row ps-hint' }, `${m?.label || id} (${i.doc.gizmo})`, h('span', { style: 'flex:1' }), del)),
  ];
  for (const block of (m?.blocks || []).filter((b) => b.place === 'sidebar')) {
    const b = h('section', { class: 'ps-box' }, h('header', {}, block.label), h('div', { class: 'ps-box-body' }));
    boxes.push(b);
    const ed = openBlock(b.querySelector('.ps-box-body'), block, { main: false });
    sideForms.set(block.at, {
      box: b,
      setIssues: (l) => (ed.form?.setIssues(l), ed.frame?.setIssues(l), ed.setIssues?.(l)),
      close: () => ed.close?.(),
    });
  }
  boxes.push(filesBox(i));
  boxes.push(h('section', { class: 'ps-box', id: 'problems' }, h('header', {}, 'Problems'), h('div', { class: 'ps-box-body' })));
  side.replaceChildren(...boxes);
  refreshIssues();
}

function filesBox(i) {
  const used = assetPathsOf(i.doc);
  const input = h('input', { type: 'file', multiple: true, hidden: true });
  input.addEventListener('change', async () => {
    for (const f of input.files) i.assets.set(`assets/${f.name}`, new Uint8Array(await f.arrayBuffer()));
    changed();
    renderSide();
  });
  const list = h('ul', { class: 'ps-files', style: 'margin:0;padding:0;list-style:none' },
    [...i.assets.entries()].map(([p, b]) =>
      h('li', {}, h('span', { title: p }, p), h('span', { class: 'ps-dim', style: 'flex:none' }, `${(b.length / 1024).toFixed(1)} kB${used.has(p) ? '' : ', unused'}`),
        h('button', { type: 'button', class: 'pf-del', title: 'Remove', onclick: () => { i.assets.delete(p); changed(); renderSide(); } }, '×'))));
  return box('Files', list, h('div', { class: 'ps-row' }, h('button', { type: 'button', onclick: () => input.click() }, 'Add files…'), input));
}

function renderProblems(routed) {
  const body = document.querySelector('#problems .ps-box-body');
  if (!body) return;
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const label = (at) => m?.blocks.find((b) => b.at === at)?.label || at;
  const rows = [];
  for (const [at, list] of routed) {
    for (const x of list) {
      const go = () => {
        const b = m?.blocks.find((bb) => bb.at === at);
        if (b?.place === 'main') openTab(at);
      };
      rows.push(h('div', { class: `ps-problem ${x.severity}`, onclick: go, title: x.at }, `${at ? label(at) + ': ' : ''}${x.message}`));
    }
  }
  body.replaceChildren(...(rows.length ? rows : [h('span', { class: 'ps-hint' }, 'None.')]));
}

// --- instances ---------------------------------------------------------------------------------

function renderInstanceBar() {
  $('instances').replaceChildren(
    ...S.instances.map((x, n) => h('button', { type: 'button', class: `${n === S.active ? 'on' : ''} ${x.bad ? 'bad' : ''}`, onclick: () => selectInstance(n) }, x.slug)),
    h('button', { type: 'button', title: 'A new instance of a gizmo', onclick: newInstanceDialog }, '+ New')
  );
}

async function selectInstance(n) {
  S.active = Math.min(n, S.instances.length - 1);
  closeEditor();
  S.issues = [];
  S.generated = null;
  renderInstanceBar();
  renderSide();
  await update();
  openTab(S.tab);
  scheduleSave();
}

function uniqueSlug(base) {
  let s = base;
  for (let n = 2; S.instances.some((x) => x.slug === s); n++) s = `${base}-${n}`;
  return s;
}

function newInstanceDialog() {
  const all = S.sources.flatMap((src) => src.manifests.map((m) => ({ src, m })));
  if (!all.length) return status('No packages: add one under Packages…', true);
  $('newPackage').replaceChildren(...all.map(({ src, m }, n) => h('option', { value: String(n) }, `${m.label} (${m.id}@${m.version}, ${src.label})`)));
  $('newSlug').value = uniqueSlug(all[0].m.id.split('-').pop());
  $('newPackage').onchange = () => ($('newSlug').value = uniqueSlug(all[+$('newPackage').value].m.id.split('-').pop()));
  $('newDialog').onclose = () => {
    if ($('newDialog').returnValue !== 'ok') return;
    const { src, m } = all[+$('newPackage').value];
    const doc = src.demo(m.id) || { gizmo: `${m.id}@${m.version}` };
    S.instances.push({ slug: uniqueSlug($('newSlug').value.trim() || m.id), doc, assets: new Map() });
    S.tab = 'preview';
    selectInstance(S.instances.length - 1);
  };
  $('newDialog').showModal();
}

// --- instances from the page that opened Studio -----------------------------------------------
//
// A page that opens Studio (`window.open`) can hand it an instance: Studio posts
// `{ gizmoStudio: 1, type: 'ready' }` to its opener, which answers with
// `{ gizmoStudio: 1, type: 'open', slug, doc }` (an instance document; `"gizmo"` may leave out the
// version, which then is the one this Studio has; required blocks it leaves out get their
// defaults; `assets`, path → bytes, is optional).
// Studio adds it as a new instance and shows it. Only the opener is listened to.

const HANDOFF = 1;

function openHandedOff(msg) {
  const doc = msg.doc;
  const id = idOf(doc);
  const m = manifestOf(id);
  if (!m) return status(`Cannot open what was sent: this Studio has no package \`${id}\``, true);
  if (!String(doc.gizmo).includes('@')) doc.gizmo = `${m.id}@${m.version}`;
  // Required blocks the sender left out start from their defaults, as in a new instance.
  let full = doc;
  for (const b of m.blocks) {
    if (!b.optional && b.schema && getAt(full, b.at) == null) full = setAt(full, b.at, initialValue(b.schema));
  }
  const assets = new Map(Object.entries(msg.assets || {}).map(([k, v]) => [k, v instanceof Uint8Array ? v : new Uint8Array(v)]));
  S.instances.push({ slug: uniqueSlug(String(msg.slug || m.id).replace(/[^A-Za-z0-9_-]+/g, '-') || m.id), doc: full, assets });
  S.tab = 'preview';
  status(`Opened ${S.instances.at(-1).slug} (${m.label})`);
  return selectInstance(S.instances.length - 1);
}

function listenToOpener(started) {
  if (!window.opener) return;
  window.addEventListener('message', async (ev) => {
    if (ev.source !== window.opener) return;
    const msg = ev.data;
    if (!msg || msg.gizmoStudio !== HANDOFF || msg.type !== 'open' || !msg.doc?.gizmo) return;
    await started;
    openHandedOff(msg)?.catch?.((e) => status(`Open failed: ${e.message || e}`, true));
  });
  started.then(() => window.opener?.postMessage({ gizmoStudio: HANDOFF, type: 'ready' }, '*'));
}

// --- packages dialog ---------------------------------------------------------------------------

function renderPackageList() {
  $('packageList').replaceChildren(
    ...S.sources.map((src) =>
      h('div', { class: 'ps-pkg' }, h('strong', {}, src.label), h('span', { class: 'ps-dim' }, ` (${src.origin})`),
        h('ul', {}, src.manifests.map((m) => h('li', {}, `${m.label} — ${m.id}@${m.version}`)))))
  );
}

async function addUpload(name, files) {
  const src = await addSource(() => uploadedPackages(name, files), name);
  if (src) {
    S.uploads = S.uploads.filter((u) => u.name !== name);
    S.uploads.push({ name, files: [...files.entries()].filter(([p]) => /\.(js|wasm)$/.test(p)) });
    scheduleSave();
  }
  return src;
}

$('btnPackages').addEventListener('click', () => {
  renderPackageList();
  $('packagesDialog').showModal();
});
$('btnUploadPackage').addEventListener('click', () => $('packageFile').click());
$('packageFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  e.target.value = '';
  if (!f) return;
  await addUpload(f.name.replace(/\.tar$/, ''), parseTar(await f.arrayBuffer()));
  renderPackageList();
  update();
});
$('btnAddUrl').addEventListener('click', async () => {
  const u = $('packageUrl').value.trim();
  if (!u) return;
  const src = await addSource(() => urlPackages(u), u);
  if (src) {
    S.urls = [...new Set([...S.urls, src.key])];
    scheduleSave();
  }
  renderPackageList();
  update();
});

// --- import / export ---------------------------------------------------------------------------

async function moduleFiles(src) {
  if (src.origin === 'upload') return [src.files.js, src.files.wasm];
  const jsUrl = src.key;
  const wasmUrl = jsUrl.replace(/\.js$/, '_bg.wasm');
  const [js, wasm] = await Promise.all([jsUrl, wasmUrl].map(async (u) => {
    const r = await fetch(u);
    if (!r.ok) throw new Error(`${u}: HTTP ${r.status}`);
    return new Uint8Array(await r.arrayBuffer());
  }));
  return [{ name: jsUrl.split('/').pop(), data: js }, { name: wasmUrl.split('/').pop(), data: wasm }];
}

async function exportTar() {
  const entries = [];
  const used = new Map(); // package id → source
  const skipped = [];
  for (const x of S.instances) {
    const id = idOf(x.doc);
    const src = sourceOf(id, versionOf(x.doc));
    const dir = `instances/${x.slug}`;
    entries.push({ name: `${dir}/instance.json`, data: JSON.stringify(x.doc, null, 2) + '\n' });
    for (const [p, b] of x.assets) entries.push({ name: `${dir}/${p}`, data: b });
    const g = src?.generate(id, x.doc, x.assets);
    if (g?.ok) {
      for (const [p, b] of g.ok) entries.push({ name: `${dir}/generated/${p}`, data: b });
      used.set(id, src);
    } else skipped.push(x.slug);
  }
  for (const [id, src] of used) {
    const files = await moduleFiles(src);
    for (const f of files) entries.push({ name: `packages/${id}/${f.name}`, data: f.data });
    const js = files[0].name;
    entries.push({ name: `packages/${id}/package.js`, data: `export * from './${js}';\nexport { default } from './${js}';\n` });
  }
  for (const f of ['gizmo-host.js', 'gizmo.css']) {
    const r = await fetch(new URL(`../${f}`, import.meta.url));
    entries.push({ name: f, data: new Uint8Array(await r.arrayBuffer()) });
  }
  const figs = S.instances.filter((x) => !skipped.includes(x.slug))
    .map((x) => `  <figure class="gizmo" data-gizmo-src="instances/${x.slug}/"></figure>`).join('\n');
  entries.push({ name: 'index.html', data: `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Gizmos</title>
  <link rel="stylesheet" href="gizmo.css">
  <script type="module" src="gizmo-host.js"></script>
</head>
<body>
${figs}
</body>
</html>
` });
  const blob = new Blob([buildTar(entries)], { type: 'application/x-tar' });
  const a = h('a', { href: URL.createObjectURL(blob), download: 'gizmos.tar' });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  status(skipped.length ? `Exported; not generated (fix their problems first): ${skipped.join(', ')}` : `Exported ${S.instances.length} instance(s).`, skipped.length > 0);
}

async function importTar(name, buf) {
  const files = parseTar(buf);
  if ([...files.keys()].some((p) => p.endsWith('_bg.wasm') && !p.startsWith('packages/'))) await addUpload(name.replace(/\.tar$/, ''), files);
  let n = 0;
  for (const [p, b] of files) {
    const m = /^(?:.*\/)?instances\/([^/]+)\/instance\.json$/.exec(p);
    if (!m) continue;
    const dir = p.slice(0, -'instance.json'.length);
    const assets = new Map();
    for (const [q, c] of files) if (q.startsWith(`${dir}assets/`)) assets.set(q.slice(dir.length), c);
    S.instances.push({ slug: uniqueSlug(m[1]), doc: JSON.parse(dec.decode(b)), assets });
    n++;
  }
  // A bundle's packages this Studio does not have yet.
  for (const [p] of files) {
    const m = /^(?:.*\/)?packages\/([^/]+)\/package\.js$/.exec(p);
    if (!m || manifestOf(m[1])) continue;
    const dir = p.slice(0, -'package.js'.length);
    const pkgFiles = new Map([...files].filter(([q]) => q.startsWith(dir) && !q.endsWith('/package.js')));
    await addUpload(m[1], pkgFiles);
  }
  status(`${name}: ${n} instance(s)`);
  if (n) await selectInstance(S.instances.length - n);
}

$('btnExport').addEventListener('click', () => exportTar().catch((e) => status(`Export failed: ${e.message || e}`, true)));
$('btnImport').addEventListener('click', () => $('importFile').click());
$('importFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  e.target.value = '';
  if (f) await importTar(f.name, await f.arrayBuffer()).catch((err) => status(`${f.name}: ${err.message || err}`, true));
});

// --- session (IndexedDB) -----------------------------------------------------------------------

const DB = { name: 'gizmo-package-studio', store: 'session', key: 'current' };
function idb(mode, fn) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(DB.name, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(DB.store);
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const tx = open.result.transaction(DB.store, mode);
      const req = fn(tx.objectStore(DB.store));
      tx.oncomplete = () => resolve(req?.result);
      tx.onerror = () => reject(tx.error);
    };
  });
}
let saveTimer = 0;
function scheduleSave() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    const data = {
      version: 1,
      active: S.active,
      tab: S.tab,
      urls: S.urls,
      uploads: S.uploads,
      instances: S.instances.map((x) => ({ slug: x.slug, doc: x.doc, assets: [...x.assets] })),
    };
    idb('readwrite', (st) => st.put(data, DB.key)).catch((e) => console.warn('[studio] save failed', e));
  }, 500);
}
async function restore() {
  const data = await idb('readonly', (st) => st.get(DB.key)).catch(() => null);
  if (!data || data.version !== 1) return false;
  for (const u of data.uploads || []) await addUpload(u.name, new Map(u.files));
  for (const u of data.urls || []) {
    const src = await addSource(() => urlPackages(u), u);
    if (src) S.urls.push(src.key);
  }
  S.instances = (data.instances || []).map((x) => ({ slug: x.slug, doc: x.doc, assets: new Map(x.assets) }));
  S.active = data.active || 0;
  S.tab = data.tab || 'preview';
  return S.instances.length > 0;
}

// --- start -------------------------------------------------------------------------------------

async function start() {
  const studioSrc = await addSource(studioPackages, 'Studio');
  // `?package=<url>` adds a package module by URL (e.g. a gizmo repository's published build).
  const pkgParam = new URLSearchParams(location.search).get('package');
  if (pkgParam) {
    const src = await addSource(() => urlPackages(pkgParam), pkgParam);
    if (src) S.urls = [...new Set([...S.urls, src.key])];
  }
  if (!(await restore()) && studioSrc?.manifests.length) {
    const m = studioSrc.manifests[0];
    S.instances.push({ slug: m.id.split('-').pop(), doc: studioSrc.demo(m.id) || { gizmo: `${m.id}@${m.version}` }, assets: new Map() });
  }
  renderInstanceBar();
  if (S.instances.length) await selectInstance(S.active);
  else renderSide();
}

const started = start();
started.catch((e) => status(`Studio failed to start: ${e.message || e}`, true));
listenToOpener(started.catch(() => {}));

// Gizmo Studio for package instances (docs/packages.md).
//
// A session holds instances of any packages Studio has: `{ slug, doc, assets }`, where `doc` is
// the instance document and `assets` a Map path → Uint8Array of its files. The package's manifest
// decides the UI: its `main` blocks are tabs next to Preview, its `sidebar` blocks boxes in the
// sidebar. Each block opens in an editor for its type (chosen per block, remembered here): one of
// Studio's, one a package brings (in-page modules whose views are panels), or a form from the
// type's schema. After every change Studio validates, generates and refreshes the preview, and gives each
// issue to the block that owns its pointer.

import { definePackageInstance, initGizmos, unmountGizmos, assetPathsOf } from '../gizmo-host.js';
import { buildTar, parseTar } from './tar.js';
import { adaptedOf, escapeToken, getAt, relativeTo, routeIssues, setAt } from './doc.js';
import { initialValue, schemaForm } from './forms.js';
import { studioPackages, uploadedPackages, urlPackages } from './packages.js';
import { openWorkspace, removeFromWorkspace, sendChanged, watchWorkspace } from './workspace.js';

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
  { id: 'keyed-svg', moduleUrl: new URL('./editors/keyed-svg/editor.js', import.meta.url).href, label: 'SVG keyframes', types: ['gizmo/keyed-svg@1'] },
  { id: 'fsm', moduleUrl: new URL('./editors/fsm/editor.js', import.meta.url).href, label: 'State machine', types: ['player/fsm@1'] },
  { id: 'controls', moduleUrl: new URL('./editors/controls/editor.js', import.meta.url).href, label: 'Controls', types: ['gizmo/controls@1'] },
];
const FILE_EDITOR = 'file';
const FORM_EDITOR = 'form';
const PREVIEW = 'panel:studio:preview:'; // the Preview tab: Studio's own `preview` view

const S = {
  sources: [], // package sources (packages.js)
  uploads: [], // { name, files: [[path, bytes]] } for the session
  urls: [], // package URLs for the session
  instances: [], // every instance, of any gizmo (its document names it): { slug, doc, assets: Map }
  active: 0,
  tab: PREVIEW,
  // Results for the active instance.
  issues: [],
  generated: null, // Map path → Uint8Array
  iface: null,
};

let current = null; // the open editor: { block, form?, close() }
// The project's instances when Studio is served on a folder (workspace.js): `{ root, version,
// instances }`; `S.instances` is that same list. Null in a browser session.
let WS = null;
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
    await loadEditorModules(src);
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
  const used = assetPathsOf(i.doc);
  for (const p of i.assets.keys()) {
    if (!used.has(p)) S.issues.push({ severity: 'warning', at: '', asset: p, message: `${p} is not used (it is left out of the export)` });
  }
  i.bad = S.issues.some((x) => x.severity === 'error');
  for (const [k, s] of sessions) s.then((x) => x.update?.(getAt(i.doc, k.split('\n')[1]) ?? null), () => {});
  refreshIssues();
}

// An optional block that only feeds adaptors (a schematic a drawing can be generated from) is
// left out while it is unset and nothing is generated from it: it appears once the user picks
// “Generate from …” on a block it can fill.
function dormant(m, b) {
  if (!b.optional || getAt(inst()?.doc, b.at) != null) return false;
  // An adaptor's settings: only while a block is made by it.
  if (b.settings_of) return !m.blocks.some((x) => adaptedOf(getAt(inst().doc, x.at))?.by === b.settings_of);
  const feeds = m.blocks.filter((x) => (x.adaptors || []).some((a) => a.from === b.at));
  return feeds.length > 0 && !feeds.some((x) => adaptedOf(getAt(inst().doc, x.at))?.from === b.at);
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
    current.fileIssues?.(own);
  }
  // In-page editors get their block's issues (pointers relative to the block), if they take them.
  for (const [k, sess] of sessions) {
    const at = k.split('\n')[1];
    const own = (at ? routed.get(at) || [] : S.issues).map((x) => ({ ...x, at: relativeTo(x.at, at) }));
    sess.then((x) => x.issues?.(own), () => {});
  }
  for (const [at, f] of sideForms) {
    f.setIssues((routed.get(at) || []).map((x) => ({ ...x, at: relativeTo(x.at, at) })));
    f.box.classList.toggle('bad', (routed.get(at) || []).some((x) => x.severity === 'error'));
  }
  renderTabs(routed);
  renderProblems(routed);
  renderInstanceBar();
  const n = S.issues.filter((x) => x.severity === 'error').length;
  const w = S.issues.length - n;
  status(n ? `${n} problem(s)${w ? `, ${w} warning(s)` : ''} ▴` : w ? `OK, ${w} warning(s) ▴` : 'OK');
  $('status').classList.toggle('ps-has-issues', S.issues.length > 0);
  if (!S.issues.length) problemsPop.hidden = true;
}

// --- main pane -----------------------------------------------------------------------------------

function renderTabs(routed = routeIssues(S.issues, blocksOf(manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc))))) {
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const panels = panelsOf(m);
  const panelled = new Set(panels.map((p) => p.block));
  // A generated block has no tab of its own: its source's tab (and menu) is where it is edited.
  const generated = (at) => at && Boolean(adaptedOf(getAt(inst()?.doc, at)));
  const mains = panels.filter((p) => p.place === 'main' && !generated(p.block));
  const tabs = [
    ...mains.filter((p) => p.rank <= 0).map((p) => ({ id: p.key, label: p.label, issuesOf: p.block || undefined })),
    ...(m?.blocks || []).filter((b) => b.place === 'main' && !panelled.has(b.at) && !dormant(m, b) && !generated(b.at)).map((b) => ({ id: b.at, label: b.label })),
    ...mains.filter((p) => p.rank > 0).map((p) => ({ id: p.key, label: p.label, issuesOf: p.block || undefined })),
  ];
  // (A block's place in the document asks for the tab that edits it.)
  if (!tabs.some((t) => t.id === S.tab)) S.tab = tabs.find((t) => t.issuesOf === S.tab)?.id || tabs.find((t) => t.id === PREVIEW)?.id || tabs[0]?.id || PREVIEW;
  $('tabs').replaceChildren(
    ...tabs.map((t) => {
      const own = t.id === PREVIEW ? [] : routed.get(t.issuesOf ?? t.id) || [];
      const errs = own.filter((x) => x.severity === 'error').length;
      const warns = own.length - errs;
      return h('button', { type: 'button', role: 'tab', class: t.id === S.tab ? 'on' : '', 'data-block': t.issuesOf ?? t.id, onclick: () => openTab(t.id) },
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
  showSidePanels();
  if (!inst()) {
    unmountGizmos($('pane'));
    return $('pane').replaceChildren(h('div', { class: 'ps-note' },
      'No instances yet. ',
      h('button', { type: 'button', class: 'primary', onclick: () => newInstanceDialog() }, 'New instance…')));
  }
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  // A block edited in panels opens as its main panel.
  const panel = panelsOf(m).find((p) => p.key === id || (p.block === id && p.place === 'main'));
  if (panel) {
    S.tab = panel.key;
    renderTabs();
    showSidePanels();
    unmountGizmos($('pane'));
    const el = h('div', { class: 'ps-panel' });
    const block = m.blocks.find((b) => b.at === panel.block);
    if (block) {
      // A block's main panel keeps the block's header: its details (ⓘ) and its menu (the editor,
      // when Studio chose it and not the package, and where the block comes from).
      const placed = (m.panels || []).some((q) => q.block === block.at);
      const chosen = placed ? null : chosenEditor(block, true);
      const menu = blockMenu(block, true, chosen);
      const head = h('div', { class: 'ps-editor-head' }, blockInfo(block, chosen), menu, ...[whereFrom(block, true)].filter(Boolean));
      $('pane').replaceChildren(h('div', { class: 'ps-panel-wrap' }, head, el));
      // The editor's own controls for this view join the header (`session.tools(view)`), and the
      // ways it can fill the block (`session.sources(view)`, e.g. Load SVG…) join the menu.
      sessionFor(panel).then((sess) => {
        if (!adaptedOf(getAt(inst().doc, block.at))) menu?.addSources(sess.sources?.(panel.view) || []);
        const tools = sess.tools?.(panel.view) || [];
        if (tools.length && head.isConnected) head.append(h('span', { class: 'ps-head-sep' }), ...tools);
      }, () => {});
    } else $('pane').replaceChildren(el);
    current = { block: block || { at: '' }, close: mountPanel(el, panel) };
    return refreshIssues();
  }
  const block = m.blocks.find((b) => b.at === id);
  openBlock($('pane'), block, { main: true });
  refreshIssues();
}

function revokeBlobs() {
  while (blobUrls.length) URL.revokeObjectURL(blobUrls.pop());
}

let previewSeq = 0;
// The preview shows the figure as a page would. A figure fills its container's width (all do
// today), so it is shown at the size that fits the view (“Fit”), or at the view's full width
// (“Fill”, scrolling as a page would).
const SIZE_KEY = 'gizmo-studio:preview-size';
let previewObserver = null;

function previewBar(refit) {
  const sel = h('select', { title: 'How big to show the figure' },
    h('option', { value: 'fit' }, 'Fit to view'),
    h('option', { value: 'fill' }, 'Full width'));
  sel.value = localStorage.getItem(SIZE_KEY) || 'fit';
  sel.addEventListener('change', () => {
    localStorage.setItem(SIZE_KEY, sel.value);
    refit();
  });
  return h('div', { class: 'ps-preview-bar' }, h('label', { class: 'ps-dim' }, 'Size ', sel));
}

function fitFigure(box, fig) {
  previewObserver?.disconnect();
  fig.style.width = '';
  if ((localStorage.getItem(SIZE_KEY) || 'fit') !== 'fit') return;
  const pad = (k) => parseFloat(getComputedStyle(box)[k]) || 0;
  const W = box.clientWidth - pad('paddingLeft') - pad('paddingRight');
  // Only a figure that fills its container is fitted; one with a size of its own keeps it.
  if (Math.abs(fig.offsetWidth - W) > 2) return;
  const fit = () => {
    // Room below the figure's top (padding, margins), down to the bottom padding.
    const top = fig.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
    const H = box.clientHeight - top - pad('paddingBottom') - (parseFloat(getComputedStyle(fig).marginBottom) || 0);
    const W = box.clientWidth - pad('paddingLeft') - pad('paddingRight');
    // The widest width whose height fits (height grows with width, not in proportion: the
    // control bar's does not).
    const fits = (w) => {
      fig.style.width = `${w}px`;
      return fig.offsetHeight <= H - 1;
    };
    if (fits(Math.floor(W))) return;
    let lo = 240;
    let hi = Math.floor(W);
    while (hi - lo > 2) {
      const mid = Math.floor((lo + hi) / 2);
      if (fits(mid)) lo = mid;
      else hi = mid;
    }
    fig.style.width = `${lo}px`;
  };
  fit();
  // Refit when the view resizes, or when the figure's height changes on its own (late drawings).
  let frame = 0;
  previewObserver = new ResizeObserver(() => {
    if (!fig.isConnected) return previewObserver?.disconnect();
    cancelAnimationFrame(frame);
    // (A fit that ends at the same size reports nothing, so this does not loop.)
    frame = requestAnimationFrame(fit);
  });
  previewObserver.observe(box);
  previewObserver.observe(fig);
}

/** Pointing at a view of the preview lights up the tab that edits it (its drawing's block, a
 * timeline's trace). */
function hintTabs(box) {
  const light = (view) => {
    const slot = view?.dataset.view;
    const blocks = slot ? [`/views/${slot}`, ...(view.dataset.viewKind === 'timeline' ? ['/trace'] : [])] : [];
    for (const b of $('tabs').querySelectorAll('button[data-block]')) b.classList.toggle('ps-tab-hint', blocks.includes(b.dataset.block));
    // The controls bar is edited in the sidebar's Controls box.
    const nav = view?.dataset.viewKind === 'nav';
    for (const box of document.querySelectorAll('#side > section')) {
      const name = box.title || box.getAttribute('aria-label') || box.querySelector('header')?.textContent.trim() || '';
      box.classList.toggle('ps-side-hint', nav && name.startsWith('Controls'));
    }
  };
  box.addEventListener('pointerover', (ev) => light(ev.composedPath().find((n) => n.dataset?.view)));
  box.addEventListener('pointerleave', () => light(null));
}

async function renderPreview(pane) {
  const seq = ++previewSeq;
  unmountGizmos(pane);
  revokeBlobs();
  const i = inst();
  if (!S.generated) {
    return pane.replaceChildren(h('div', { class: 'ps-note' }, 'Nothing to show until the problems are fixed (see the sidebar).'));
  }
  const fig = h('figure', { class: 'gizmo' });
  const box = h('div', { class: 'ps-preview' }, fig);
  pane.replaceChildren(previewBar(() => fitFigure(box, fig)), box);
  hintTabs(box);
  const files = S.generated;
  const type = (p) => (p.endsWith('.svg') ? 'image/svg+xml' : p.endsWith('.json') ? 'application/json' : 'application/octet-stream');
  try {
    await definePackageInstance(fig, {
      module: sourceOf(idOf(i.doc), versionOf(i.doc)).key,
      doc: JSON.parse(dec.decode(files.get('instance.json'))),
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
    if (seq !== previewSeq) return;
    editableCaption(fig, i);
    fitFigure(box, fig);
  } catch (e) {
    if (seq === previewSeq) pane.replaceChildren(h('div', { class: 'ps-note' }, `Preview failed: ${e.message || e}`));
  }
}

// The caption is edited where it shows: under the figure (its plain text; blank removes it).
function editableCaption(fig, i) {
  let cap = fig.querySelector(':scope > figcaption');
  if (!cap) fig.append((cap = h('figcaption', { class: 'ps-caption-empty' })));
  cap.contentEditable = 'plaintext-only';
  cap.spellcheck = true;
  cap.dataset.placeholder = 'Add a caption';
  cap.title = 'The caption: click to edit';
  cap.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      cap.blur();
    }
  });
  cap.addEventListener('blur', () => {
    const text = cap.textContent.trim();
    if (text !== (i.doc.caption || '')) setBlock('/caption', text || undefined);
  });
}

// --- editors -------------------------------------------------------------------------------------

const prefKey = (pkg, at) => `gizmo-studio:editor:${pkg}:${at}`;
// A block's editors: Studio's own and those its packages bring (editors only come in packages).
function editorsFor(block) {
  const list = [];
  if (block.type === 'gizmo/asset@1') list.push({ id: FILE_EDITOR, label: 'File', from: 'Studio' });
  // Only editors whose module loaded.
  for (const e of PREINSTALLED) if (e.mod && e.types.includes(block.type)) list.push({ id: e.id, label: e.label, from: 'Studio', editor: e });
  for (const src of S.sources) {
    for (const e of src.editors || []) {
      if (e.mod && e.types.includes(block.type) && !list.some((x) => x.id === e.id)) list.push({ id: e.id, label: e.label, from: src.label, editor: e });
    }
  }
  // The form is built from the block's schema: offered when there is one, or as the last resort.
  if (block.schema || !list.length) list.push({ id: FORM_EDITOR, label: 'Form', from: 'Studio, from the type’s schema' });
  return list;
}

function chosenEditor(block, main) {
  const list = editorsFor(block);
  const pref = localStorage.getItem(prefKey(idOf(inst().doc), block.at));
  if (pref && list.some((e) => e.id === pref)) return list.find((e) => e.id === pref);
  if (main) return list[0];
  // In the sidebar: an in-page editor, else the file picker or the form.
  return list.find((e) => e.editor) || list.find((e) => e.id === FILE_EDITOR) || list.find((e) => e.id === FORM_EDITOR) || list[0];
}

/** A block's menu: which editor edits it (“Edit with”, when there is a choice and `chosen` is
 * given) and where it comes from (“Get it from”: the editor's sources added later by
 * `addSources([{ label, title?, run() }])`, generating it from another block, and back). Its closed
 * label says where the block stands. Null when it offers nothing. */
function blockMenu(block, main, chosen) {
  const value = getAt(inst().doc, block.at);
  const adapted = adaptedOf(value);
  const reopen = () => (main ? openTab(block.at) : renderSide());
  const acts = new Map();
  const opt = (label, act, title) => {
    const k = `a${acts.size}`;
    acts.set(k, act);
    return h('option', { value: k, title }, label);
  };
  const editors = chosen ? editorsFor(block) : [];
  const edit = editors.length > 1
    ? h('optgroup', { label: 'Edit with' }, editors.map((e) => opt(`${e.id === chosen.id ? '✓ ' : '\u2003'}${e.label} (${e.from})`, () => {
      localStorage.setItem(prefKey(idOf(inst().doc), block.at), e.id);
      reopen();
    })))
    : null;
  const get = h('optgroup', { label: 'Get it from' });
  // The source it belongs to: generating it from another one is a switch, asked first.
  const origin = originOf(block);
  const others = (block.adaptors || []).filter((a) => origin && a.from !== origin);
  if (adapted) {
    get.append(opt('Edit a copy', () => editCopy(block, main), `Hold a copy of the current output instead; it stops following ${blockLabel(adapted.from)}, which is kept, so it can make it again`));
    if (inst().held?.[block.at]) get.append(opt('Hold the earlier one again', () => holdAgain(block, main), 'Undo generating it: go back to what this block held before'));
  } else {
    for (const a of (block.adaptors || []).filter((a) => !origin || a.from === origin)) {
      const again = origin === a.from;
      get.append(opt(`Generate from ${blockLabel(a.from)}${again ? ' again' : ''}`, () => adaptFrom(block, a, main), again ? `Back to making it from ${blockLabel(a.from)} (it replaces this copy; Hold the earlier one again undoes it)` : `${blockLabel(a.from)} makes it; it follows every change there`));
    }
  }
  for (const a of others) get.append(opt(`Switch to ${blockLabel(a.from)}…`, () => switchSource(block, a, origin, main), `It comes from ${blockLabel(origin)}; asks before making it from ${blockLabel(a.from)} instead`));
  // What this block generates: each can be kept as a plain copy (its tab comes back).
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  const made = (m?.blocks || []).filter((b) => adaptedOf(getAt(inst().doc, b.at))?.from === block.at);
  const gens = made.length ? h('optgroup', { label: 'Generates' }) : null;
  for (const b of made) {
    const plain = /svg/i.test(b.type || '') ? 'plain SVG' : 'a plain copy';
    gens.append(opt(`${blockLabel(b.at)}: keep as ${plain}`, () => editCopy(b, true), `Hold a copy of what ${blockLabel(b.at)} is now; it gets its own tab again, and ${blockLabel(block.at)} stays, so it can make it again`));
    if (inst().held?.[b.at]) gens.append(opt(`${blockLabel(b.at)}: hold the earlier one again`, () => holdAgain(b, true), `Undo generating ${blockLabel(b.at)}: back to what it held before`));
  }
  // What it made before and the user kept as a plain copy: made from it again.
  const kept = (m?.blocks || []).filter((b) => !adaptedOf(getAt(inst().doc, b.at)) && originOf(b) === block.at);
  const gens2 = gens || (kept.length ? h('optgroup', { label: 'Generates' }) : null);
  for (const b of kept) {
    const a = b.adaptors.find((x) => x.from === block.at);
    gens2.append(opt(`${blockLabel(b.at)}: generate from this again`, () => adaptFrom(b, a, false), `Back to making ${blockLabel(b.at)} from ${blockLabel(block.at)} (it replaces the copy; Hold the earlier one again undoes it)`));
  }
  const where = adapted ? `Generated from ${blockLabel(adapted.from)}` : value == null ? 'Not set' : 'Held here';
  const summary = h('option', { value: '', hidden: true }, edit ? `${chosen.label} · ${where}` : where);
  const sel = h('select', { class: 'ps-block-menu', title: 'Which editor, and where this block comes from' }, summary, edit, get, gens2);
  sel.value = '';
  const sync = () => {
    get.hidden = !get.children.length;
    sel.hidden = !edit && get.hidden && !gens2;
  };
  sync();
  sel.addEventListener('change', () => {
    const act = acts.get(sel.value);
    sel.value = '';
    act?.();
  });
  sel.addSources = (list) => {
    get.prepend(...list.map((x) => opt(x.label, () => x.run(), x.title)));
    sync();
  };
  return sel;
}

function setBlock(at, value) {
  const i = inst();
  i.doc = setAt(i.doc, at, value);
  if (at === '/trace') refreshTraceLanes(value);
  changed();
}

// ---------------------------------------------------------------------------
// The Trace tab's timeline: the held trace as lanes (read-only), above its JSON.
// ---------------------------------------------------------------------------

const SVGNS = 'http://www.w3.org/2000/svg';
const svgOf = (tag, attrs = {}) => {
  const e = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  return e;
};
const rgba = (c) => (Array.isArray(c) ? `rgba(${c.slice(0, 3).map((x) => Math.round(x * 255)).join(',')},${c[3] ?? 1})` : '#2563eb');

/** Lanes for trace `t` (one per channel): samples as a line, events as ticks, intervals as
 * bars. Returns an svg, or a note when `t` is not a trace. */
function traceLanesSvg(t) {
  if (!t || typeof t !== 'object' || !Array.isArray(t.channels)) return h('div', { class: 'ps-note' }, 'Not a trace yet: no timeline to show.');
  const W = 600, LH = 28, X0 = 110, X1 = W - 8;
  const t0 = Number(t.t_min ?? 0), t1 = Number(t.t_max ?? 1);
  const x = (v) => X0 + ((v - t0) / Math.max(1e-9, t1 - t0)) * (X1 - X0);
  const H = Math.max(1, t.channels.length) * LH + 16;
  const svg = svgOf('svg', { viewBox: `0 0 ${W} ${H}`, class: 'ps-trace-svg', role: 'img', 'aria-label': 'The trace (read-only)' });
  t.channels.forEach((c, k) => {
    const y0 = 4 + k * LH, y1 = y0 + LH - 6;
    const lane = svgOf('g', { 'data-lane': c.id ?? k });
    lane.append(svgOf('rect', { x: X0, y: y0, width: X1 - X0, height: LH - 6, fill: 'none', stroke: 'currentColor', 'stroke-opacity': 0.15 }));
    const label = svgOf('text', { x: 4, y: y0 + LH / 2, 'font-size': 11, fill: 'currentColor' });
    label.textContent = c.label || c.id || `channel ${k + 1}`;
    lane.append(label);
    const col = rgba(c.color);
    if (c.kind === 'intervals') {
      for (const [a, b] of c.spans || []) lane.append(svgOf('rect', { x: x(a), y: y0 + 3, width: Math.max(1, x(b) - x(a)), height: LH - 12, fill: col, 'fill-opacity': 0.6 }));
    } else if (c.kind === 'events') {
      for (const e of c.events || []) lane.append(svgOf('line', { x1: x(e), x2: x(e), y1: y0 + 2, y2: y1 - 2, stroke: col, 'stroke-width': 2 }));
    } else if (Array.isArray(c.samples) && Array.isArray(t.times) && c.samples.length) {
      const [lo, hi] = c.y_range || [Math.min(...c.samples), Math.max(...c.samples)];
      const y = (v) => y1 - 2 - ((v - lo) / Math.max(1e-9, hi - lo)) * (y1 - y0 - 4);
      const pts = c.samples.map((v, j) => `${x(t.times[j] ?? t0).toFixed(1)},${y(v).toFixed(1)}`).join(' ');
      lane.append(svgOf('polyline', { points: pts, fill: 'none', stroke: col, 'stroke-width': 1.5 }));
    }
    svg.append(lane);
  });
  const axis = svgOf('text', { x: X0, y: H - 2, 'font-size': 10, fill: 'currentColor', 'fill-opacity': 0.6 });
  axis.textContent = `${t0} … ${t1} ${t.time_unit || 's'}`;
  svg.append(axis);
  return svg;
}

function refreshTraceLanes(value) {
  const box = document.querySelector('.ps-trace-lanes');
  if (box) box.replaceChildren(traceLanesSvg(value));
}

/** The source `block` belongs to: what generates it, else a set source that can (it was made
 * from it and kept as a plain copy: the source stays, so it can make it again). */
function originOf(block) {
  const doc = inst().doc;
  const a = adaptedOf(getAt(doc, block.at));
  if (a) return a.from;
  return (block.adaptors || []).map((x) => x.from).find((f) => getAt(doc, f) != null) || null;
}

/** Make `block` from `a`'s source instead of `old`, the source it belongs to: asked first. `old`
 * goes unless it still makes another block (Hold the earlier one again brings it back). */
function switchSource(block, a, old, main) {
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  const still = (m?.blocks || []).filter((b) => b.at !== block.at && adaptedOf(getAt(inst().doc, b.at))?.from === old);
  const oldBlock = m?.blocks.find((b) => b.at === old);
  const drop = !still.length && oldBlock?.optional;
  const what = drop
    ? `The ${blockLabel(old)} is removed (Hold the earlier one again brings it back).`
    : `The ${blockLabel(old)} stays${still.length ? `: it still makes the ${still.map((b) => blockLabel(b.at)).join(' and ')}` : ''}.`;
  if (!confirm(`The ${blockLabel(block.at)} comes from the ${blockLabel(old)}. Make it from the ${blockLabel(a.from)} instead? ${what}`)) return;
  adaptFrom(block, a, main, drop ? old : null);
}

/** Fill `block` by adaptor `a` from now on (setting its source block first if it is unset);
 * `drop`: a source it belonged to before, removed. */
function adaptFrom(block, a, main, drop = null) {
  const i = inst();
  const src = manifestOf(idOf(i.doc), versionOf(i.doc))?.blocks.find((b) => b.at === a.from);
  // Kept so that “Hold it again” can undo this: the held value, the source if this sets it, and
  // the source it drops.
  const before = { value: getAt(i.doc, block.at) ?? null, from: a.from, source: null, dropped: null };
  if (drop) {
    before.dropped = { at: drop, value: getAt(i.doc, drop) ?? null };
    i.doc = setAt(i.doc, drop, undefined);
  }
  if (getAt(i.doc, a.from) == null && src) {
    i.doc = setAt(i.doc, a.from, startValue(src));
    before.source = JSON.stringify(getAt(i.doc, a.from));
  }
  i.held = { ...(i.held || {}), [block.at]: before };
  setBlock(block.at, { adapted: { by: a.id, from: a.from } });
  // The generated block's tab goes; its source's tab (if it has one) is where it is edited now.
  if (main) {
    const m = manifestOf(idOf(i.doc), versionOf(i.doc));
    const tabbed = panelsOf(m).some((p) => p.block === a.from && p.place === 'main') || m?.blocks.some((b) => b.at === a.from && b.place === 'main');
    openTab(tabbed ? a.from : PREVIEW);
  }
  renderSide();
}

/** Undo “Generate from…”: hold `block`'s earlier value again; a source that it set and nobody
 *  changed since is unset again. */
function holdAgain(block, main) {
  const i = inst();
  const before = i.held?.[block.at];
  if (!before) return;
  if (before.source && JSON.stringify(getAt(i.doc, before.from)) === before.source) i.doc = setAt(i.doc, before.from, undefined);
  if (before.dropped && getAt(i.doc, before.dropped.at) == null) i.doc = setAt(i.doc, before.dropped.at, before.dropped.value);
  delete i.held[block.at];
  setBlock(block.at, before.value ?? undefined);
  // The source block may sit in the sidebar (it appears or goes with this).
  if (main) openTab(block.at);
  renderSide();
}

/** Replace adapted `block` by a held copy of what its adaptor makes now. */
function editCopy(block, main) {
  const i = inst();
  const id = idOf(i.doc);
  const r = sourceOf(id, versionOf(i.doc)).resolve(id, i.doc, i.assets);
  if (!r.ok) return status(`Cannot copy ${block.at}: ${(r.issues || []).map((x) => x.message).join('; ')}`, true);
  if (i.held) delete i.held[block.at];
  setBlock(block.at, getAt(r.ok, block.at));
  // The source block may sit in the sidebar (it appears or goes with this).
  if (main) openTab(block.at);
  renderSide();
}

/** Open `block`'s chosen editor in `container` (the main pane, or a sidebar box body). */
/** A block's first value: the package's default for it, else one built from its schema. */
const startValue = (b) => structuredClone(b.default ?? initialValue(b.schema));

// --- what Studio says about blocks: labels in words, the internals behind an ⓘ ---------------------

/** A block's label, by its place in the instance document. */
function blockLabel(at) {
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  return m?.blocks.find((b) => b.at === at)?.label || at.split('/').pop() || at;
}

/** A type in words: `event-trace@1` → “Event trace”. */
function typeWords(t) {
  const w = String(t || '').replace(/@\d+$/, '').split('/').pop().replace(/[-_]+/g, ' ').trim();
  return w ? w[0].toUpperCase() + w.slice(1) : '';
}

/** An ⓘ that opens a block's details: its type, place, editor, what it is generated from. For
 * when something does not work; the rest of Studio speaks of blocks by their labels. */
function blockInfo(block, editor) {
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  const adapted = adaptedOf(getAt(inst().doc, block.at));
  const row = (k, v) => (v ? [h('dt', {}, k), h('dd', {}, h('code', {}, v))] : []);
  const pop = h('div', { class: 'ps-info-pop', popover: 'auto' },
    h('strong', {}, block.label || block.at),
    h('dl', {},
      ...row('Type', block.type),
      ...row('In the document at', block.at),
      ...row('Editor', editor ? `${editor.label} (${editor.from})` : ''),
      ...row('Generated from', adapted ? `${adapted.from} by ${adapted.by}` : ''),
      ...row('Can be generated by', (block.adaptors || []).map((a) => `${a.id} from ${a.from}`).join(', ')),
      ...row('Accepts', (block.accepts || []).join(', ')),
      ...row('Package', m ? `${m.id}@${m.version}` : '')));
  const btn = h('button', { type: 'button', class: 'ps-info', title: 'Details of this block' }, 'ⓘ');
  btn.addEventListener('click', () => {
    const r = btn.getBoundingClientRect();
    pop.style.left = `${Math.max(8, Math.min(r.left, innerWidth - 360))}px`;
    pop.style.top = `${r.bottom + 4}px`;
    pop.togglePopover();
  });
  return h('span', { class: 'ps-info-wrap' }, btn, pop);
}

/** In words, how `block` relates to the blocks it makes or that made it, with the switch to the
 * other way: “Makes the Trace: it follows every change here. [Edit the Trace by hand]”, or “A copy
 * edited by hand: it no longer follows the Network. [Make it from the Network again]”. */
function whereFrom(block, main) {
  const m = manifestOf(idOf(inst().doc), versionOf(inst().doc));
  const doc = inst().doc;
  const made = (m?.blocks || []).filter((b) => adaptedOf(getAt(doc, b.at))?.from === block.at);
  const btn = (label, title, fn) => h('button', { type: 'button', class: 'ps-link', title, onclick: fn }, label);
  const list = (bs) => bs.map((b) => `the ${blockLabel(b.at)}`).join(' and ');
  if (made.length) {
    return h('span', { class: 'ps-where' },
      `Makes ${list(made)}: ${made.length > 1 ? 'they follow' : 'it follows'} every change here. `,
      ...made.flatMap((b, i) => [...(i ? [' · '] : []), btn(`Edit the ${blockLabel(b.at)} by hand`, `A copy of the ${blockLabel(b.at)} as it is now, in its own tab; it stops following the ${blockLabel(block.at)}, which stays, so it can make it again`, () => editCopy(b, true))]));
  }
  const origin = originOf(block);
  const a = origin && !adaptedOf(getAt(doc, block.at)) && (block.adaptors || []).find((x) => x.from === origin);
  if (a) {
    return h('span', { class: 'ps-where' },
      `A copy edited by hand: it no longer follows the ${blockLabel(origin)}. `,
      btn(`Make it from the ${blockLabel(origin)} again`, `The ${blockLabel(origin)} makes it again (replacing this copy; Hold the earlier one again undoes it)`, () => adaptFrom(block, a, main)));
  }
  return null;
}

function openBlock(container, block, { main }) {
  const i = inst();
  const value = getAt(i.doc, block.at);
  const chosen = chosenEditor(block, main);
  const head = h('div', { class: 'ps-editor-head' }, blockInfo(block, chosen), blockMenu(block, main, chosen), ...(main ? [whereFrom(block, main)].filter(Boolean) : []));
  const body = h('div', { class: 'ps-editor-body' });
  container.replaceChildren(...(main ? [head, body] : [body]));
  const menu = head.querySelector('select');
  const boxHead = main ? null : container.parentElement.querySelector('header');
  if (boxHead && menu) boxHead.append(menu);
  if (boxHead && !boxHead.querySelector('.ps-info-wrap')) boxHead.append(head.querySelector('.ps-info-wrap'));
  const ed = { block, close() {} };
  const adapted = adaptedOf(value);
  // A held trace shows as lanes above its JSON (read-only; the trace editor starts here).
  if (main && block.at === '/trace' && !adapted && value != null) {
    container.insertBefore(h('div', { class: 'ps-trace-lanes', title: 'The trace as the timeline will show it (read-only)' }, traceLanesSvg(value)), body);
  }
  if (adapted) {
    body.append(h('div', { class: 'ps-note' },
      `Generated from ${blockLabel(adapted.from)}: edit that instead, or pick “Edit a copy” in the menu above.`));
  } else if (chosen.id === FILE_EDITOR) {
    // A file field is where files are added, set or not ('(none)' unsets it).
    Object.assign(ed, fileEditor(body, block, value));
  } else if (value == null && block.optional) {
    // (An adaptor's settings: unset, its defaults apply.)
    body.append(h('div', { class: 'ps-note' }, block.settings_of ? 'Not set: the defaults apply. ' : 'Not set. ',
      h('button', { type: 'button', onclick: () => { setBlock(block.at, startValue(block)); main ? openTab(block.at) : renderSide(); } }, block.settings_of ? 'Change them' : 'Set it')));
  } else if (chosen.id === FORM_EDITOR) {
    const form = schemaForm(block.schema, value ?? undefined, { onChange: (v) => setBlock(block.at, v) });
    // An optional block can go back to unset (the package's defaults).
    if (block.optional) {
      body.append(h('div', { class: 'ps-unset' }, h('button', {
        type: 'button',
        title: 'Leave this block unset: the gizmo’s defaults apply',
        onclick: () => {
          setBlock(block.at, undefined);
          main ? openTab(block.at) : renderSide();
        },
      }, 'Unset')));
    }
    body.append(form.el);
    ed.form = form;
  } else {
    // An in-page editor's views are panels (panelsOf); a block only lands here without one.
    body.append(h('div', { class: 'ps-note' }, `The ${chosen.label} editor shows this block in its own panels.`));
  }
  if (main) current = ed;
  return ed;
}

/** Delete file `path` from the instance. */
function deleteAsset(path) {
  const i = inst();
  if (!i?.assets.has(path)) return;
  i.assets.delete(path);
  status(`Deleted ${path}`);
  renderSide();
  changed();
}

/** A `gizmo/asset@1` block: pick one of the instance's files (of an accepted format), or add one. */
function fileEditor(body, block, value) {
  const i = inst();
  const accepts = block.accepts || [];
  const sel = h('select', {}, h('option', { value: '' }, '(none)'), [...i.assets.keys()].map((p) => h('option', { value: p }, p)));
  sel.value = value?.asset || '';
  const fmt = h('select', { title: 'The file’s format' }, (accepts.length ? accepts : [value?.type || '']).map((t) => h('option', { value: t }, typeWords(t) || '(any)')));
  if (accepts.length <= 1) fmt.hidden = true;
  if (value?.type) fmt.value = value.type;
  const put = () => setBlock(block.at, sel.value ? { asset: sel.value, ...(fmt.value ? { type: fmt.value } : {}) } : undefined);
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
    h('div', { class: 'ps-row' },
      h('button', { type: 'button', onclick: () => input.click() }, 'Add a file…'), input,
      value?.asset && i.assets.has(value.asset)
        ? h('button', { type: 'button', title: 'Delete this file from the instance and leave this field unset', onclick: () => {
          if (!confirm(`Delete ${value.asset} from this instance?`)) return;
          setBlock(block.at, undefined);
          deleteAsset(value.asset);
        } }, 'Delete file')
        : null),
    accepts.length ? h('div', { class: 'ps-hint' }, `Takes: ${accepts.map(typeWords).join(', ')}.`) : null,
    issuesBox));
  const setIssues = (list) => issuesBox.replaceChildren(...list.map((x) => h('div', { class: `pf-issue pf-${x.severity}` }, x.message)));
  return { fileIssues: setIssues, setIssues };
}

// --- in-page editors ----------------------------------------------------------------------------
//
// An editor that is a module (docs/packages.md) edits one block in a session, whose views Studio
// mounts as panels: tabs in the main pane and boxes in the sidebar. The package places them
// (`manifest.panels`); for a block it left to Studio whose chosen editor is a module, every view
// goes where the view itself asks (`views[].place`).

// An editor is code running in Studio's page: it loads from Studio's own origin, or from an
// origin the user allowed once (remembered in this browser).
const ORIGINS_KEY = 'gizmo-studio:editor-origins';
function editorOriginAllowed(url) {
  const origin = new URL(url, location.href).origin;
  if (origin === location.origin) return true;
  let allowed = [];
  try {
    allowed = JSON.parse(localStorage.getItem(ORIGINS_KEY) || '[]');
  } catch {}
  if (allowed.includes(origin)) return true;
  if (!confirm(`A package wants to run its editors from ${origin} in this page. Allow editors from ${origin}?`)) return false;
  localStorage.setItem(ORIGINS_KEY, JSON.stringify([...allowed, origin]));
  return true;
}

async function loadEditorModules(src) {
  for (const e of src.editors || []) {
    if (!e.moduleUrl) continue;
    if (!editorOriginAllowed(e.moduleUrl)) {
      status(`${src.label}: the ${e.label} editor was not loaded (its origin is not allowed)`, true);
      continue;
    }
    try {
      e.mod = await import(e.moduleUrl);
    } catch (err) {
      status(`${src.label}: the ${e.label} editor did not load (${err.message || err})`, true);
    }
  }
}

const moduleEditor = (id) => [STUDIO_EDITOR, ...PREINSTALLED, ...S.sources.flatMap((s) => s.editors || [])].find((e) => e.id === id && e.mod);

function panelsOf(m) {
  if (!m || !inst()) return [];
  const viewOf = (editor, view) => moduleEditor(editor)?.mod.views.find((v) => v.id === view);
  const placed = (m.panels || []).filter((p) => moduleEditor(p.editor));
  // Studio's own views: where they ask to go, unless the package placed (or hid) them.
  for (const v of STUDIO_EDITOR.mod.views) {
    if (!placed.some((p) => p.editor === 'studio' && p.view === v.id)) placed.push({ editor: 'studio', view: v.id, block: '', place: v.place });
  }
  const out = placed.filter((p) => p.place !== 'hidden').map((p) => ({ ...p, label: p.label || viewOf(p.editor, p.view)?.label || p.view }));
  const panelled = new Set((m.panels || []).map((p) => p.block));
  for (const b of m.blocks) {
    if (b.place === 'hidden' || panelled.has(b.at) || adaptedOf(getAt(inst().doc, b.at)) || dormant(m, b)) continue;
    const e = chosenEditor(b, b.place === 'main').editor;
    if (!e?.mod) continue;
    for (const v of e.mod.views) {
      const place = v.place === 'main' ? 'main' : 'sidebar';
      out.push({ editor: e.id, view: v.id, block: b.at, place, label: place === 'main' ? b.label : v.label });
    }
  }
  return out
    .map((p) => {
      const v = viewOf(p.editor, p.view) || {};
      return { ...p, rank: v.rank || 0, with: v.with, key: `panel:${p.editor}:${p.view}:${p.block}` };
    })
    .sort((a, b) => a.rank - b.rank);
}

const sessions = new Map(); // `${editor}\n${block}` → Promise<session>

function sessionFor(p) {
  const k = `${p.editor}\n${p.block}`;
  if (!sessions.has(k)) {
    const e = moduleEditor(p.editor);
    sessions.set(k, Promise.resolve().then(() => e.mod.open({
      value: getAt(inst().doc, p.block) ?? null,
      at: p.block,
      onChange: (v) => setBlock(p.block, v),
      wasm: e.wasm,
      // The instance's actions and generated files, as of the last update.
      context: () => ({ interface: S.iface, generated: S.generated }),
      // The package's drawing `name` of `value` (SVG): the same Rust its views draw with.
      draw: (name, value) => {
        const d = inst().doc;
        return sourceOf(idOf(d), versionOf(d)).draw(idOf(d), name, value);
      },
      show: (view, on) => {
        shown.set(`panel:${p.editor}:${view}:${p.block}`, !!on);
        showSidePanels();
      },
    })));
  }
  return sessions.get(k);
}

function closeSessions() {
  for (const s of sessions.values()) s.then((x) => x.close(), () => {});
  sessions.clear();
  shown.clear();
}

// Which sidebar panels show: an editor's panels only while its main panel is the open tab (an
// editor without one: whatever the tab), and only those the editor itself wants now (`show`).
const shown = new Map(); // panel key → false when its editor hides it

function showSidePanels() {
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const mains = panelsOf(m).filter((p) => p.place === 'main');
  const open = mains.find((p) => p.key === S.tab);
  const same = (a, b) => a && b && a.editor === b.editor && a.block === b.block;
  for (const { p, box } of sideBoxes) {
    const hasMain = mains.some((q) => same(q, p));
    // A view `with: 'preview'` belongs to the Preview tab (the figure's controls).
    const away = p.with === 'preview' ? S.tab !== PREVIEW : hasMain && !same(open, p);
    box.hidden = away || shown.get(p.key) === false;
  }
  // Nothing to show in the sidebar: the main pane takes the whole width.
  const side = $('side');
  document.querySelector('.ps-body').classList.toggle('ps-no-side', ![...side.children].some((b) => !b.hidden));
}

/** Mounts panel `p` in `el`; returns what unmounts it. */
function mountPanel(el, p) {
  let unmount = null;
  let gone = false;
  el.replaceChildren(h('div', { class: 'ps-note' }, 'Loading…'));
  sessionFor(p).then(
    (s) => {
      if (gone) return;
      el.replaceChildren();
      unmount = s.mount(p.view, el);
    },
    (e) => el.replaceChildren(h('div', { class: 'ps-note' }, `The ${p.editor} editor failed: ${e.message || e}`))
  );
  return () => {
    gone = true;
    unmount?.();
  };
}

// --- Studio's own views ------------------------------------------------------------------------
//
// Preview is a view of a built-in editor (`studio`) over the whole instance (block ``), so it is
// a panel like any editor's: placed by the same rules (`rank` 1: after the package's tabs), and a
// package may move or hide it (`Panel::studio("preview")`). The instance's name and removal are on
// its chip, the caption under the preview, files in the file fields that use them, problems in
// the status line.

const STUDIO_EDITOR = {
  id: 'studio',
  label: 'Studio',
  types: [],
  mod: {
    types: [],
    views: [
      { id: 'preview', label: 'Preview', place: 'main', rank: 1 },
    ],
    open() {
      const mounted = new Map(); // view → element
      const draw = (view, el) => {
        const i = inst();
        if (!i) return el.replaceChildren();
        if (view === 'preview') renderPreview(el);
      };
      return {
        mount(view, el) {
          mounted.set(view, el);
          draw(view, el);
          return () => {
            mounted.delete(view);
            if (view === 'preview') unmountGizmos(el);
            el.replaceChildren();
          };
        },
        // The instance changed: the preview regenerates.
        update() {
          if (mounted.has('preview')) renderPreview(mounted.get('preview'));
        },
        close() {
          mounted.clear();
        },
      };
    },
  },
};

// --- sidebar -----------------------------------------------------------------------------------

const sideForms = new Map(); // block pointer → { setIssues, box }
const sidePanels = []; // unmounts the sidebar's panels
let sideBoxes = []; // { p, box }: the sidebar's panels, for showSidePanels

function box(title, ...body) {
  return h('section', { class: 'ps-box' }, h('header', {}, title), h('div', { class: 'ps-box-body' }, ...body));
}

function renderSide() {
  for (const f of sideForms.values()) f.close?.();
  sideForms.clear();
  while (sidePanels.length) sidePanels.pop()();
  sideBoxes = [];
  const side = $('side');
  const i = inst();
  if (!i) return side.replaceChildren(box('Start', h('p', { class: 'ps-hint' }, 'Create an instance with “+ New instance”, or import a .tar.')));
  const id = idOf(i.doc);
  const m = manifestOf(id, versionOf(i.doc));
  const boxes = [];
  const panels = panelsOf(m);
  const panelled = new Set(panels.map((p) => p.block));
  const sidePanel = (p) => {
    const el = h('div', { class: 'ps-panel' });
    const b = h('section', { class: 'ps-box ps-panel-box', title: p.label }, el);
    boxes.push(b);
    sideBoxes.push({ p, box: b });
    sidePanels.push(mountPanel(el, p));
  };
  // Panels ranked first, sidebar blocks' forms, then the panels ranked last.
  const sides = panels.filter((x) => x.place === 'sidebar');
  sides.filter((p) => p.rank <= 0).forEach(sidePanel);
  for (const block of (m?.blocks || []).filter((b) => b.place === 'sidebar' && !panelled.has(b.at) && !dormant(m, b))) {
    const b = h('section', { class: 'ps-box' }, h('header', {}, block.label), h('div', { class: 'ps-box-body' }));
    boxes.push(b);
    const ed = openBlock(b.querySelector('.ps-box-body'), block, { main: false });
    sideForms.set(block.at, {
      box: b,
      setIssues: (l) => (ed.form?.setIssues(l), ed.setIssues?.(l)),
      close: () => ed.close?.(),
    });
  }
  sides.filter((p) => p.rank > 0).forEach(sidePanel);
  side.replaceChildren(...boxes);
  showSidePanels();
  refreshIssues();
}

// The status line counts the problems; clicking it lists them (click one to go to its tab).
const problemsPop = h('div', { class: 'ps-problems-pop', hidden: true }, h('div', { class: 'ps-problems' }));
document.body.append(problemsPop);
$('status').addEventListener('click', (e) => {
  if (!S.issues.length) return;
  e.stopPropagation();
  problemsPop.hidden = !problemsPop.hidden;
});
document.addEventListener('click', (e) => {
  if (!problemsPop.contains(e.target)) problemsPop.hidden = true;
});

function renderProblems(routed) {
  const body = problemsPop.querySelector('.ps-problems');
  if (!body) return;
  const m = manifestOf(idOf(inst()?.doc), versionOf(inst()?.doc));
  const label = (at) => m?.blocks.find((b) => b.at === at)?.label || at;
  const rows = [];
  for (const [at, list] of routed) {
    for (const x of list) {
      const go = () => {
        const b = m?.blocks.find((bb) => bb.at === at);
        const panel = panelsOf(m).find((p) => p.block === at && p.place === 'main');
        problemsPop.hidden = true;
        if (panel) openTab(panel.key);
        else if (b?.place === 'main') openTab(at);
      };
      // An unused file: delete it from the instance.
      const del = x.asset
        ? h('button', { type: 'button', class: 'ps-problem-act', title: `Delete ${x.asset} from this instance`, onclick: (e) => {
          e.stopPropagation();
          deleteAsset(x.asset);
        } }, 'Delete')
        : null;
      rows.push(h('div', { class: `ps-problem ${x.severity}`, onclick: go, title: x.at }, `${at ? label(at) + ': ' : ''}${x.message}`, del));
    }
  }
  body.replaceChildren(...(rows.length ? rows : [h('span', { class: 'ps-hint' }, 'None.')]));
}

// --- instances ---------------------------------------------------------------------------------

function renderInstanceBar() {
  $('instances').replaceChildren(
    ...S.instances.map((x, n) => instanceChip(x, n)),
    h('button', { type: 'button', title: 'A new instance, of any gizmo', onclick: () => newInstanceDialog() }, '+ New instance')
  );
  // The open one in view (the bar scrolls sideways).
  $('instances').querySelector('.on')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

// An instance's chip: its name and its gizmo. Click selects it; on the selected one, double-click
// renames it, its gizmo changes it (“Change type”) and × removes it.
function instanceChip(x, n) {
  const on = n === S.active;
  const id = idOf(x.doc);
  const type = h('span', { class: 'ps-chip-type', title: on ? 'Change this instance’s gizmo…' : '' }, manifestOf(id)?.label || id || '?');
  const chip = h('button', { type: 'button', class: `${on ? 'on' : ''} ${x.bad ? 'bad' : ''}`, title: on ? 'Double-click to rename' : '', onclick: () => on || selectInstance(n) }, x.slug, type);
  if (!on) return chip;
  type.addEventListener('click', (e) => {
    e.stopPropagation();
    changeTypeDialog(x);
  });
  const del = h('span', { class: 'ps-chip-x', title: WS ? 'Remove this instance (its folder goes to the Trash)' : 'Remove this instance' }, '×');
  del.addEventListener('click', (e) => {
    e.stopPropagation();
    removeInstance(x).catch((err) => status(`${x.slug} not removed: ${err.message || err}`, true));
  });
  chip.append(del);
  chip.addEventListener('dblclick', () => {
    if (WS) return status(`${x.slug} is a folder in ${WS.root}/instances: rename it there.`, true);
    const input = h('input', { class: 'ps-chip-edit', value: x.slug, size: Math.max(6, x.slug.length) });
    const done = (keep) => {
      const s = input.value.trim();
      if (keep && /^[a-z0-9][a-z0-9-]*$/.test(s) && !S.instances.some((y) => y !== x && y.slug === s)) {
        x.slug = s;
        scheduleSave();
      } else if (keep && s !== x.slug) status('An instance name is lowercase letters, digits and dashes, and unique.', true);
      renderInstanceBar();
    };
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') input.blur();
      if (e.key === 'Escape') {
        input.value = x.slug;
        input.blur();
      }
    });
    input.addEventListener('blur', () => done(true));
    chip.replaceWith(input);
    input.focus();
    input.select();
  });
  return chip;
}

/** Remove instance `x` (on a folder: its folder goes to the system Trash). */
async function removeInstance(x) {
  if (!confirm(WS ? `Remove “${x.slug}”? Its folder goes to the Trash.` : `Remove “${x.slug}”?`)) return;
  let where = '';
  if (WS && x.wsVersion != null) where = (await removeFromWorkspace(x.slug)).trash;
  const k = S.instances.indexOf(x);
  if (k >= 0) S.instances.splice(k, 1);
  if (k >= 0 && k <= S.active) S.active = Math.max(0, S.active - 1);
  await selectInstance(S.active);
  status(where ? `Removed ${x.slug}: its folder is in ${where}` : `Removed ${x.slug}`);
}

async function selectInstance(n) {
  S.active = Math.max(0, Math.min(n, S.instances.length - 1));
  closeEditor();
  closeSessions();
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

/** `doc` with every required block it leaves out at its start value (the block's default). */
function withStartValues(m, doc) {
  let full = doc;
  for (const b of m.blocks) {
    if (!b.optional && (b.schema || b.default != null) && getAt(full, b.at) == null) full = setAt(full, b.at, startValue(b));
  }
  return full;
}

/** The blocks a generator can start from: optional sources with a start value, and what each
 * makes (`[{ at, label, makes: [{ at, label, adaptor }] }]`). */
function generatorsOf(m) {
  const out = new Map();
  for (const b of m.blocks) {
    for (const a of b.adaptors || []) {
      const src = m.blocks.find((x) => x.at === a.from);
      if (!src?.optional || src.default == null) continue;
      if (!out.has(src.at)) out.set(src.at, { at: src.at, label: src.label || src.at, makes: [] });
      out.get(src.at).makes.push({ at: b.at, label: b.label || b.at, adaptor: a });
    }
  }
  return [...out.values()];
}

/** A new instance: empty (the blocks' start values), one of the package's examples (`ex:<id>`),
 * or generated from a source (`from:<block>`: the source at its start value, every block it can
 * make made from it). */
function newInstance(m, slug, start = '') {
  let doc = null;
  if (start.startsWith('ex:')) doc = sourceOf(m.id, m.version)?.example(m.id, start.slice(3));
  doc ||= withStartValues(m, { gizmo: `${m.id}@${m.version}` });
  if (start.startsWith('from:')) {
    const g = generatorsOf(m).find((x) => x.at === start.slice(5));
    if (g) {
      doc = setAt(doc, g.at, startValue(m.blocks.find((b) => b.at === g.at)));
      for (const x of g.makes) doc = setAt(doc, x.at, { adapted: { by: x.adaptor.id, from: g.at } });
    }
  }
  return { slug: uniqueSlug(slug), doc, assets: new Map() };
}

/** Every gizmo this Studio has (each id once). */
function allGizmos() {
  const seen = new Set();
  return S.sources.flatMap((src) => src.manifests).filter((m) => !seen.has(m.id) && seen.add(m.id));
}

/** “+ New instance”: of gizmo `id` (default: the open instance's), empty or from an example. */
function newInstanceDialog(id = idOf(inst()?.doc)) {
  const all = allGizmos();
  if (!all.length) return openGizmoDialog();
  const sel = $('newType');
  sel.replaceChildren(...all.map((m) => h('option', { value: m.id }, m.label)));
  sel.value = manifestOf(id) ? id : all[0].id;
  const start = $('newStart');
  // The name follows the choice until it is typed.
  let named = '';
  const name = (s) => {
    if ($('newSlug').value === named) $('newSlug').value = named = uniqueSlug(s);
  };
  const pick = () => {
    const m = manifestOf(sel.value);
    $('newTypeDesc').textContent = m.description || '';
    const gens = generatorsOf(m);
    const makes = (g) => g.makes.map((x) => x.label).join(' and ');
    start.replaceChildren(
      h('option', { value: '' }, 'Empty'),
      ...(m.examples?.length ? [h('optgroup', { label: 'Examples' }, m.examples.map((e) => h('option', { value: `ex:${e.id}` }, e.label)))] : []),
      ...(gens.length ? [h('optgroup', { label: 'Generated from' }, gens.map((g) => h('option', { value: `from:${g.at}`, title: `Its ${makes(g)} made from a ${g.label}, starting from its example` }, `A ${g.label} (makes the ${makes(g)})`)))] : [])
    );
    name(m.id.split('-').pop());
  };
  start.onchange = () => {
    const v = start.value;
    name(v.startsWith('ex:') ? v.slice(3) : v.startsWith('from:') ? v.split('/').pop() : manifestOf(sel.value).id.split('-').pop());
  };
  sel.onchange = pick;
  $('newSlug').value = '';
  pick();
  $('newDialog').onclose = () => {
    if ($('newDialog').returnValue !== 'ok') return;
    const m = manifestOf(sel.value);
    const how = start.value;
    S.instances.push(newInstance(m, $('newSlug').value.trim() || m.id, how));
    // An example opens on its preview; one made from a source on that source; an empty one on
    // the first thing to fill in.
    const from = how.startsWith('from:') && how.slice(5);
    S.tab = how.startsWith('ex:') ? PREVIEW : from || m.blocks.find((b) => b.place === 'main' && !b.optional)?.at || PREVIEW;
    selectInstance(S.instances.length - 1);
  };
  $('newDialog').showModal();
}

/** What changing `doc` from gizmo `from` to gizmo `to` keeps: a block `to` has at the same place
 * with the same type keeps its value (a generated one: if `to` can generate it the same way);
 * the rest is dropped. Returns the new document and the labels kept and dropped. */
function changedType(doc, from, to) {
  let out = { gizmo: `${to.id}@${to.version}` };
  // What no block holds (the caption Studio keeps) stays as it is.
  const inBlocks = new Set((from?.blocks || []).map((b) => b.at.split('/')[1]));
  for (const [k, v] of Object.entries(doc)) if (k !== 'gizmo' && !inBlocks.has(k)) out[k] = structuredClone(v);
  const kept = [];
  const dropped = [];
  for (const b of from?.blocks || []) {
    const v = getAt(doc, b.at);
    if (v == null) continue;
    const t = to.blocks.find((y) => y.at === b.at && y.type === b.type);
    const a = adaptedOf(v);
    const ok = t && (!a || (t.adaptors || []).some((z) => z.id === a.by && z.from === a.from));
    if (ok) {
      out = setAt(out, b.at, structuredClone(v));
      kept.push(b.label || b.at);
    } else dropped.push(b.label || b.at);
  }
  return { doc: withStartValues(to, out), kept, dropped };
}

/** “Change type”: instance `x` becomes an instance of another gizmo, keeping what both share. */
function changeTypeDialog(x) {
  const fromId = idOf(x.doc);
  const from = manifestOf(fromId, versionOf(x.doc));
  const all = allGizmos().filter((m) => m.id !== fromId);
  if (!all.length) return status('This Studio has no other gizmo to change to.', true);
  $('typeSlug').textContent = x.slug;
  const sel = $('typeSelect');
  sel.replaceChildren(...all.map((m) => h('option', { value: m.id }, m.label)));
  let res = null;
  const pick = () => {
    res = changedType(x.doc, from, manifestOf(sel.value));
    $('typeKeeps').textContent = res.kept.length ? `Keeps: ${res.kept.join(', ')}.` : 'Keeps nothing: it starts as a new one.';
    $('typeDrops').textContent = res.dropped.length ? `Drops: ${res.dropped.join(', ')}.` : '';
  };
  sel.onchange = pick;
  pick();
  $('typeDialog').onclose = () => {
    if ($('typeDialog').returnValue !== 'ok' || !res) return;
    x.doc = res.doc;
    x.held = {};
    S.tab = PREVIEW;
    status(`${x.slug} is a ${manifestOf(sel.value).label} now`);
    selectInstance(S.instances.indexOf(x));
  };
  $('typeDialog').showModal();
}

// --- the gizmo ---------------------------------------------------------------------------------
//
// Studio works on one gizmo (package) at a time, with any number of its instances. Each gizmo's
// instances are kept apart (IndexedDB, `gizmo:<id>`), so switching loses nothing.

/** Add instances `add` ({ slug, doc, assets }) and show the first. */
async function addInstances(add) {
  for (const x of add) S.instances.push({ ...x, slug: uniqueSlug(x.slug) });
  S.tab = PREVIEW;
  await selectInstance(S.instances.length - add.length);
}

async function openGizmoDialog() {
  await renderPackageList();
  $('packagesDialog').showModal();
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
  const full = withStartValues(m, doc);
  const assets = new Map(Object.entries(msg.assets || {}).map(([k, v]) => [k, v instanceof Uint8Array ? v : new Uint8Array(v)]));
  const slug = String(msg.slug || m.id).replace(/[^A-Za-z0-9_-]+/g, '-') || m.id;
  status(`Opened ${slug} (${m.label})`);
  return addInstances([{ slug, doc: full, assets }]);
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

// The gizmo menu: every gizmo Studio has, with what it is (`description`), how many instances it
// has here, and Open / New instance… (the one place to start something).
async function renderPackageList() {
  const counts = new Map();
  for (const x of S.instances) counts.set(idOf(x.doc), (counts.get(idOf(x.doc)) || 0) + 1);
  const go = (m) => {
    $('packagesDialog').close();
    newInstanceDialog(m.id);
  };
  $('packageList').replaceChildren(
    ...S.sources.flatMap((src) => src.manifests.map((m) => {
      const n = counts.get(m.id) || 0;
      return h('div', { class: 'ps-gizmo-card' },
        h('div', { class: 'ps-gizmo-text' },
          h('strong', {}, m.label),
          m.description ? h('div', { class: 'ps-gizmo-desc' }, m.description) : null,
          h('div', { class: 'ps-dim' }, `${n ? `${n} instance${n === 1 ? '' : 's'}` : 'no instances yet'} · ${m.id}@${m.version} · ${src.label}`)),
        h('div', { class: 'ps-gizmo-acts' },
          h('button', { type: 'button', class: n ? '' : 'primary', title: 'Starts empty, or from the gizmo’s example', onclick: () => go(m) }, 'New instance…')));
    }))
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

$('btnGizmo').addEventListener('click', openGizmoDialog);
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

/** The module a bundle ships for `src`'s packages: Studio's own packages go out without their
 * editors, one module per gizmo (`exportUrl`, from the Studio's build); others as they were loaded. */
async function moduleFiles(src, id) {
  if (src.origin === 'upload') return [src.files.js, src.files.wasm];
  const jsUrl = src.exportUrl ? src.exportUrl(id) : src.key;
  const wasmUrl = jsUrl.replace(/\.js$/, '_bg.wasm');
  const [js, wasm] = await Promise.all([jsUrl, wasmUrl].map(async (u) => {
    const r = await fetch(u);
    if (!r.ok) throw new Error(`${u}: HTTP ${r.status}${src.exportUrl ? ' (the Studio\'s build makes it)' : ''}`);
    return new Uint8Array(await r.arrayBuffer());
  }));
  return [{ name: jsUrl.split('/').pop(), data: js }, { name: wasmUrl.split('/').pop(), data: wasm }];
}

// A bundle of the gizmo Studio is working on (the layout of `gizmo bundle`):
//   instances/<slug>/{instance.json, assets/…, generated/…}   one per instance
//   modules/<name>/{<name>.js, <name>_bg.wasm}               the package module, once
//   packages/<id>/package.js                                  points to it (gizmo-host.js loads it)
//   gizmo-host.js, gizmo.css, index.html                      a page with every instance
async function exportTar() {
  const entries = [];
  const skipped = [];
  const modules = new Map(); // gizmo id → its module's folder name
  for (const x of S.instances) {
    const id = idOf(x.doc);
    const src = sourceOf(id, versionOf(x.doc));
    if (!src) {
      skipped.push(x.slug);
      continue;
    }
    const dir = `instances/${x.slug}`;
    entries.push({ name: `${dir}/instance.json`, data: JSON.stringify(x.doc, null, 2) + '\n' });
    const used = assetPathsOf(x.doc);
    for (const [p, b] of x.assets) if (used.has(p)) entries.push({ name: `${dir}/${p}`, data: b });
    const g = src.generate(id, x.doc, x.assets);
    if (g?.ok) for (const [p, b] of g.ok) entries.push({ name: `${dir}/generated/${p}`, data: b });
    else skipped.push(x.slug);
    if (modules.has(id)) continue;
    const files = await moduleFiles(src, id);
    const name = files[0].name.replace(/\.js$/, '');
    if (![...modules.values()].includes(name)) for (const f of files) entries.push({ name: `modules/${name}/${f.name}`, data: f.data });
    modules.set(id, name);
    const js = `../../modules/${name}/${files[0].name}`;
    entries.push({ name: `packages/${id}/package.js`, data: `export * from '${js}';\nexport { default } from '${js}';\n` });
  }
  if (!modules.size) throw new Error('no instance to export');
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
  const file = `${(WS?.root || '').split('/').filter(Boolean).pop() || 'gizmos'}.tar`;
  const a = h('a', { href: URL.createObjectURL(blob), download: file });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  status(skipped.length ? `Exported; not generated (fix their problems first): ${skipped.join(', ')}` : `Exported ${file}: ${S.instances.length} instance(s).`, skipped.length > 0);
}

async function importTar(name, buf) {
  const files = parseTar(buf);
  // A package's wasm-pack folder (no bundle around it).
  const isBundle = [...files.keys()].some((p) => /(^|\/)instances\//.test(p));
  if (!isBundle) {
    await addUpload(name.replace(/\.tar$/, ''), files);
    return renderInstanceBar();
  }
  // A bundle's packages this Studio does not have yet: `packages/<id>/package.js` points to its
  // module in `modules/<name>/`.
  for (const [p, b] of files) {
    const m = /^(.*\/)?packages\/([^/]+)\/package\.js$/.exec(p);
    if (!m || manifestOf(m[2])) continue;
    const mod = /modules\/([^/]+)\//.exec(dec.decode(b));
    if (!mod) continue;
    const dir = `${m[1] || ''}modules/${mod[1]}/`;
    await addUpload(m[2], new Map([...files].filter(([q]) => q.startsWith(dir))));
  }
  // Its instances, of any gizmo.
  const add = [];
  for (const [p, b] of files) {
    const m = /^(?:.*\/)?instances\/([^/]+)\/instance\.json$/.exec(p);
    if (!m) continue;
    const dir = p.slice(0, -'instance.json'.length);
    const assets = new Map();
    for (const [q, c] of files) if (q.startsWith(`${dir}assets/`)) assets.set(q.slice(dir.length), c);
    add.push({ slug: m[1], doc: JSON.parse(dec.decode(b)), assets });
  }
  if (!add.length) return status(`${name}: no instances in it`, true);
  status(`${name}: ${add.length} instance(s)`);
  await addInstances(add);
}

$('btnExport').addEventListener('click', () => exportTar().catch((e) => status(`Export failed: ${e.message || e}`, true)));
$('btnImport').addEventListener('click', () => $('importFile').click());
$('importFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  e.target.value = '';
  if (f) await importTar(f.name, await f.arrayBuffer()).catch((err) => status(`${f.name}: ${err.message || err}`, true));
});

// --- session (IndexedDB) -----------------------------------------------------------------------

// `?store=<name>` keeps a separate session (a smoke test runs Studio on a throwaway one).
const STORE = new URLSearchParams(location.search).get('store');
const DB = { name: `gizmo-package-studio${STORE ? `:${STORE}` : ''}`, store: 'session', key: 'current' };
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
const toSaved = (x) => ({ slug: x.slug, doc: x.doc, assets: [...x.assets], held: x.held || {} });
const fromSaved = (x) => ({ slug: x.slug, doc: x.doc, assets: new Map(x.assets), held: x.held || {} });

let saveTimer = 0;
function scheduleSave() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => saveNow().catch((e) => console.warn('[studio] save failed', e)), 500);
}

// `current`: the packages added to this Studio; `instances`: the instances (in a browser session).
function saveNow() {
  clearTimeout(saveTimer);
  const current = { version: 3, urls: S.urls, uploads: S.uploads };
  const mine = { instances: S.instances.map(toSaved), active: S.active, tab: S.tab };
  if (WS) sendChanged(S.instances).catch((e) => status(`Not saved to ${WS.root}: ${e.message || e}`, true));
  return idb('readwrite', (st) => {
    st.put(current, DB.key);
    if (!WS) st.put(mine, 'instances');
  });
}

/** Instances changed outside the page (an agent's tools, `gizmo mcp`, the folders): take them in,
 * and drop those removed there. */
async function fromElsewhere(list, gone = []) {
  const open = inst();
  let shown = false;
  for (const x of list) {
    const have = S.instances.find((y) => y.slug === x.slug);
    if (have) Object.assign(have, x);
    else S.instances.push(x);
    shown ||= (have || x) === open;
  }
  for (const slug of gone) {
    const k = S.instances.findIndex((y) => y.slug === slug);
    if (k >= 0) S.instances.splice(k, 1);
  }
  const k = S.instances.indexOf(open);
  if (k < 0) return selectInstance(Math.min(S.active, S.instances.length - 1));
  S.active = k;
  renderInstanceBar();
  if (shown) {
    closeEditor();
    closeSessions();
    renderSide();
    await update();
    openTab(S.tab);
  }
}

/** The saved session: its packages, and (in a browser session) its instances. */
async function restore() {
  const data = await idb('readonly', (st) => st.get(DB.key)).catch(() => null);
  for (const u of data?.uploads || []) await addUpload(u.name, new Map(u.files));
  for (const u of data?.urls || []) {
    const src = await addSource(() => urlPackages(u), u);
    if (src) S.urls.push(src.key);
  }
  let rec = await idb('readonly', (st) => st.get('instances')).catch(() => null);
  if (!rec) {
    // An older session kept each gizmo's instances apart (`gizmo:<id>`), or all in `current`.
    const keys = (await idb('readonly', (st) => st.getAllKeys()).catch(() => null)) || [];
    const list = [...(data?.version === 1 ? data.instances || [] : [])];
    for (const k of keys.filter((k) => String(k).startsWith('gizmo:'))) {
      list.push(...((await idb('readonly', (st) => st.get(k)).catch(() => null))?.instances || []));
    }
    rec = { instances: list, active: 0, tab: PREVIEW };
  }
  for (const x of rec.instances || []) S.instances.push({ ...fromSaved(x), slug: uniqueSlug(x.slug) });
  S.active = rec.active || 0;
  S.tab = rec.tab || PREVIEW;
}

async function start() {
  await loadEditorModules({ label: 'Studio', editors: PREINSTALLED });
  await addSource(studioPackages, 'Studio');
  await restore();
  WS = await openWorkspace();
  if (WS) {
    S.instances = WS.instances;
    const first = new URLSearchParams(location.search).get('instance');
    S.active = Math.max(0, S.instances.findIndex((y) => y.slug === first));
    S.tab = PREVIEW;
    status(`On the instances in ${WS.root}`);
    watchWorkspace(WS, () => S.instances, (list, gone) => fromElsewhere(list, gone).catch((e) => status(String(e), true)));
  }
  // `?package=<url>` adds a package module by URL (e.g. a gizmo repository's published build)
  // and shows an instance of its gizmo (a new one if there is none).
  const pkgParam = new URLSearchParams(location.search).get('package');
  let fresh = null;
  if (pkgParam) {
    const src = await addSource(() => urlPackages(pkgParam), pkgParam);
    if (src) {
      S.urls = [...new Set([...S.urls, src.key])];
      const id = src.manifests[0]?.id;
      const k = S.instances.findIndex((x) => idOf(x.doc) === id);
      if (k >= 0) S.active = k;
      else fresh = id;
    }
  }
  renderInstanceBar();
  await selectInstance(S.active);
  if (fresh) newInstanceDialog(fresh);
}

const started = start();
started.catch((e) => status(`Studio failed to start: ${e.message || e}`, true));
listenToOpener(started.catch(() => {}));

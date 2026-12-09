// Gizmo Studio shell: a session of instances sharing one engine and one view layout, capability-
// driven view composition, preview, .tar export/import and autosave. Engine- and view-specific UI
// lives in the editors registered in ./registry.js.

import { defineGizmo, initGizmos, unmountGizmos, loadWasmFromBlobs, getMountedGizmo } from '../gizmo-host.js';
import {
  capabilitiesFor,
  forgetCapabilities,
  engineEditorFor,
  viewEditorFor,
  normalizeCapabilities,
} from './registry.js';
import {
  newInstance,
  newView,
  reconcileViews,
  uniqueSlot,
  buildFigure,
  sessionFiles,
  readSessionTar,
  safeSlug,
} from './model.js';
import { el } from './ui.js';
import { ownerOf, viewSource, setSource, detachSource, dropSourcesForSlot, sourceEditorFor, attachEditor } from './sources.js';
import { parseTar, buildTar } from './tar.js';
import { renderParamsEditor } from './params.js';
import { backend } from './backend.js';

/**
 * Import every installed plugin's Studio UI (it registers its editors), then list the engines the
 * plugins provide (`engine` roles), each with its editor's demo instance.
 */
/** Studio's WASM module (site-root path): the backend, and every plugin engine. */
const STUDIO_MODULE = 'engines/studio/pkg/gizmo_studio.js';

async function loadPlugins() {
  const b = await backend();
  for (const p of b.plugins) {
    if (!p.ui) continue;
    try {
      await import(`./plugins/${p.id}/${p.ui}`);
    } catch (e) {
      console.error(`Studio plugin ${p.id}:`, e);
    }
  }
  // Every plugin engine runs in Studio's own WASM module (the backend's); `runtime` is a smaller
  // module with just that engine, which exports ship instead when the plugin names one.
  studio.engines = b.plugins.flatMap((p) =>
    p.roles
      .filter((r) => r.role === 'engine')
      .map((r) => ({ id: r.id, label: r.label, wasm: STUDIO_MODULE, runtime: r.runtime, demo: engineEditorFor(r.id)?.demo }))
  );
}

const paletteItems = (caps) => viewEditorFor('nav')?.paletteItems?.(caps) || [];

const $ = (id) => document.getElementById(id);

const studio = {
  // Engines from the plugins (loadPlugins), then custom ones uploaded in this session.
  engines: [],
  instances: [],
  activeIdx: 0,
  // Whether the instances share one set of views and panel layout (see shareLayout).
  shared: true,
  // Per engine: the session as it was when another engine was picked (instances snapshot).
  byEngine: {},
  activeSlot: null,
  activeNav: null,
  tab: 'overview',
  jsonSeq: 0,
  caps: null,
  blobUrls: [],
  mountSeq: 0,
  liveKey: null,
  liveCaps: null,
  // Editor callbacks for live patches; reset whenever the editors re-render.
  patchFns: new Set(),
  // Editor callbacks run after each successful preview mount; reset with patchFns.
  mountFns: new Set(),
};

/**
 * Capabilities for editors: the static probe plus whatever the mounted gizmo reports, since some
 * engines offer more once configured (e.g. trace-player's marker actions).
 */
function mergeCaps(base, live) {
  if (!base || !live) return base || live;
  const union = (a, b) => [...a, ...b.filter((x) => !a.some((y) => y.id === x.id))];
  return {
    views: base.views,
    params: union(base.params, live.params),
    actions: union(base.actions, live.actions),
    readouts: union(base.readouts, live.readouts),
  };
}

function effectiveCaps() {
  return studio.caps && studio.liveCaps ? mergeCaps(studio.caps, studio.liveCaps) : studio.caps;
}

const capsSignature = (c) =>
  c ? ['params', 'actions', 'readouts'].map((k) => c[k].map((x) => x.id).join(',')).join('|') : '';

function setStatus(msg, isErr = false) {
  const s = $('studioStatus');
  s.textContent = msg;
  s.classList.toggle('err', isErr);
}

const curInst = () => studio.instances[studio.activeIdx] || null;
const engineById = (id) => studio.engines.find((e) => e.id === id) || studio.engines[0];

function makeBlobUrl(text, mime) {
  const url = URL.createObjectURL(new Blob([text], { type: mime }));
  studio.blobUrls.push(url);
  return url;
}

function revokeBlobUrls() {
  for (const u of studio.blobUrls) URL.revokeObjectURL(u);
  studio.blobUrls = [];
}

/** Asset URLs for the live preview: blobs for edited text, plain URLs for demo assets. */
const previewUrls = {
  svg: (v) => (v.assets.svg ? makeBlobUrl(v.assets.svg, 'image/svg+xml') : v.assets.svgUrl || null),
  keyframes: (v) =>
    v.assets.keyframes ? makeBlobUrl(v.assets.keyframes, 'application/json') : v.assets.keyframesUrl || null,
};

// ---------------------------------------------------------------------------
// Capabilities → views
// ---------------------------------------------------------------------------

/** Resolve the active engine's capabilities and fit the instance's views to them. */
async function syncCapabilities(inst) {
  const eng = engineById(inst.engineId);
  studio.caps = await capabilitiesFor(eng, studio.liveKey);
  if (inst.views.length === 0) {
    inst.views = newInstance(inst.slug, eng.id, studio.caps).views;
  } else {
    reconcileViews(inst, studio.caps, { addOptional: inst.viewsEngine !== eng.id });
  }
  for (const x of studio.instances) {
    if (x.demoPending !== eng.id) continue;
    delete x.demoPending;
    if (x !== inst) x.views = inst.views.map((v) => ({ ...v, assets: x.views?.find((y) => y.slot === v.slot)?.assets || {} }));
    await applyDemo(x, eng);
  }
  const liveFor = eng.id;
  if (studio.liveCapsFor !== liveFor) studio.liveCaps = null;
  studio.liveCapsFor = liveFor;
  inst.viewsEngine = eng.id;
  if (!inst.views.some((v) => v.slot === studio.activeSlot)) {
    studio.activeSlot = inst.views[0]?.slot || null;
  }
}

/** First visit to an engine: its demo config (unless one was imported) and demo view assets. */
async function applyDemo(inst, eng) {
  const demo = eng.demo || {};
  if (!inst.configText?.trim()) {
    if (demo.config) inst.configText = demo.config;
    else if (demo.configUrl) inst.configText = await fetch(demo.configUrl).then((r) => (r.ok ? r.text() : '{}'));
  }
  for (const [slot, d] of Object.entries(demo.views || {})) {
    const v = inst.views.find((x) => x.slot === slot);
    if (!v) continue;
    if (d.assets && !inst.keepAssets) v.assets = { ...d.assets };
    if (d.props) v.props = { ...d.props, ...v.props };
  }
  delete inst.keepAssets;
}

// ---------------------------------------------------------------------------
// Panel: tabs
// ---------------------------------------------------------------------------

const UPLOAD = '__upload__';
const TABS = ['overview', 'engine', 'views', 'controls', 'json'];
const isNavKind = (k) => k === 'nav';
const isNavSpec = (spec) => spec.kinds.every(isNavKind);
const figureViews = (inst) => inst.views.filter((v) => !isNavKind(v.kind));
const navViews = (inst) => inst.views.filter((v) => isNavKind(v.kind));

/** Tabs other than Overview open once the session has an engine. */
function showTab(tab) {
  if (!TABS.includes(tab) || (tab !== 'overview' && !curInst())) tab = 'overview';
  studio.tab = tab;
  try {
    localStorage.setItem('gizmo-studio-tab', tab);
  } catch {}
  for (const b of document.querySelectorAll('#studioTabs button')) {
    b.classList.toggle('active', b.dataset.tab === tab);
    b.disabled = b.dataset.tab !== 'overview' && !curInst();
  }
  for (const s of document.querySelectorAll('.studio-tab')) s.classList.toggle('active', s.dataset.tab === tab);
  if (tab === 'overview') {
    renderOverview();
    updateHealth();
  }
  if (tab === 'json') renderJson();
}

/** Engine picker (Overview): built-in engines, custom ones, and the upload entry. */
function engineSelect() {
  const sel = el('select', { title: 'The engine runs every instance of this session' });
  const inst = curInst();
  if (!inst) sel.append(el('option', { value: '' }, 'Choose an engine…'));
  for (const eng of studio.engines) sel.append(el('option', { value: eng.id }, eng.label));
  sel.append(el('option', { disabled: true }, '──────────'), el('option', { value: UPLOAD }, 'Upload custom engine…'));
  sel.value = inst?.engineId || '';
  sel.addEventListener('change', async () => {
    if (sel.value === UPLOAD) {
      sel.value = curInst()?.engineId || '';
      $('engineFileInput').click();
      return;
    }
    if (!sel.value) return;
    const first = !curInst();
    await switchEngine(sel.value);
    await commit();
    if (first) showTab('engine');
  });
  return sel;
}

function editorCtx(extra = {}) {
  const inst = curInst();
  return {
    inst,
    eng: engineById(inst.engineId),
    caps: effectiveCaps(),
    setStatus,
    commit,
    importAssets,
    showTab,
    live: () => (studio.liveKey ? getMountedGizmo(studio.liveKey) : null),
    /** `fn(channel, patch)` for every patch of the preview, across remounts until re-render. */
    onLivePatch: (fn) => studio.patchFns.add(fn),
    /** `fn(live)` after every (re)mount of the preview, until the editors re-render. */
    onMounted: (fn) => studio.mountFns.add(fn),
    ...extra,
  };
}

/** One row per view: slot, channel, kind select, remove. */
function viewRows(inst, views, activeSlot, onPick) {
  const specById = new Map(studio.caps.views.map((s) => [s.id, s]));
  return views.map((view) => {
    const spec = specById.get(view.channel);
    const kinds = spec?.kinds || [view.kind];
    const kindSel = el('select', { title: 'How this view is drawn' }, kinds.map((k) => el('option', { value: k }, k)));
    kindSel.value = view.kind;
    kindSel.disabled = kinds.length < 2;
    kindSel.addEventListener('click', (ev) => ev.stopPropagation());
    kindSel.addEventListener('change', () => {
      view.kind = kindSel.value;
      commit();
    });
    const sameChannel = inst.views.filter((v) => v.channel === view.channel).length;
    const removable = spec?.optional || sameChannel > 1;
    const del = el(
      'button',
      { type: 'button', title: removable ? 'Remove view' : 'The engine requires this view', disabled: !removable },
      '×'
    );
    del.addEventListener('click', (ev) => {
      ev.stopPropagation();
      inst.views.splice(inst.views.indexOf(view), 1);
      dropSourcesForSlot(inst, view.slot);
      commit();
    });
    const ready = viewEditorFor(view.kind)?.ready?.(view) ?? true;
    const row = el(
      'div',
      { class: 'studio-view-item' + (view.slot === activeSlot ? ' active' : '') + (ready ? '' : ' pending') },
      [
        el('span', { class: 'studio-view-slot', title: ready ? 'Slot name in gizmo.json' : 'Needs assets before it can be shown' }, view.slot),
        el('span', { class: 'studio-badge', title: 'Engine channel feeding this view' }, `← ${view.channel}`),
        kindSel,
        del,
      ]
    );
    row.addEventListener('click', () => onPick(view.slot));
    return row;
  });
}

function addViewSelect(sel, inst, specs, onAdd) {
  sel.innerHTML = '';
  sel.append(el('option', { value: '' }, '+ Add…'));
  for (const spec of specs) {
    const present = inst.views.some((v) => v.channel === spec.id);
    if (present && !spec.multiple) continue;
    sel.append(el('option', { value: spec.id }, `${spec.label} (${spec.kinds.join(' / ')})`));
  }
  sel.disabled = sel.options.length <= 1;
  sel.onchange = () => {
    const spec = specs.find((s) => s.id === sel.value);
    if (!spec) return;
    const v = newView(spec, spec.kinds.find((k) => !isNavKind(k)) || spec.kinds[0], uniqueSlot(inst, spec.id));
    inst.views.push(v);
    onAdd(v);
    commit();
  };
}

function renderViewComposer() {
  const inst = curInst();
  const list = $('viewList');
  list.innerHTML = '';
  if (!inst || !studio.caps) return;
  const views = figureViews(inst);
  if (!views.some((v) => v.slot === studio.activeSlot)) studio.activeSlot = views[0]?.slot || null;
  list.append(
    ...viewRows(inst, views, studio.activeSlot, (slot) => {
      studio.activeSlot = slot;
      renderViewComposer();
      renderViewEditor();
    })
  );
  if (!views.length) list.append(el('div', { class: 'studio-hint' }, 'This engine draws no figure views.'));
  addViewSelect($('viewAdd'), inst, studio.caps.views.filter((s) => !isNavSpec(s)), (v) => (studio.activeSlot = v.slot));
}

function renderViewEditor() {
  const box = $('viewEditor');
  box.innerHTML = '';
  const inst = curInst();
  const view = inst && figureViews(inst).find((v) => v.slot === studio.activeSlot);
  if (!view) {
    $('viewEditorTitle').textContent = 'View';
    return;
  }
  const ed = viewEditorFor(view.kind);
  $('viewEditorTitle').textContent = `“${view.slot}” — ${ed?.label || view.kind}`;
  ed?.render?.(box, editorCtx({ view }));
}

function renderNav() {
  const inst = curInst();
  const list = $('navList');
  const box = $('navEditor');
  list.innerHTML = '';
  box.innerHTML = '';
  if (!inst || !studio.caps) return;
  const navs = navViews(inst);
  const specs = studio.caps.views.filter((s) => s.kinds.some(isNavKind));
  if (!navs.some((v) => v.slot === studio.activeNav)) studio.activeNav = navs[0]?.slot || null;

  if (navs.length > 1 || specs.some((s) => s.multiple) || (!navs.length && specs.length)) {
    const add = el('select', { title: 'Add a control bar' });
    addViewSelect(add, inst, specs, (v) => {
      v.kind = 'nav';
      studio.activeNav = v.slot;
    });
    list.append(
      el('div', { class: 'studio-section' }, [
        el('div', { class: 'studio-section-hdr' }, [el('span', {}, 'Control bars'), add]),
        ...viewRows(inst, navs, studio.activeNav, (slot) => {
          studio.activeNav = slot;
          renderNav();
        }),
      ])
    );
  }
  const view = navs.find((v) => v.slot === studio.activeNav);
  if (!view) {
    box.append(
      el('div', { class: 'studio-hint' }, specs.length ? 'No control bar yet: add one above.' : 'This engine has no control bar.')
    );
    return;
  }
  viewEditorFor('nav')?.render?.(box, editorCtx({ view }));
}

function renderParams() {
  const box = $('paramsEditor');
  box.innerHTML = '';
  if (curInst()) renderParamsEditor(box, editorCtx());
}

function renderEngineEditor() {
  studio.patchFns.clear();
  studio.mountFns.clear();
  const sec = $('engineSection');
  const box = $('engineEditor');
  box.innerHTML = '';
  const inst = curInst();
  const ed = inst ? engineEditorFor(inst.engineId) : null;
  sec.classList.toggle('hidden', !ed?.render);
  if (!ed?.render) return;
  $('engineEditorTitle').textContent = ed.label || inst.engineId;
  ed.render(box, editorCtx());
}

// ---------------------------------------------------------------------------
// Overview & gizmo.json
// ---------------------------------------------------------------------------

function chip(text, cls = '', title = '') {
  return el('span', { class: `studio-chip ${cls}`, title }, text);
}

function configSummary(inst) {
  let cfg;
  try {
    cfg = inst.configText?.trim() ? JSON.parse(inst.configText) : {};
  } catch {
    return 'config.json does not parse';
  }
  const keys = Object.keys(cfg);
  if (!keys.length) return 'no config (engine defaults)';
  if (cfg.states) return `${Object.keys(cfg.states).length} states, ${Object.keys(cfg.vars || {}).length} variables, starts in “${cfg.initial ?? '?'}”`;
  if (Array.isArray(cfg.steps)) return `${cfg.steps.length} steps (linear)`;
  return `keys: ${keys.slice(0, 6).join(', ')}${keys.length > 6 ? ', …' : ''}`;
}

function renderOverview() {
  const box = $('overview');
  box.innerHTML = '';
  const inst = curInst();
  const caps = effectiveCaps();
  if (!inst || !caps) {
    box.append(
      el('div', { class: 'studio-ov-start' }, [
        el('h4', {}, 'Start'),
        el('label', { class: 'studio-field' }, ['Engine', engineSelect()]),
        el('p', { class: 'studio-hint' }, 'or open a .tar exported by Studio (Import .tar above, or drop it on the preview).'),
      ])
    );
    return;
  }
  const go = (tab, pick) => () => {
    pick?.();
    showTab(tab);
  };
  const box_ = (color, title, file, body) =>
    el('div', { class: 'studio-ov-box', style: `--c:${color}` }, [
      el('h4', {}, [el('span', {}, title), el('span', { class: 'studio-ov-file' }, file)]),
      ...body,
    ]);
  const viewChip = (v, tab, pick) => {
    const ready = viewEditorFor(v.kind)?.ready?.(v) ?? true;
    const c = chip(`${v.slot} · ${v.kind}`, `view${ready ? '' : ' pending'}`, ready ? `Edit “${v.slot}”` : `“${v.slot}” needs assets`);
    c.addEventListener('click', go(tab, pick));
    return c;
  };
  const addSel = (specs, onAdd) => {
    const sel = el('select', { title: 'Add' });
    addViewSelect(sel, inst, specs, onAdd);
    return sel;
  };
  const figs = figureViews(inst);
  const navs = navViews(inst);
  const engineBtn = el('button', { type: 'button' }, 'Configure…');
  engineBtn.addEventListener('click', go('engine'));

  box.append(
    el('div', { id: 'overviewIssues', class: 'studio-issues' }),
    el('div', { class: 'studio-ov' }, [
      box_('#2563eb', 'Engine', 'gizmo.json “engine”, engine/config.json', [
        el('div', { class: 'studio-ov-row' }, [engineSelect(), engineBtn]),
        el('p', {}, `${inst.slug}: ${configSummary(inst)}`),
        el('div', { class: 'studio-ov-chips', title: 'What the engine offers' }, [
          ...caps.params.map((p) => chip(p.label || p.id, 'param', 'parameter')),
          ...caps.actions.map((a) => chip(a.label || a.id, 'action', 'action')),
          ...caps.readouts.map((r) => chip(r.label || r.id, 'readout', 'readout')),
        ]),
      ]),
      el('div', { class: 'studio-ov-split' }, [
        box_('#9333ea', 'Views', 'views/<slot>/', [
          el('div', { class: 'studio-ov-chips' }, [
            ...figs.map((v) => viewChip(v, 'views', () => (studio.activeSlot = v.slot))),
            addSel(caps.views.filter((sp) => !isNavSpec(sp)), (v) => (studio.activeSlot = v.slot)),
          ]),
        ]),
        box_('#d97706', 'Controls', 'gizmo.json “views” (nav)', [
          el('div', { class: 'studio-ov-chips' }, [
            ...navs.map((v) => viewChip(v, 'controls', () => (studio.activeNav = v.slot))),
            addSel(caps.views.filter((sp) => sp.kinds.some(isNavKind)), (v) => {
              v.kind = 'nav';
              studio.activeNav = v.slot;
            }),
          ]),
        ]),
      ]),
    ])
  );
}

function highlightManifest(manifest) {
  const esc = (t) => t.replace(/&/g, '&amp;').replace(/</g, '&lt;');
  const navSlots = new Set(Object.entries(manifest.views || {}).filter(([, v]) => v.kind === 'nav').map(([k]) => k));
  // Colour top-level blocks by the tab that edits them; nav slots get their own colour.
  let cls = '';
  let inNav = false;
  return JSON.stringify(manifest, null, 2)
    .split('\n')
    .map((line) => {
      const top = line.match(/^ {2}"(\w+)":/);
      if (top) cls = { engine: 'k-engine', config: 'k-engine', values: 'k-values', views: 'k-views' }[top[1]] || '';
      const slot = cls === 'k-views' && line.match(/^ {4}"([^"]+)":/);
      if (slot) inNav = navSlots.has(slot[1]);
      const out = `<span class="${inNav ? 'k-nav' : cls}">${esc(line)}</span>`;
      if (inNav && /^ {4}\}/.test(line)) inNav = false;
      return out;
    })
    .join('\n');
}

async function renderJson() {
  const inst = curInst();
  if (!inst || studio.tab !== 'json') return;
  const seq = ++studio.jsonSeq;
  let files;
  try {
    files = await sessionFiles(studio.instances, sessionEngine());
  } catch (err) {
    setStatus(`Outputs: ${err?.message || err}`, true);
    return;
  }
  if (seq !== studio.jsonSeq) return;
  const mine = `instances/${safeSlug(inst.slug)}/gizmo.json`;
  if (!files.some((f) => f.path === studio.outputFile)) studio.outputFile = mine;
  const show = () => {
    const f = files.find((x) => x.path === studio.outputFile);
    const isManifest = /^instances\/[^/]+\/gizmo\.json$/.test(f.path);
    $('exportLegend').classList.toggle('hidden', !isManifest);
    if (isManifest) $('exportManifest').innerHTML = highlightManifest(JSON.parse(f.data));
    else if (typeof f.data === 'string') $('exportManifest').textContent = f.data;
    else $('exportManifest').textContent = /\.(js|css)$/.test(f.path) ? new TextDecoder().decode(f.data) : `(${f.data.length.toLocaleString()} bytes of binary data)`;
    for (const row of $('exportFileList').children) row.classList.toggle('active', row.dataset.path === f.path);
  };
  $('exportFileList').replaceChildren(
    ...files.map((f) => {
      const size = typeof f.data === 'string' ? new Blob([f.data]).size : f.data.length;
      const row = el('div', { dataset: { path: f.path } }, [el('span', {}, f.path), el('span', {}, `${(size / 1024).toFixed(1)} kB`)]);
      row.addEventListener('click', () => {
        studio.outputFile = f.path;
        show();
      });
      return row;
    })
  );
  show();
}

// ---------------------------------------------------------------------------
// Tab health: ✓ when that part is configured and fits the rest
// ---------------------------------------------------------------------------

function tabIssues() {
  const inst = curInst();
  const caps = effectiveCaps();
  const out = { engine: [], views: [], controls: [], json: [] };
  if (!inst || !caps) return out;
  if (studio.mountError) out.engine.push(studio.mountError);
  else if (!studio.liveKey) out.engine.push('Preview not running');

  const figs = figureViews(inst);
  for (const x of studio.instances) {
    for (const v of figureViews(x)) {
      if (viewEditorFor(v.kind)?.ready?.(v) === false) out.views.push(`${x.slug}: “${v.slot}” needs a drawing (SVG / keyframes)`);
    }
  }
  for (const v of figs) {
    if (!caps.views.some((c) => c.id === v.channel)) out.views.push(`“${v.slot}” reads channel “${v.channel}”, which ${inst.engineId} does not offer`);
  }

  const navSpecs = caps.views.filter((s) => s.kinds.some(isNavKind));
  const navs = navViews(inst);
  if (navSpecs.length && !navs.length) out.controls.push('No control bar: visitors cannot interact');
  const pal = paletteItems(caps);
  for (const v of navs) {
    for (const g of Array.isArray(v.props.layout) ? v.props.layout : []) {
      for (const it of g.items) {
        if (!pal.some((p) => p.type === it.type && p.id === it.id)) out.controls.push(`“${it.label ?? it.id}” is not offered by the current engine/config`);
      }
    }
  }

  if (/does not parse/.test(studio.mountError || '')) out.json.push('engine/config.json is invalid');
  if (out.views.length) out.json.push('Some views are incomplete');
  return out;
}

function updateHealth() {
  const issues = tabIssues();
  issues.overview = [...issues.engine, ...issues.views, ...issues.controls, ...issues.json.filter((x) => !/incomplete|invalid/.test(x))];
  for (const b of document.querySelectorAll('#studioTabs button')) {
    const list = issues[b.dataset.tab] || [];
    let mark = b.querySelector('.studio-tab-mark');
    if (!mark) b.append((mark = el('span', { class: 'studio-tab-mark' })));
    mark.hidden = !curInst();
    mark.textContent = list.length ? '!' : '✓';
    mark.classList.toggle('bad', list.length > 0);
    mark.title = list.length ? list.join('\n') : 'Configured and consistent';
  }
  const box = $('overviewIssues');
  if (box) {
    box.replaceChildren(
      ...(issues.overview.length
        ? issues.overview.map((t) => el('div', { class: 'studio-issue' }, `! ${t}`))
        : [el('div', { class: 'studio-issue ok' }, '✓ Everything is configured and fits together.')])
    );
  }
}

function renderSidebar() {
  renderInstanceBar();
  const inst = curInst();
  for (const b of document.querySelectorAll('#studioTabs button')) b.disabled = b.dataset.tab !== 'overview' && !inst;
  if (!inst) {
    renderOverview();
    return;
  }
  $('instSlug').value = inst.slug;
  $('instCaption').value = inst.caption || '';
  $('panelColumns').value = inst.layout?.columns || '';
  $('configEditor').value = inst.configText || '{}';
  renderViewComposer();
  renderViewEditor();
  renderNav();
  renderParams();
  renderEngineEditor();
  if (studio.tab === 'overview') renderOverview();
  renderJson();
  updateHealth();
}

/**
 * The session's instances share the active one's engine, panel columns and views (slots, kinds,
 * channels and the `props` objects themselves); assets, config and values stay per instance.
 */
/**
 * Give every instance `src`'s engine, views and panel layout (each keeps its own drawings). Off
 * when a loaded session's instances differ in views (`studio.shared`): edits then apply to the
 * active instance only, so saving never overwrites another instance's controls or views.
 */
function shareLayout(src, instances) {
  if (!src || !studio.shared) return;
  for (const inst of instances) {
    if (inst === src) continue;
    inst.engineId = src.engineId;
    inst.layout = src.layout;
    inst.views = src.views.map((v) => ({ ...v, assets: inst.views?.find((x) => x.slot === v.slot)?.assets || {} }));
    inst.parkedViews = [];
  }
}

/** Apply an edit: refresh the panel, remount the preview and save the session. */
async function commit(opts = {}) {
  const inst = curInst();
  if (inst) {
    if (opts.engine) await syncCapabilities(inst);
    shareLayout(inst, studio.instances);
  }
  renderSidebar();
  await mountActiveInstance(opts.previewConfig);
  scheduleSave();
}

/** Start a session with `id`: one instance from the engine's demo. */
async function startEngine(id, { slug, keepAssets = false } = {}) {
  const eng = engineById(id);
  const inst = newInstance(slug || eng.demo?.slug || eng.id, id, null, { configText: '' });
  inst.demoPending = id;
  if (keepAssets) inst.keepAssets = true;
  studio.instances = [inst];
  studio.activeIdx = 0;
  studio.shared = true;
  await syncCapabilities(inst);
}

/**
 * Switch the session's engine. Each engine keeps its own instances (configs, values, views), so
 * switching back restores them; the first visit starts from the engine's demo, keeping the
 * instances' drawings when `keepAssets`.
 */
async function switchEngine(id, { keepAssets = false } = {}) {
  const cur = curInst();
  if (!cur) return startEngine(id, { keepAssets });
  if (cur.engineId === id) return;
  studio.byEngine[cur.engineId] = { instances: structuredClone(studio.instances), activeIdx: studio.activeIdx };
  const saved = studio.byEngine[id];
  if (saved) {
    studio.instances = structuredClone(saved.instances);
    studio.activeIdx = saved.activeIdx;
    for (const inst of studio.instances) inst.viewsEngine = id;
  } else {
    const slug = engineById(id).demo?.slug;
    for (const inst of studio.instances) {
      inst.engineId = id;
      inst.configText = '';
      inst.values = {};
      inst.demoPending = id;
      if (keepAssets) inst.keepAssets = true;
    }
    if (studio.instances.length === 1 && slug && !keepAssets) studio.instances[0].slug = slug;
  }
  await syncCapabilities(curInst());
}

// ---------------------------------------------------------------------------
// Preview
// ---------------------------------------------------------------------------

/** Mount the active instance; `configOverride` (text) previews a variant without storing it. */
async function mountActiveInstance(configOverride = null) {
  const inst = curInst();
  const stage = $('previewStage');
  unmountGizmos(stage);
  revokeBlobUrls();
  stage.innerHTML = '';
  studio.liveKey = null;
  studio.mountError = null;
  if (!inst) return;

  const eng = engineById(inst.engineId);
  let config;
  const configText = configOverride ?? inst.configText;
  if (configText && configText.trim()) {
    try {
      config = JSON.parse(configText);
    } catch (err) {
      studio.mountError = `config.json does not parse: ${err.message}`;
      setStatus(`Config JSON error: ${err.message}`, true);
      updateHealth();
      return;
    }
  }
  const gid = `${eng.id}#studio_${++studio.mountSeq}`;
  const { fig, views } = buildFigure(inst, gid, previewUrls);
  if (!fig.childElementCount) {
    stage.append(el('div', { class: 'studio-hint' }, 'Nothing to show yet: drop an SVG (and keyframes) for this engine.'));
    updateHealth();
    return;
  }
  const values = Object.keys(inst.values || {}).length ? { ...inst.values } : undefined;
  defineGizmo(gid, { wasm: eng.wasm, config, values, export: true, views });
  stage.append(fig);
  try {
    await initGizmos(stage);
  } catch (err) {
    studio.mountError = `Engine failed to start: ${err?.message || err}`;
    setStatus(studio.mountError, true);
    updateHealth();
    return;
  }
  studio.liveKey = gid;
  getMountedGizmo(gid)?.onPatch((ch, patch) => {
    for (const fn of studio.patchFns) fn(ch, patch);
  });
  const before = capsSignature(effectiveCaps());
  const live = getMountedGizmo(gid)?.capabilities;
  // Sticky union per instance+engine: a config that briefly offers fewer actions (e.g. while
  // a state machine is half-edited) must not make palette items vanish.
  if (live) studio.liveCaps = mergeCaps(studio.liveCaps, normalizeCapabilities(live));
  if (capsSignature(effectiveCaps()) !== before) {
    renderViewEditor();
    renderNav();
    renderEngineEditor();
    if (studio.tab === 'overview') renderOverview();
  }
  // Live values (e.g. keyframe-derived defaults) are only known once mounted.
  renderParams();
  const mounted = getMountedGizmo(gid);
  for (const fn of studio.mountFns) fn(mounted);
  updateHealth();
  setStatus(`Mounted ${inst.slug} (${eng.id})`);
}

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------

/** Custom engine from the engine menu: its `.js` + `_bg.wasm`, or a .tar holding `engines/<pkg>/pkg/`. */
async function handleEngineFiles(fileList) {
  const files = Array.from(fileList);
  const tarFile = files.find((f) => f.name.endsWith('.tar'));
  let up = null;
  if (tarFile) {
    for (const [path, data] of parseTar(await tarFile.arrayBuffer()).entries()) {
      const m = path.match(/^engines\/([^/]+)\/pkg\/([^/]+)$/);
      if (!m) continue;
      up = up || { dir: m[1] };
      if (m[2].endsWith('_bg.wasm')) up.wasmBytes = data;
      else if (m[2].endsWith('.js')) Object.assign(up, { jsName: m[2], jsText: new TextDecoder().decode(data) });
    }
  } else {
    const js = files.find((f) => f.name.endsWith('.js'));
    const wasm = files.find((f) => f.name.endsWith('.wasm'));
    if (js && wasm) {
      up = { dir: js.name.replace(/\.js$/, '').replace(/_/g, '-'), jsName: js.name, jsText: await js.text(), wasmBytes: new Uint8Array(await wasm.arrayBuffer()) };
    }
  }
  if (!up?.jsText || !up?.wasmBytes) {
    setStatus('Pick the engine’s .js and _bg.wasm files, or a .tar with engines/<name>/pkg/', true);
    return;
  }
  const types = await registerUploadedEngine(up);
  if (!types) return;
  await switchEngine(types[0]);
  await commit({ engine: true });
  setStatus(`Loaded custom engine${types.length > 1 ? 's' : ''} ${types.join(', ')}`);
}

/**
 * Load a custom engine module (`{ dir, jsName, jsText, wasmBytes }`) and list the gizmo types it
 * contains as engines; the files travel with the session (autosave and .tar). Returns the types.
 */
async function registerUploadedEngine(up, { quiet = false } = {}) {
  const urlKey = `uploaded://${up.dir}`;
  let mod;
  try {
    mod = await loadWasmFromBlobs(urlKey, up.jsText, up.wasmBytes);
  } catch (err) {
    if (!quiet) setStatus(`Failed to load WASM: ${err?.message || err}`, true);
    return null;
  }
  const types = typeof mod.gizmo_types === 'function' ? Array.from(mod.gizmo_types()) : [];
  if (!types.length) {
    if (!quiet) setStatus('This engine does not export gizmo_types(); rebuild it with a current gizmo-core', true);
    return null;
  }
  for (const id of types) {
    const existing = studio.engines.find((e) => e.id === id);
    // A plugin's engine rebuilt by a project keeps the plugin's label and demo.
    const entry = { id, label: existing && !existing.upload ? existing.label : `${id} (custom)`, wasm: urlKey, upload: up };
    if (existing) {
      forgetCapabilities(existing);
      Object.assign(existing, entry);
    } else studio.engines.unshift(entry);
  }
  return types;
}

/**
 * Load files into the active instance: an instance editor's source (by its suffix: layered
 * `.src.svg`, `.schematic.json`, …) attached to the instance's views; drawings (view.svg / .svg,
 * keyframes.json) into an svg view (`target`, else the active or first one); anything the engine's
 * editor claims (traces, networks, state machines) into its config; other .json as the config.
 */
async function importAssets(fileList, target = null) {
  const inst = curInst();
  if (!inst) return;
  const ctx = editorCtx();
  const engEd = engineEditorFor(inst.engineId);
  const svgView = () =>
    target ||
    inst.views.find((v) => v.slot === studio.activeSlot && v.kind === 'svg') ||
    inst.views.find((v) => v.kind === 'svg');

  const pick = (kind) => (kind === 'svg' ? svgView() : inst.views.find((v) => v.kind === kind));

  for (const f of Array.from(fileList)) {
    const srcEd = await sourceEditorFor(f.name);
    if (srcEd) {
      try {
        await setSource(inst, attachEditor(srcEd, inst, pick), await f.text());
      } catch (e) {
        setStatus(`${f.name}: ${e.message}`, true);
      }
      continue;
    }
    if (engEd?.importFile && (await engEd.importFile(f, ctx))) continue;
    const name = f.name.toLowerCase();
    if (name.endsWith('.svg') || name.endsWith('keyframes.json')) {
      const v = svgView();
      if (!v) {
        setStatus(`${inst.engineId} has no SVG view for ${f.name}`, true);
        continue;
      }
      const owner = viewSource(inst, v.slot);
      if (owner) {
        setStatus(`“${v.slot}” is generated from ${owner.file} (${owner.editor}): load a new source, or detach it first`, true);
        continue;
      } else if (name.endsWith('.svg')) {
        v.assets = { ...v.assets, svg: await f.text() };
        delete v.assets.svgUrl;
      } else {
        v.assets = { ...v.assets, keyframes: await f.text() };
        delete v.assets.keyframesUrl;
      }
    } else if (name.endsWith('.json')) {
      const owner = ownerOf(inst, 'engine/config.json');
      if (owner) {
        setStatus(`The engine config is generated from ${owner.file} (${owner.editor}); detach it first`, true);
        continue;
      }
      inst.configText = await f.text();
    } else {
      setStatus(`${f.name}: not a drawing or config this engine reads`, true);
    }
  }
  await commit();
}

// ---------------------------------------------------------------------------
// Session .tar (export & import) and embed snippet
// ---------------------------------------------------------------------------

const sessionEngine = () => (studio.instances[0] ? engineById(studio.instances[0].engineId) : null);

async function exportSessionTar() {
  const eng = sessionEngine();
  if (!eng) return;
  setStatus('Packing…');
  try {
    const files = await sessionFiles(studio.instances, eng);
    const tar = buildTar(files.map((f) => ({ name: f.path, data: f.data })));
    const name = studio.instances.length === 1 ? safeSlug(curInst().slug) : `${eng.id}-gizmos`;
    const url = URL.createObjectURL(new Blob([tar], { type: 'application/x-tar' }));
    el('a', { href: url, download: `${name}.tar` }).click();
    setTimeout(() => URL.revokeObjectURL(url), 4000);
    setStatus(`Exported ${studio.instances.length} instance${studio.instances.length > 1 ? 's' : ''}`);
  } catch (err) {
    setStatus(`Export failed: ${err?.message || err}`, true);
  }
}

/** Replace the session with a .tar exported by Studio (or `gizmo bundle`). */
async function importSessionTar(file) {
  if (await openSessionArchive(file.name, await file.arrayBuffer())) setStatus(`Opened ${file.name}: ${studio.instances.length} instance${studio.instances.length > 1 ? 's' : ''}`);
}

/** Replace the session with the instances (and custom engine, if any) of a session archive. */
async function openSessionArchive(name, buf, { keepSlug = null } = {}) {
  let read;
  try {
    read = readSessionTar(parseTar(buf));
  } catch (err) {
    setStatus(`${name}: ${err?.message || err}`, true);
    return false;
  }
  let eng = studio.engines.find((e) => e.id === read.engineId);
  if (!eng || read.engineFiles) {
    // The archive ships its engine (a custom one, or a project's own build of an engine a plugin
    // also provides): load that one.
    if (!read.engineFiles) {
      setStatus(`${name}: engine “${read.engineId}” is not built in and not in the archive`, true);
      return false;
    }
    const [dir, , jsName] = read.engineFiles.path.replace(/^engines\//, '').split('/');
    const ok = await registerUploadedEngine({ dir, jsName, jsText: read.engineFiles.jsText, wasmBytes: read.engineFiles.wasmBytes });
    if (!ok) return false;
    eng = studio.engines.find((e) => e.id === read.engineId);
  }
  studio.instances = read.instances;
  const layoutOf = (x) => JSON.stringify({ columns: x.layout.columns, views: x.views.map(({ slot, channel, kind, props }) => ({ slot, channel, kind, props })) });
  studio.shared = read.instances.every((x) => layoutOf(x) === layoutOf(read.instances[0]));
  shareLayout(studio.instances[0], studio.instances);
  studio.activeIdx = Math.max(0, studio.instances.findIndex((x) => x.slug === keepSlug));
  studio.byEngine = {};
  await commit({ engine: true });
  return true;
}

// ---------------------------------------------------------------------------
// Project mode (`gizmo studio <project>`): load, save and follow the project folder
// ---------------------------------------------------------------------------

const project = { on: false, token: null, dirty: false, loading: false, info: null };

function markDirty() {
  if (!project.on || project.loading || project.dirty) return;
  project.dirty = true;
  renderProjectInfo();
}

function renderProjectInfo() {
  if (!project.on) return;
  $('projectInfo').textContent = `${project.info?.path || ''}${project.dirty ? ' — unsaved changes' : ''}`;
  document.title = `${project.dirty ? '• ' : ''}${project.info?.name || 'project'} — Gizmo Studio`;
}

async function projectStatus() {
  const r = await fetch('api/project', { cache: 'no-store' });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

/** Load the project folder into the session (keeping the active instance if it still exists). */
async function loadProject({ quiet = false } = {}) {
  project.loading = true;
  try {
    const info = await projectStatus();
    project.info = info;
    const r = await fetch('api/project.tar', { cache: 'no-store' });
    if (r.status === 404) {
      studio.instances = [];
      await mountActiveInstance();
      renderSidebar();
      showTab('overview');
      if (!quiet) setStatus(`Project ${info.name} has no instances yet: pick an engine to start one`);
    } else if (!r.ok) {
      const err = await r.json().catch(() => ({}));
      setStatus(err.error || `Loading the project failed (HTTP ${r.status})`, true);
      project.token = err.token || info.token;
      return false;
    } else if (await openSessionArchive(info.name, await r.arrayBuffer(), { keepSlug: curInst()?.slug })) {
      if (!quiet) setStatus(`Opened project ${info.name}: ${studio.instances.length} instance${studio.instances.length > 1 ? 's' : ''}`);
    }
    project.token = info.token;
    project.dirty = false;
    return true;
  } finally {
    project.loading = false;
    renderProjectInfo();
  }
}

async function saveProject() {
  const eng = sessionEngine();
  if (!project.on || !eng) return;
  try {
    const files = await sessionFiles(studio.instances, eng, { instancesOnly: true });
    const tar = buildTar(files.map((f) => ({ name: f.path, data: f.data })));
    const r = await fetch('api/project.tar', { method: 'PUT', body: tar });
    const res = await r.json();
    if (!r.ok) throw new Error(res.error || `HTTP ${r.status}`);
    project.token = res.token;
    project.dirty = false;
    renderProjectInfo();
    const extra = [...(res.notes || []), ...(res.not_in_session?.length ? [`left on disk: ${res.not_in_session.join(', ')}`] : [])];
    setStatus(`Saved ${res.written} file${res.written === 1 ? '' : 's'} to ${project.info?.name}${extra.length ? ` (${extra.join('; ')})` : ''}`, extra.length > 0);
  } catch (err) {
    setStatus(`Save failed: ${err?.message || err}`, true);
  }
}

/** Follow edits made on disk (by an agent, an editor or `schem`): reload unless there are unsaved changes. */
async function pollProject() {
  if (!project.on || project.loading) return;
  let info;
  try {
    info = await projectStatus();
  } catch {
    setStatus('Lost the connection to gizmo studio', true);
    return;
  }
  if (info.token === project.token) return;
  if (project.dirty) {
    setStatus('Files changed on disk: Save overwrites them, Reload from disk discards your edits', true);
    project.token = info.token;
    return;
  }
  if (await loadProject({ quiet: true })) setStatus('Reloaded: files changed on disk');
}

/** Turn project mode on when served by `gizmo studio`; returns whether it is. */
async function startProjectMode() {
  try {
    project.info = await projectStatus();
  } catch {
    return false;
  }
  project.on = true;
  for (const n of document.querySelectorAll('.project-only')) n.classList.remove('hidden');
  $('btnSaveProject').addEventListener('click', saveProject);
  $('btnReloadProject').addEventListener('click', () => {
    if (!project.dirty || window.confirm('Discard unsaved edits and reload the project folder?')) loadProject();
  });
  window.addEventListener('keydown', (ev) => {
    if ((ev.metaKey || ev.ctrlKey) && ev.key === 's') {
      ev.preventDefault();
      saveProject();
    }
  });
  window.addEventListener('beforeunload', (ev) => {
    if (project.dirty) ev.preventDefault();
  });
  await loadProject();
  setInterval(pollProject, 1500);
  return true;
}

function embedSnippet(inst) {
  const slug = safeSlug(inst.slug);
  return `<link rel="stylesheet" href="/gizmos/runtime/gizmo.css">
<script type="module" src="/gizmos/runtime/gizmo-host.js"></script>

<figure class="gizmo" data-gizmo-src="/gizmos/instances/${slug}/"></figure>`;
}

function showEmbedModal() {
  const inst = curInst();
  if (!inst) return;
  $('embedPre').textContent = embedSnippet(inst);
  $('embedModal').classList.remove('hidden');
}

// ---------------------------------------------------------------------------
// Autosave: the session lives in IndexedDB between visits
// ---------------------------------------------------------------------------

const DB = { name: 'gizmo-studio', store: 'session', key: 'current' };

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
  markDirty();
  if (project.on) return; // the project folder is the session; nothing to keep in the browser
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    const snapshot = {
      version: 1,
      uploads: studio.engines.filter((e) => e.upload).map((e) => e.upload),
      instances: studio.instances,
      activeIdx: studio.activeIdx,
      shared: studio.shared,
      byEngine: studio.byEngine,
    };
    idb('readwrite', (st) => st.put(JSON.parse(JSON.stringify(snapshot, (k, v) => (v instanceof Uint8Array ? { __bytes: Array.from(v) } : v))), DB.key)).catch(
      (err) => console.warn('[studio] autosave failed:', err)
    );
  }, 500);
}

async function restoreSession() {
  let snap = null;
  try {
    snap = await idb('readonly', (st) => st.get(DB.key));
  } catch {
    return false;
  }
  if (!snap?.instances?.length) return false;
  const revive = (o) => JSON.parse(JSON.stringify(o), (k, v) => (v && v.__bytes ? new Uint8Array(v.__bytes) : v));
  for (const up of revive(snap.uploads || [])) await registerUploadedEngine(up, { quiet: true });
  studio.instances = snap.instances;
  studio.activeIdx = Math.min(snap.activeIdx || 0, snap.instances.length - 1);
  studio.shared = snap.shared !== false;
  studio.byEngine = snap.byEngine || {};
  shareLayout(curInst(), studio.instances);
  await commit({ engine: true });
  setStatus('Restored the last session');
  return true;
}

async function newSession() {
  if (studio.instances.length && !window.confirm('Start a new session? The current one is discarded (export it first to keep it).')) return;
  studio.instances = [];
  studio.activeIdx = 0;
  studio.byEngine = {};
  studio.caps = null;
  await idb('readwrite', (st) => st.delete(DB.key)).catch(() => {});
  await mountActiveInstance();
  renderSidebar();
  showTab('overview');
}

// ---------------------------------------------------------------------------
// Instances bar, schematic hand-off & boot
// ---------------------------------------------------------------------------

function renderInstanceBar() {
  const bar = $('instanceBar');
  bar.replaceChildren();
  if (!studio.instances.length) return;
  studio.instances.forEach((inst, i) => {
    const tab = el('button', { type: 'button', class: `studio-inst-tab${i === studio.activeIdx ? ' active' : ''}`, title: 'Show this instance' }, inst.slug);
    tab.addEventListener('click', () => selectInstance(i));
    const close = el('button', { type: 'button', class: 'studio-inst-close', title: 'Remove this instance', disabled: studio.instances.length < 2 }, '×');
    close.addEventListener('click', async (ev) => {
      ev.stopPropagation();
      if (!window.confirm(`Remove instance “${inst.slug}”?`)) return;
      studio.instances.splice(i, 1);
      studio.activeIdx = Math.min(studio.activeIdx, studio.instances.length - 1);
      await commit();
    });
    bar.append(el('span', { class: 'studio-inst-item' }, [tab, close]));
  });
  const dup = el('button', { type: 'button', class: 'studio-inst-add', title: 'New instance: a copy of this one (rename it under Engine)' }, '+');
  dup.addEventListener('click', async () => {
    const src = curInst();
    const copy = structuredClone({ ...src, views: src.views.map((v) => ({ ...v, props: {} })) });
    copy.slug = uniqueSlug(src.slug);
    studio.instances.splice(studio.activeIdx + 1, 0, copy);
    shareLayout(src, studio.instances);
    studio.activeIdx += 1;
    await commit();
  });
  bar.append(dup);
}

function uniqueSlug(base) {
  const stem = base.replace(/-\d+$/, '');
  let n = 2;
  while (studio.instances.some((x) => x.slug === `${stem}-${n}`)) n++;
  return `${stem}-${n}`;
}

async function selectInstance(i) {
  if (i === studio.activeIdx) return;
  studio.activeIdx = i;
  const wasDirty = project.dirty;
  await commit();
  if (!wasDirty && project.dirty) {
    project.dirty = false; // looking at another instance is not an edit
    renderProjectInfo();
  }
}

window.addEventListener('message', async (ev) => {
  const msg = ev.data;
  if (!msg || msg.type !== 'gizmo-handoff') return;
  const slug = safeSlug(msg.slug || 'schematic');
  const keyframes = typeof msg.keyframes === 'string' ? msg.keyframes : JSON.stringify(msg.keyframes || {}, null, 2);
  // Same slug: new drawing for that instance. Otherwise fill an empty instance, or add one.
  if (!studio.instances.length) await startEngine('keyframe-inspector', { slug, keepAssets: true });
  let idx = studio.instances.findIndex((x) => x.slug === slug);
  if (idx < 0) {
    const cur = curInst();
    const empty = !cur.views.some((v) => v.kind === 'svg' && viewEditorFor('svg').ready(v));
    if (empty) cur.slug = slug;
    else {
      studio.instances.push({
        ...structuredClone(cur),
        slug,
        configText: '',
        values: {},
        views: cur.views.map((v) => ({ ...v, assets: {} })),
        sources: [],
        sourceFiles: {},
      });
      shareLayout(cur, studio.instances);
    }
    idx = studio.instances.findIndex((x) => x.slug === slug);
  }
  studio.activeIdx = idx;
  const v = curInst().views.find((x) => x.kind === 'svg');
  if (!v) {
    setStatus(`${curInst().engineId} has no SVG view for the drawing from the schematic editor`, true);
    return;
  }
  // With its source (`sourceName` + `source`) and that source's editor installed, the drawing is
  // generated from the source; otherwise it replaces the view's drawing as plain files.
  const srcEd = msg.source && msg.sourceName ? await sourceEditorFor(msg.sourceName) : null;
  let attached = false;
  if (srcEd) {
    try {
      await setSource(curInst(), attachEditor(srcEd, curInst(), (kind) => (kind === 'svg' ? v : null)), msg.source);
      attached = true;
    } catch (e) {
      console.warn(`Hand-off: ${e.message}; keeping the drawing as plain files`);
    }
  }
  if (!attached) {
    const owner = viewSource(curInst(), v.slot);
    if (owner) detachSource(curInst(), owner);
    v.assets = { svg: msg.svg || '', keyframes };
  }
  await commit();
  setStatus(`Drawing “${slug}” from the schematic editor`);
});

window.addEventListener('DOMContentLoaded', async () => {
  $('engineFileInput').addEventListener('change', (ev) => {
    handleEngineFiles(ev.target.files);
    ev.target.value = '';
  });
  $('btnImportTar').addEventListener('click', () => $('tarFileInput').click());
  $('tarFileInput').addEventListener('change', (ev) => {
    const f = ev.target.files[0];
    ev.target.value = '';
    if (f) importSessionTar(f);
  });
  $('btnNewSession').addEventListener('click', newSession);
  $('btnLoadFiles').addEventListener('click', () => $('assetFileInput').click());
  $('assetFileInput').addEventListener('change', (ev) => {
    const files = Array.from(ev.target.files);
    ev.target.value = '';
    importAssets(files);
  });

  $('instSlug').addEventListener('change', (ev) => {
    const inst = curInst();
    if (!inst) return;
    const slug = safeSlug(ev.target.value.trim());
    if (studio.instances.some((x) => x !== inst && x.slug === slug)) {
      ev.target.value = inst.slug;
      setStatus(`Another instance is already called “${slug}”`, true);
      return;
    }
    inst.slug = slug;
    ev.target.value = slug;
    renderInstanceBar();
    renderJson();
    scheduleSave();
  });
  $('instCaption').addEventListener('change', (ev) => {
    const inst = curInst();
    if (!inst) return;
    inst.caption = ev.target.value.trim();
    commit();
  });
  $('panelColumns').addEventListener('change', (ev) => {
    const inst = curInst();
    if (!inst) return;
    inst.layout.columns = ev.target.value.trim();
    commit();
  });
  for (const b of document.querySelectorAll('#studioTabs button')) b.addEventListener('click', () => showTab(b.dataset.tab));
  $('btnApplyConfig').addEventListener('click', () => {
    const inst = curInst();
    if (!inst) return;
    inst.configText = $('configEditor').value;
    commit();
  });

  $('btnExportTar').addEventListener('click', exportSessionTar);
  $('btnCopyEmbed').addEventListener('click', showEmbedModal);
  $('btnCloseEmbed').addEventListener('click', () => $('embedModal').classList.add('hidden'));
  $('btnCopyEmbedConfirm').addEventListener('click', async () => {
    await navigator.clipboard?.writeText($('embedPre').textContent);
    $('embedModal').classList.add('hidden');
    setStatus('Copied embed HTML');
  });

  const dz = $('dropZone');
  dz.addEventListener('dragover', (ev) => {
    if (!ev.dataTransfer?.types?.includes('Files')) return;
    ev.preventDefault();
    dz.classList.add('drag-over');
  });
  dz.addEventListener('dragleave', () => dz.classList.remove('drag-over'));
  dz.addEventListener('drop', async (ev) => {
    if (!ev.dataTransfer?.files?.length) return;
    ev.preventDefault();
    dz.classList.remove('drag-over');
    const tar = Array.from(ev.dataTransfer.files).find((f) => f.name.endsWith('.tar'));
    if (tar) await importSessionTar(tar);
    else setStatus('Drop a .tar exported by Studio', true);
  });

  await loadPlugins();
  if (!(await startProjectMode()) && !(await restoreSession())) {
    renderSidebar();
    showTab('overview');
  }
  let savedTab = null;
  try {
    savedTab = localStorage.getItem('gizmo-studio-tab');
  } catch {}
  showTab(studio.instances.length ? savedTab || 'overview' : 'overview');
  if (window.opener) window.opener.postMessage({ type: 'gizmo-studio-ready' }, '*');
});

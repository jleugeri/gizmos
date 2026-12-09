// Gizmo Studio instance model.
//
//   {
//     slug, engineId,
//     configText,                       // engine config JSON (as edited)
//     values: { id: number },           // initial UI values (`set_ui_value`), any engine
//     layout: { columns },              // CSS grid columns for the panel row ('' = auto)
//     views: [{ slot, channel, kind, props, assets: { svg, keyframes } }],
//     sources: [{ editor, file, roles, generates }],   // see sources.js
//     sourceFiles: { file: text },
//   }
//
// A session holds several instances of one engine. They share the engine, the panel columns and
// the views (slots, kinds, props: one `props` object per slot, shared by reference); each has its
// own slug, config, initial values and view assets.
//
// `slot` is the view's own id (the `data-view` and manifest key); `channel` is the engine view it
// shows (defaults to the slot). Assets are held as text so blobs can be regenerated on every mount.
//
// Exported instance folder (format version 1, read by gizmo-host's `data-gizmo-src`):
//
//   instances/<slug>/gizmo.json                  { version, engine: { id, wasm }, values,
//                                                  panel_columns, views: { slot: { kind, … } } }
//   instances/<slug>/engine/config.json          engine config ({} = none)
//   instances/<slug>/views/<slot>/view.svg       svg views: drawing …
//   instances/<slug>/views/<slot>/keyframes.json … and its keyframes
//   instances/<slug>/<source file>               instance editor sources (`sources` in gizmo.json)
//   instances/<slug>/index.html                  standalone page

import { viewEditorFor } from './registry.js';
import { liveSources } from './sources.js';

export const FORMAT_VERSION = 1;

export function newView(spec, kind = spec.kinds[0], slot = spec.id) {
  return { slot, channel: spec.id, kind, props: {}, assets: {} };
}

/** Default views for an engine: one of each view it offers (optional ones can be removed). */
export function composeDefaultViews(caps) {
  return caps.views.map((s) => newView(s));
}

export function newInstance(slug, engineId, caps, extra = {}) {
  return {
    slug,
    engineId,
    configText: '{}',
    values: {},
    layout: { columns: '' },
    views: caps ? composeDefaultViews(caps) : [],
    sources: [],
    sourceFiles: {},
    ...extra,
  };
}

/**
 * Reconcile an instance's views with (new) capabilities. Views whose channel the engine still
 * offers are kept (with a valid kind); the others are parked on the instance, and come back when
 * a later engine offers their channel again, so switching engines back and forth loses nothing.
 * Missing required views are added (optional ones too after an engine switch).
 */
export function reconcileViews(inst, caps, { addOptional = false } = {}) {
  const byId = new Map(caps.views.map((s) => [s.id, s]));
  const parked = (inst.parkedViews || []).filter((v) => !inst.views.some((x) => x.slot === v.slot));
  const kept = [];
  for (const v of [...inst.views, ...parked]) {
    const spec = byId.get(v.channel);
    if (spec && !kept.some((x) => x.slot === v.slot)) {
      if (!spec.kinds.includes(v.kind)) v.kind = spec.kinds[0];
      kept.push(v);
    }
  }
  inst.parkedViews = [...inst.views, ...parked].filter((v) => !kept.includes(v));
  for (const spec of caps.views) {
    if (spec.optional && !addOptional) continue;
    if (kept.some((v) => v.channel === spec.id)) continue;
    kept.push(newView(spec));
  }
  const order = (v) => caps.views.findIndex((s) => s.id === v.channel);
  inst.views = kept.sort((a, b) => order(a) - order(b));
}

export function uniqueSlot(inst, base) {
  let slot = base;
  let n = 2;
  while (inst.views.some((v) => v.slot === slot)) slot = `${base}_${n++}`;
  return slot;
}

/** Host manifest entry for one view, resolving assets through `urls`. */
export function viewManifest(view, urls) {
  const ed = viewEditorFor(view.kind);
  const entry = ed?.manifest ? ed.manifest(view, urls) : { kind: view.kind, ...view.props };
  if (view.channel && view.channel !== view.slot) entry.channel = view.channel;
  return entry;
}

/** Whether a view can be mounted as is (e.g. an svg view needs an SVG). */
export function viewReady(view) {
  const ed = viewEditorFor(view.kind);
  return ed?.ready ? ed.ready(view) : true;
}

/**
 * Build the figure DOM for an instance: panel views in `.gizmo-panels`, footer views (nav) after.
 * Returns { fig, views } where `views` is the host manifest's `views` object.
 */
export function buildFigure(inst, gid, urls) {
  const fig = document.createElement('figure');
  fig.className = 'gizmo';
  const panels = document.createElement('div');
  panels.className = 'gizmo-panels';
  if (inst.layout?.columns) panels.style.gridTemplateColumns = inst.layout.columns;
  const footer = [];
  const views = {};
  for (const view of inst.views) {
    if (!viewReady(view)) continue;
    const ed = viewEditorFor(view.kind);
    views[view.slot] = viewManifest(view, urls);
    const el = ed.createPanel(view, gid);
    if ((ed.placement || 'panel') === 'footer') footer.push(el);
    else panels.appendChild(el);
  }
  if (panels.childElementCount) fig.appendChild(panels);
  for (const el of footer) fig.appendChild(el);
  if (inst.caption && fig.childElementCount) {
    const cap = document.createElement('figcaption');
    cap.textContent = inst.caption;
    fig.appendChild(cap);
  }
  return { fig, views };
}

/** The `views` entry of gizmo.json: kind, channel and props; svg files live at fixed paths. */
function viewEntry(view) {
  const ed = viewEditorFor(view.kind);
  const entry = view.kind === 'svg' || !ed?.manifest ? { kind: view.kind, ...view.props } : ed.manifest(view, NO_URLS);
  if (view.channel && view.channel !== view.slot) entry.channel = view.channel;
  return entry;
}

const NO_URLS = { svg: () => null, keyframes: () => null };

/**
 * Site-root path of the engine module an export ships: `engines/<pkg>/pkg/<file>.js`. A plugin
 * engine's own `runtime` module if it has one, else the module Studio runs it in.
 */
export function enginePath(eng) {
  return eng.upload ? `engines/${eng.upload.dir}/pkg/${eng.upload.jsName}` : (eng.runtime || eng.wasm).replace(/^\.?\//, '');
}

/** Standalone page for an instance folder unpacked under `<site>/instances/<slug>/`. */
function indexHtml(inst) {
  const esc = (t) => String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${esc(inst.slug)}</title>
  <link rel="stylesheet" href="../../runtime/gizmo.css">
  <script type="module" src="../../runtime/gizmo-host.js"></script>
</head>
<body>
  <figure class="gizmo" data-gizmo-src="./"></figure>
</body>
</html>
`;
}

/**
 * Files of one exported instance folder (paths relative to it).
 */
export async function instanceFiles(inst, eng) {
  const files = [];
  const views = {};
  for (const view of inst.views) {
    const ed = viewEditorFor(view.kind);
    for (const f of (await ed?.exportFiles?.(view)) || []) files.push({ path: `views/${view.slot}/${f.name}`, data: f.data });
    views[view.slot] = viewEntry(view);
  }
  const sources = liveSources(inst);
  for (const src of sources) files.push({ path: src.file, data: inst.sourceFiles[src.file] });
  const manifest = {
    version: FORMAT_VERSION,
    engine: { id: eng.id, wasm: `../../${enginePath(eng)}` },
    ...(inst.caption ? { caption: inst.caption } : {}),
    ...(inst.layout?.columns ? { panel_columns: inst.layout.columns } : {}),
    ...(Object.keys(inst.values || {}).length ? { values: { ...inst.values } } : {}),
    views,
    ...(sources.length ? { sources: sources.map((s) => ({ ...s, roles: { ...s.roles }, generates: [...s.generates] })) } : {}),
  };
  return {
    manifest,
    files: [
      { path: 'gizmo.json', data: JSON.stringify(manifest, null, 2) + '\n' },
      { path: 'engine/config.json', data: inst.configText?.trim() ? inst.configText : '{}\n' },
      ...files,
      { path: 'index.html', data: indexHtml(inst) },
    ],
  };
}

async function fetchBytes(url) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return new Uint8Array(await r.arrayBuffer());
}

/**
 * Every file of a session .tar, with site-root paths: `runtime/` (gizmo-host.js, gizmo.css),
 * `engines/<pkg>/pkg/` (the engine's JS glue and WASM), and one `instances/<slug>/` per instance.
 * Unpacked into a site's gizmo folder, each instance's index.html works as is. With
 * `{ instancesOnly: true }`, just the `instances/` part (what a project folder keeps).
 */
export async function sessionFiles(instances, eng, { instancesOnly = false } = {}) {
  const files = [];
  for (const inst of instances) {
    const { files: f } = await instanceFiles(inst, eng);
    for (const x of f) files.push({ path: `instances/${safeSlug(inst.slug)}/${x.path}`, data: x.data });
  }
  if (instancesOnly) return files;
  const js = enginePath(eng);
  const wasm = js.replace(/\.js$/, '_bg.wasm');
  if (eng.upload) {
    files.push({ path: js, data: eng.upload.jsText }, { path: wasm, data: eng.upload.wasmBytes });
  } else {
    files.push({ path: js, data: await fetchBytes(js) }, { path: wasm, data: await fetchBytes(wasm) });
  }
  files.push(
    { path: 'runtime/gizmo-host.js', data: await fetchBytes(new URL('../gizmo-host.js', import.meta.url)) },
    { path: 'runtime/gizmo.css', data: await fetchBytes(new URL('../gizmo.css', import.meta.url)) }
  );
  return files;
}

/**
 * Read a session .tar (as exported) back: `{ engineId, engineFiles, instances }`, instances
 * sorted by slug; gizmo.json holds everything Studio needs.
 */
export function readSessionTar(entries) {
  const dec = new TextDecoder();
  const text = (p) => (entries.has(p) ? dec.decode(entries.get(p)) : null);
  const slugs = [...new Set([...entries.keys()].map((p) => p.match(/^instances\/([^/]+)\/gizmo\.json$/)?.[1]).filter(Boolean))];
  if (!slugs.length) throw new Error('No instances/<slug>/gizmo.json in the archive');
  const found = slugs.map((slug) => {
    const base = `instances/${slug}/`;
    const manifest = JSON.parse(text(`${base}gizmo.json`));
    if (manifest.version !== FORMAT_VERSION) throw new Error(`${slug}: gizmo.json version ${manifest.version}, expected ${FORMAT_VERSION}`);
    const views = Object.entries(manifest.views || {}).map(([slot, { kind, channel, ...props }]) => ({ slot, channel: channel || slot, kind, props }));
    for (const v of views) {
      v.assets = {};
      if (v.kind === 'svg') {
        const svg = text(`${base}views/${v.slot}/view.svg`);
        const kf = text(`${base}views/${v.slot}/keyframes.json`);
        if (svg) v.assets.svg = svg;
        if (kf) v.assets.keyframes = kf;
      }
    }
    const config = text(`${base}engine/config.json`);
    const sources = manifest.sources || [];
    const sourceFiles = {};
    for (const s of sources) {
      const t = text(`${base}${s.file}`);
      if (t == null) throw new Error(`${slug}: missing source file ${s.file}`);
      sourceFiles[s.file] = t;
    }
    return {
      engineId: manifest.engine.id,
      wasmPath: manifest.engine.wasm.replace(/^(\.\.\/)+/, ''),
      inst: {
        slug,
        engineId: manifest.engine.id,
        configText: config && config.trim() !== '{}' ? config : '',
        caption: manifest.caption || '',
        values: manifest.values || {},
        layout: { columns: manifest.panel_columns || '' },
        views,
        sources,
        sourceFiles,
      },
    };
  });
  found.sort((a, b) => a.inst.slug.localeCompare(b.inst.slug));
  const engineId = found[0].engineId;
  if (found.some((f) => f.engineId !== engineId)) throw new Error('All instances of a session must use one engine');
  const js = found[0].wasmPath;
  const wasm = js.replace(/\.js$/, '_bg.wasm');
  const engineFiles = entries.has(js) && entries.has(wasm) ? { path: js, jsText: dec.decode(entries.get(js)), wasmBytes: entries.get(wasm) } : null;
  return { engineId, engineFiles, instances: found.map((f) => f.inst) };
}

export function safeSlug(s) {
  return (s || 'gizmo').replace(/[^a-zA-Z0-9_-]/g, '-');
}

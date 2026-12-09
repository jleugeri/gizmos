// Instance sources: files an instance editor plugin owns (`gizmo.json` `sources`), and the
// instance files it generates from them. See docs/plugins.md.
//
//   inst.sources      [{ editor, file, roles: { role: slot }, generates: [path] }]
//   inst.sourceFiles  { file: text }
//
// Generated files are derived: Studio fills them in from the editor's output and shows them
// read-only; replacing them means replacing the source, or detaching it first.

import { backend } from './backend.js';

/** The source that generates `path` (relative to the instance), if any. */
export function ownerOf(inst, path) {
  return (inst.sources || []).find((s) => s.generates.includes(path)) || null;
}

/** The source that generates an svg view's drawing. */
export function viewSource(inst, slot) {
  return ownerOf(inst, `views/${slot}/view.svg`) || ownerOf(inst, `views/${slot}/keyframes.json`);
}

/** Label of an installed editor, or its id. */
export async function editorLabel(id) {
  const p = (await backend()).plugins.find((x) => x.id === id);
  return p?.label || id;
}

/**
 * The installed instance editor that takes a file named `name` as its source (`source.suffix`;
 * the longest match wins): `{ id, label, works_on, source }`, or null.
 */
export async function sourceEditorFor(name) {
  const lower = name.toLowerCase();
  const eds = (await backend()).plugins.flatMap((p) =>
    p.roles
      .filter((r) => r.role === 'instance_editor' && lower.endsWith(r.source.suffix.toLowerCase()))
      .map((r) => ({ id: p.id, label: p.label, works_on: r.works_on, source: r.source }))
  );
  return eds.sort((a, b) => b.source.suffix.length - a.source.suffix.length)[0] || null;
}

/**
 * Attach editor `ed` to `inst`: a slot for each of its view roles (`pick(kind)` chooses the view),
 * and the source path for those slots. Throws if the instance is not of the editor's type.
 */
export function attachEditor(ed, inst, pick) {
  const engines = ed.works_on.engines || [];
  if (engines.length && !engines.some((e) => e.id === inst.engineId)) {
    throw new Error(`${ed.label} works with ${engines.map((e) => e.id).join(', ')}, not ${inst.engineId}`);
  }
  const roles = {};
  for (const { role, kind } of ed.works_on.views || []) {
    const v = pick(kind);
    if (!v) throw new Error(`${ed.label} needs a ${kind} view`);
    roles[role] = v.slot;
  }
  const file = ed.source.path.replace(/\{(\w+)\}/g, (_, r) => roles[r] ?? r);
  return { editor: ed.id, file, roles };
}

/** Put generated files into the instance: svg view drawings and the engine config. */
function applyGenerated(inst, files) {
  for (const [path, text] of Object.entries(files)) {
    const m = path.match(/^views\/([^/]+)\/(view\.svg|keyframes\.json)$/);
    const view = m && inst.views.find((v) => v.slot === m[1]);
    if (view) {
      view.assets = { ...view.assets, [m[2] === 'view.svg' ? 'svg' : 'keyframes']: text };
      delete view.assets[m[2] === 'view.svg' ? 'svgUrl' : 'keyframesUrl'];
    } else if (path === 'engine/config.json') {
      inst.configText = text;
    } else {
      throw new Error(`Studio cannot hold the generated file ${path} yet`);
    }
  }
}

/**
 * Set (or replace) the source `file` of `editor`, attached with `roles`, and regenerate. Any
 * other source generating the same files is dropped. Throws if the editor fails.
 */
export async function setSource(inst, { editor, file, roles }, text) {
  const files = await (await backend()).generate(editor, roles, text);
  const generates = Object.keys(files).sort();
  applyGenerated(inst, files);
  inst.sources = (inst.sources || []).filter((s) => s.file !== file && !s.generates.some((g) => generates.includes(g)));
  inst.sourceFiles = Object.fromEntries(Object.entries(inst.sourceFiles || {}).filter(([f]) => inst.sources.some((s) => s.file === f)));
  inst.sources.push({ editor, file, roles: { ...roles }, generates });
  inst.sourceFiles[file] = text;
}

/** Stop deriving files from `src`: its generated files stay as plain files, the source goes. */
export function detachSource(inst, src) {
  inst.sources = (inst.sources || []).filter((s) => s !== src);
  if (inst.sourceFiles) delete inst.sourceFiles[src.file];
}

/** Drop sources attached to (or generating into) a removed view. */
export function dropSourcesForSlot(inst, slot) {
  for (const s of [...(inst.sources || [])]) {
    if (Object.values(s.roles || {}).includes(slot) || s.generates.some((g) => g.startsWith(`views/${slot}/`))) detachSource(inst, s);
  }
}

/** Sources whose views all still exist (what gets written to gizmo.json). */
export function liveSources(inst) {
  const slots = new Set(inst.views.map((v) => v.slot));
  return (inst.sources || []).filter(
    (s) =>
      inst.sourceFiles?.[s.file] != null &&
      Object.values(s.roles || {}).every((slot) => slots.has(slot)) &&
      s.generates.every((g) => !g.startsWith('views/') || slots.has(g.split('/')[1]))
  );
}

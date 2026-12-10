// Where Studio's gizmo packages come from (docs/packages.md): compiled into Studio's module,
// uploaded (a wasm-pack folder as .tar), or loaded from a URL. Each is a module exporting the
// `package_*` functions of `gizmo_package::export!`, wrapped the same way:
//
//   src.key, src.label, src.origin          'studio' | 'upload' | 'url'
//   src.manifests                           [Manifest]
//   src.example(id, example)                an example's instance document (object), or null
//   src.resolve(id, doc, assets)            { ok: doc with adapted blocks filled in } | { issues }
//   src.validate(id, doc, assets)           [Issue]
//   src.generate(id, doc, assets)           { ok: Map path → Uint8Array } | { issues: [Issue] }
//   src.interface(id, doc, assets)          { ok: Interface } | { issues }
//   src.editors                             [{ id, label, types, module, moduleUrl, wasm }]

import { loadWasmFromBlobs, registerWasmModule } from '../gizmo-host.js';

/** Studio's own module: the packages it has built in, built next to this page by a Studio's build (gizmo-studio's scripts/build.sh). */
export const STUDIO_MODULE_URL = new URL('../engines/studio/pkg/gizmo_studio.js', import.meta.url).href;
// The same packages without their editors, which Studio exports with published figures.
/** The module Studio exports with a gizmo's figures: that gizmo alone, only what a page runs. */
export const studioExportUrl = (id) => new URL(`../engines/studio/runtime/${id}/gizmo_runtime.js`, import.meta.url).href;

export const CONTRACT = 2;

const json = (s) => JSON.parse(s);
const issuesOf = (e) => {
  try {
    const v = JSON.parse(typeof e === 'string' ? e : e?.message || String(e));
    if (Array.isArray(v)) return v;
  } catch {}
  return [{ severity: 'error', at: '', message: typeof e === 'string' ? e : e?.message || String(e) }];
};

function wrap(mod, key, label, origin) {
  if (typeof mod.package_manifests !== 'function') throw new Error(`${label}: not a gizmo package module`);
  const contract = mod.package_contract();
  if (contract !== CONTRACT) throw new Error(`${label}: package contract ${contract}, this Studio speaks ${CONTRACT}`);
  return {
    key,
    label,
    origin,
    module: mod,
    manifests: json(mod.package_manifests()),
    // Editors the packages bring: copied next to the module (`<module dir>/../editors/<id>/`, by
    // a Studio's build). Each is a module Studio imports (`moduleUrl`) and gives the
    // package module (`wasm`).
    editors:
      typeof mod.package_editors === 'function' && origin !== 'upload'
        ? json(mod.package_editors()).map((e) => ({ ...e, moduleUrl: new URL(`../editors/${e.id}/${e.module}`, key).href, wasm: mod }))
        : [],
    /** Package `id`'s drawing `name` of `value` (an SVG document); throws what it says. */
    draw(id, name, value) {
      if (typeof mod.package_draw !== 'function') throw new Error(`${label}: its module draws nothing`);
      return mod.package_draw(id, name, JSON.stringify(value));
    },
    example(id, example) {
      const d = typeof mod.package_example === 'function' ? mod.package_example(id, example) : null;
      return d == null ? null : json(d);
    },
    validate: (id, doc, assets) => json(mod.package_validate(id, JSON.stringify(doc), assets)),
    generate(id, doc, assets) {
      try {
        return { ok: mod.package_generate(id, JSON.stringify(doc), assets) };
      } catch (e) {
        return { issues: issuesOf(e) };
      }
    },
    interface(id, doc, assets) {
      try {
        return { ok: json(mod.package_interface(id, JSON.stringify(doc), assets)) };
      } catch (e) {
        return { issues: issuesOf(e) };
      }
    },
    resolve(id, doc, assets) {
      try {
        return { ok: json(mod.package_resolve(id, JSON.stringify(doc), assets)) };
      } catch (e) {
        return { issues: issuesOf(e) };
      }
    },
  };
}

/** The packages compiled into Studio's module (none if it has no `export!`). */
export async function studioPackages() {
  let mod;
  try {
    mod = await import(STUDIO_MODULE_URL);
  } catch (e) {
    throw new Error(`no module at ${STUDIO_MODULE_URL} (this page is Studio's page alone: a Studio's build, e.g. gizmo-studio's scripts/build.sh, adds its module): ${e.message || e}`);
  }
  try {
    await mod.default();
  } catch (e) {
    throw new Error(`its module failed to start (a stale cached file? reload without the cache): ${e.message || e}`);
  }
  if (typeof mod.package_manifests !== 'function') throw new Error('its module has no packages (no `gizmo_package::export!`)');
  registerWasmModule(STUDIO_MODULE_URL, mod);
  return { ...wrap(mod, STUDIO_MODULE_URL, 'Studio', 'studio'), exportUrl: studioExportUrl };
}

/** A package module at `url` (wasm-pack `--target web` output; CORS must allow Studio). */
export async function urlPackages(url) {
  const href = new URL(url, location.href).href;
  const mod = await import(href);
  await mod.default();
  registerWasmModule(href, mod);
  return wrap(mod, href, new URL(href).host + new URL(href).pathname, 'url');
}

/** An uploaded wasm-pack folder: `files` Map name → bytes (one `*_bg.wasm` and its `.js`). */
export async function uploadedPackages(name, files) {
  const wasmName = [...files.keys()].find((f) => f.endsWith('_bg.wasm'));
  if (!wasmName) throw new Error(`${name}: no *_bg.wasm in it`);
  const jsName = wasmName.replace(/_bg\.wasm$/, '.js');
  const js = files.get(jsName);
  if (!js) throw new Error(`${name}: no ${jsName.split('/').pop()} next to ${wasmName.split('/').pop()}`);
  const key = `upload://${name}`;
  const mod = await loadWasmFromBlobs(key, new TextDecoder().decode(js), files.get(wasmName));
  const src = wrap(mod, key, name, 'upload');
  src.files = { js: { name: jsName.split('/').pop(), data: js }, wasm: { name: wasmName.split('/').pop(), data: files.get(wasmName) } };
  return src;
}

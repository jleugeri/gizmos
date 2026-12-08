// Gizmo Studio registries: engines, engine editors, view editors, and capability lookup.
//
// The shell never branches on an engine id or a view kind. Engines describe themselves through
// `capabilities` (views, params, actions, readouts) and per-engine/per-kind editors plug in here.

import { probeCapabilities, getMountedGizmo } from '../gizmo-host.js';

const PLAYER = 'engines/player/pkg/site_wasm.js';

/**
 * Built-in engines: id (the gizmo type), label, WASM glue, and the demo used the first time an
 * instance switches to the engine: `config` (text) or `configUrl`, and per-view `assets` / `props`.
 */
const INVERTER = { svgUrl: 'assets/cmos-inverter.svg', keyframesUrl: 'assets/cmos-inverter.keyframes.json' };

export const BUILTIN_ENGINES = [
  {
    id: 'keyframe-inspector',
    label: 'Direct Input',
    wasm: PLAYER,
    demo: {
      slug: 'cmos-inverter',
      config: JSON.stringify({ units: { 'v(x)': 'V', 'i(Mp:d)': 'mA' } }, null, 2),
      views: { schema: { assets: INVERTER } },
    },
  },
  {
    id: 'fsm',
    label: 'State Machine',
    wasm: PLAYER,
    demo: {
      slug: 'cmos-inverter-states',
      config: JSON.stringify(
        {
          initial: 'low',
          transition_s: 0.3,
          states: {
            low: { label: 'Input low', caption: 'x is low, so y is pulled high.', set: { 'v(x)': { op: '=', value: 0 } }, transitions: { raise_x: { to: 'high' } } },
            high: { label: 'Input high', caption: 'x is high, so y is pulled low.', set: { 'v(x)': { op: '=', value: 1 } }, transitions: { lower_x: { to: 'low' } } },
          },
        },
        null,
        2
      ),
      views: { schema: { assets: INVERTER } },
    },
  },
  {
    id: 'trace-player',
    label: 'Trace Player',
    wasm: PLAYER,
    demo: {
      slug: 'cmos-inverter-trace', configUrl: 'assets/cmos-inverter.trace.json', views: { schema: { assets: INVERTER } } },
  },
  {
    id: 'dpc-svg',
    label: 'Dendrites',
    wasm: 'engines/dpc-svg/pkg/site_wasm.js',
    demo: {
      slug: 'dpc-sequence',
      configUrl: 'assets/dpc-sequence1.network.json',
      views: { schema: { assets: { svgUrl: 'assets/dpc-sequence1-neuron.svg', keyframesUrl: 'assets/dpc-sequence1-neuron.keyframes.json' } } },
    },
  },
  // Not offered yet (still being worked out): dpc, arm2d, domain-color, wave2d, scatter (their
  // WASM and gallery demos remain); stepper is superseded by fsm `sequence`.
];

// ---------------------------------------------------------------------------
// Editors
// ---------------------------------------------------------------------------

const engineEditors = new Map();
const viewEditors = new Map();

/**
 * Register an editor for one engine id. Shape (all optional):
 *   label                       – section title
 *   render(container, ctx)      – build the engine-specific sidebar UI
 *   importFile(file, ctx)       – claim a dropped file; return true if handled
 */
export function registerEngineEditor(engineId, editor) {
  engineEditors.set(engineId, editor);
}

export function engineEditorFor(engineId) {
  return engineEditors.get(engineId) || null;
}

export function allEngineEditors() {
  return [...engineEditors.entries()];
}

/**
 * Register an editor for one view kind. Shape:
 *   label
 *   createPanel(view, gid)       – the DOM element the host mounts the view into
 *   manifest(view, urls)         – the host manifest entry for this view (`urls.svg(view)` etc.)
 *   exportFiles(view)            – [{ name, data }] written to views/<slot>/ (optional)
 *   render(container, ctx)       – the view's settings UI (optional)
 *   placement                    – 'panel' (default, inside .gizmo-panels) or 'footer'
 */
export function registerViewEditor(kind, editor) {
  viewEditors.set(kind, editor);
}

export function viewEditorFor(kind) {
  return viewEditors.get(kind) || viewEditors.get('*');
}

// ---------------------------------------------------------------------------
// Capabilities
// ---------------------------------------------------------------------------

// Pre-ViewSpec engines list views as bare ids; their kind is inferred from the conventional name.
const LEGACY_VIEW_KINDS = {
  schema: 'svg',
  arm: 'svg',
  activity: 'timeline',
  nav: 'nav',
  main: 'gpu',
  plot: 'gpu',
};

function normalizeView(v) {
  if (typeof v === 'string') {
    return { id: v, label: v, kinds: [LEGACY_VIEW_KINDS[v] || 'svg'], optional: false, multiple: false };
  }
  return {
    id: v.id,
    label: v.label || v.id,
    kinds: Array.isArray(v.kinds) && v.kinds.length ? v.kinds : [LEGACY_VIEW_KINDS[v.id] || 'svg'],
    optional: Boolean(v.optional),
    multiple: Boolean(v.multiple),
  };
}

/** Accept capabilities in any supported shape and return a complete, uniform object. */
/** Keep the first entry per id (a config action may reuse a built-in id such as `reset`). */
const uniqueById = (list) => list.filter((x, i) => list.findIndex((y) => y.id === x.id) === i);

export function normalizeCapabilities(caps) {
  const c = caps || {};
  return {
    views: (c.views || []).map(normalizeView),
    params: uniqueById(c.params || []),
    actions: uniqueById(c.actions || []),
    readouts: uniqueById((c.readouts || []).map((r) => (typeof r === 'string' ? { id: r, label: r, kind: 'text' } : r))),
  };
}

const capsCache = new Map();

/**
 * Capabilities for an engine, probed from its WASM module (no mount needed). Falls back to the
 * views of a live mount, then to `eng.views` (legacy uploads), then to one svg + one nav slot.
 */
export async function capabilitiesFor(eng, liveKey = null) {
  const cacheKey = `${eng.id}@${eng.wasm}`;
  if (capsCache.has(cacheKey)) return capsCache.get(cacheKey);
  let caps = null;
  try {
    caps = await probeCapabilities(eng.id, eng.wasm);
  } catch (err) {
    console.warn(`[studio] capability probe failed for ${eng.id}:`, err);
  }
  if (!caps && liveKey) caps = getMountedGizmo(liveKey)?.capabilities || null;
  if (!caps || !caps.views || caps.views.length === 0) {
    caps = { ...(caps || {}), views: eng.views || ['schema', 'nav'] };
  }
  const norm = normalizeCapabilities(caps);
  capsCache.set(cacheKey, norm);
  return norm;
}

export function forgetCapabilities(eng) {
  capsCache.delete(`${eng.id}@${eng.wasm}`);
}

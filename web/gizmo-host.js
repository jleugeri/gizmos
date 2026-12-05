const SVG_NS = 'http://www.w3.org/2000/svg';

let wasmModuleUrl = null;
let wasmModulePromise = null;
let gpuSupportPromise = null;
const activeInstances = new Set();
const registeredManifests = new Map();
let printHooksInstalled = false;

/** Override the WASM JS glue URL (defaults to `./pkg/site_wasm.js` or `<meta name="gizmo-wasm">`). */
export function setWasmUrl(url) {
  wasmModuleUrl = new URL(url, document.baseURI).href;
}

/**
 * Register a central manifest for a gizmo instance (e.g. `'dpc-svg#seq'`).
 * `manifest` can be `{ config, export, zoom, poster, views: { [viewId]: { svg, keyframes, ... } } }`
 * or a URL string pointing to a JSON manifest file.
 */
export function defineGizmo(id, manifest) {
  registeredManifests.set(String(id).trim(), manifest);
}

/** Format a number with SI prefixes. */
export function formatSI(val, unit = '') {
  if (!Number.isFinite(val)) return '—';
  if (Math.abs(val) < 1e-12) return `0${unit ? ' ' + unit : ''}`;
  const abs = Math.abs(val);
  if (abs >= 1e-2 && abs < 1e4 && !unit) {
    const digits = abs >= 100 ? 0 : abs >= 10 ? 1 : 2;
    return Number(val.toFixed(digits)).toString();
  }
  const prefixes = [
    [1e12, 'T'],
    [1e9, 'G'],
    [1e6, 'M'],
    [1e3, 'k'],
    [1, ''],
    [1e-3, 'm'],
    [1e-6, 'µ'],
    [1e-9, 'n'],
    [1e-12, 'p'],
  ];
  for (const [scale, sym] of prefixes) {
    if (abs >= scale * 0.999) {
      const scaled = val / scale;
      const digits = Math.abs(scaled) >= 100 ? 0 : Math.abs(scaled) >= 10 ? 1 : 2;
      return `${Number(scaled.toFixed(digits))}${sym}${unit}`;
    }
  }
  return `${val.toExponential(1)}${unit}`;
}

function niceStep(span, targetTicks = 6) {
  if (!(span > 0) || !Number.isFinite(span)) return 1;
  const raw = span / Math.max(2, targetTicks);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const nice = norm <= 1.5 ? 1 : norm <= 3 ? 2 : norm <= 7 ? 5 : 10;
  return nice * mag;
}

function generateTicks(min, max, targetTicks = 6, isLog = false) {
  if (isLog) {
    const lo = Math.ceil(Math.log10(Math.max(min, 1e-18)));
    const hi = Math.floor(Math.log10(Math.max(max, 1e-17)));
    const step = Math.max(1, Math.ceil((hi - lo) / targetTicks));
    const ticks = [];
    for (let e = lo; e <= hi; e += step) ticks.push(10 ** e);
    return ticks;
  }
  const step = niceStep(max - min, targetTicks);
  const first = Math.ceil(min / step) * step;
  const ticks = [];
  for (let v = first; v <= max + step * 1e-6; v += step) {
    ticks.push(Math.abs(v) < step * 1e-9 ? 0 : v);
    if (ticks.length > 32) break;
  }
  return ticks;
}

function svgEl(tag, attrs = {}, text = '') {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  if (text) el.textContent = text;
  return el;
}

// ---------------------------------------------------------------------------
// Thin SVG Applier (applies Rust-evaluated Frame diffs to SVG DOM attributes)
// ---------------------------------------------------------------------------

function isTransformObj(v) {
  return v !== null && typeof v === 'object' && !Array.isArray(v);
}

function formatTransform2D(tr) {
  const parts = [];
  if (Math.abs(tr.tx) > 1e-4 || Math.abs(tr.ty) > 1e-4) {
    parts.push(`translate(${tr.tx.toFixed(2)},${tr.ty.toFixed(2)})`);
  }
  const hasPivot = Math.abs(tr.px) > 1e-4 || Math.abs(tr.py) > 1e-4;
  if (hasPivot) parts.push(`translate(${tr.px.toFixed(2)},${tr.py.toFixed(2)})`);
  if (Math.abs(tr.rot) > 1e-4) parts.push(`rotate(${tr.rot.toFixed(2)})`);
  if (Math.abs(tr.sx - 1) > 1e-4 || Math.abs(tr.sy - 1) > 1e-4) {
    parts.push(`scale(${tr.sx.toFixed(3)},${tr.sy.toFixed(3)})`);
  }
  if (hasPivot) parts.push(`translate(${(-tr.px).toFixed(2)},${(-tr.py).toFixed(2)})`);
  return parts.join(' ');
}

function formatSvgAttr(attr, val, template) {
  if (attr === 'transform' && isTransformObj(val)) {
    return formatTransform2D(val);
  }
  if (
    (attr === 'fill' || attr === 'stroke' || attr === 'stop-color') &&
    Array.isArray(val) &&
    (val.length === 3 || val.length === 4)
  ) {
    const r = Math.round(Math.min(1, Math.max(0, val[0])) * 255);
    const g = Math.round(Math.min(1, Math.max(0, val[1])) * 255);
    const b = Math.round(Math.min(1, Math.max(0, val[2])) * 255);
    const a = val.length === 4 ? Math.min(1, Math.max(0, val[3])) : 1;
    return `rgba(${r},${g},${b},${a.toFixed(3)})`;
  }
  if (template && Array.isArray(val)) {
    let i = 0;
    return template.replace(/\{\}/g, () => (i < val.length ? val[i++].toFixed(2) : '0'));
  }
  if (template && typeof val === 'number') {
    return template.replace(/\{\}/g, () => Math.round(val).toString());
  }
  if (typeof val === 'number') {
    return val.toFixed(3);
  }
  return String(val);
}

/** Cache `#id` lookups and apply evaluated `(key, value)` pairs from Rust to an SVG subtree. */
function createSvgApplier(svgRoot, formatTemplates) {
  const templates = formatTemplates || {};
  const elCache = new Map();

  function getEl(id) {
    if (!elCache.has(id)) {
      elCache.set(id, svgRoot.querySelector(`#${CSS.escape(id)}`));
    }
    return elCache.get(id);
  }

  return {
    apply(values) {
      for (const [key, val] of Object.entries(values)) {
        const dot = key.lastIndexOf('.');
        if (dot <= 0) continue;
        const el = getEl(key.slice(0, dot));
        if (!el) continue;
        const attr = key.slice(dot + 1);
        const formatted = formatSvgAttr(attr, val, templates[key]);
        if (attr === 'text') {
          el.textContent = formatted;
        } else {
          el.setAttribute(attr, formatted);
        }
      }
    },
  };
}

async function checkWebGpuSupport() {
  if (!gpuSupportPromise) {
    gpuSupportPromise = (async () => {
      if (!('gpu' in navigator) || !navigator.gpu) {
        return { ok: false, reason: 'WebGPU is not supported in this browser.' };
      }
      try {
        const adapter = await navigator.gpu.requestAdapter();
        if (!adapter) {
          return { ok: false, reason: 'No compatible WebGPU adapter was found.' };
        }
        return { ok: true, reason: '' };
      } catch (err) {
        return { ok: false, reason: `WebGPU initialization failed: ${err?.message || err}` };
      }
    })();
  }
  return gpuSupportPromise;
}

function loadWasmModule() {
  if (!wasmModulePromise) {
    wasmModulePromise = (async () => {
      const metaUrl = document.querySelector('meta[name="gizmo-wasm"]')?.getAttribute('content');
      const url =
        wasmModuleUrl ||
        (metaUrl ? new URL(metaUrl, document.baseURI).href : new URL('./pkg/site_wasm.js', import.meta.url).href);
      const mod = await import(url);
      await mod.default();
      return mod;
    })();
  }
  return wasmModulePromise;
}

function renderFallback(stage, poster, reason) {
  const box = document.createElement('div');
  box.className = 'gizmo-fallback';
  if (poster) {
    const img = document.createElement('img');
    img.src = poster;
    img.alt = 'Interactive figure fallback';
    box.appendChild(img);
  }
  const note = document.createElement('div');
  note.className = 'gizmo-fallback-note';
  note.textContent = poster
    ? `Static preview shown (${reason})`
    : `${reason} Try Chrome, Edge, or Safari with WebGPU enabled.`;
  box.appendChild(note);
  stage.appendChild(box);
}

function installPrintHooks() {
  if (printHooksInstalled) return;
  printHooksInstalled = true;
  window.addEventListener('beforeprint', () => {
    for (const inst of activeInstances) inst.capturePrintSnapshot();
  });
  window.addEventListener('afterprint', () => {
    for (const inst of activeInstances) inst.clearPrintSnapshot();
  });
}

function renderOverlayAxes(axesLayer, crosshairLayer, width, height, bounds, opts) {
  axesLayer.replaceChildren();
  crosshairLayer.replaceChildren();
  if (!bounds || width < 40 || height < 40) return null;

  const { x_min, x_max, y_min, y_max } = bounds;
  if (!(x_max > x_min) || !(y_max > y_min)) return null;

  const mapX = (x) =>
    opts.xLog
      ? ((Math.log10(x) - Math.log10(x_min)) / (Math.log10(x_max) - Math.log10(x_min))) * width
      : ((x - x_min) / (x_max - x_min)) * width;
  const mapY = (y) =>
    opts.yLog
      ? height - ((Math.log10(y) - Math.log10(y_min)) / (Math.log10(y_max) - Math.log10(y_min))) * height
      : height - ((y - y_min) / (y_max - y_min)) * height;

  const xTicks = generateTicks(x_min, x_max, Math.max(4, Math.floor(width / 95)), opts.xLog);
  const yTicks = generateTicks(y_min, y_max, Math.max(4, Math.floor(height / 75)), opts.yLog);

  for (const xt of xTicks) {
    const px = mapX(xt);
    if (px < 1 || px > width - 1) continue;
    const isZero = !opts.xLog && Math.abs(xt) < 1e-7;
    axesLayer.appendChild(
      svgEl('line', {
        x1: px.toFixed(1),
        y1: 0,
        x2: px.toFixed(1),
        y2: height,
        class: isZero ? 'gizmo-axis-zero' : 'gizmo-grid-line',
      })
    );
    if (px > 26 && px < width - 22) {
      axesLayer.appendChild(
        svgEl(
          'text',
          {
            x: px.toFixed(1),
            y: (height - 7).toFixed(1),
            'text-anchor': 'middle',
            class: 'gizmo-tick-label',
          },
          formatSI(xt, opts.xUnit)
        )
      );
    }
  }

  for (const yt of yTicks) {
    const py = mapY(yt);
    if (py < 1 || py > height - 1) continue;
    const isZero = !opts.yLog && Math.abs(yt) < 1e-7;
    axesLayer.appendChild(
      svgEl('line', {
        x1: 0,
        y1: py.toFixed(1),
        x2: width,
        y2: py.toFixed(1),
        class: isZero ? 'gizmo-axis-zero' : 'gizmo-grid-line',
      })
    );
    const minYLabelClearance = opts.yLabel ? 28 : 16;
    if (py > minYLabelClearance && py < height - 20) {
      axesLayer.appendChild(
        svgEl(
          'text',
          {
            x: 7,
            y: (py + 3.5).toFixed(1),
            'text-anchor': 'start',
            class: 'gizmo-tick-label',
          },
          formatSI(yt, opts.yUnit)
        )
      );
    }
  }

  if (opts.xLabel) {
    axesLayer.appendChild(
      svgEl(
        'text',
        {
          x: (width - 8).toFixed(1),
          y: (height - 22).toFixed(1),
          'text-anchor': 'end',
          class: 'gizmo-axis-title',
        },
        opts.xLabel
      )
    );
  }
  if (opts.yLabel) {
    axesLayer.appendChild(
      svgEl(
        'text',
        {
          x: 8,
          y: 16,
          'text-anchor': 'start',
          class: 'gizmo-axis-title',
        },
        opts.yLabel
      )
    );
  }

  const crossV = svgEl('line', {
    x1: 0,
    y1: 0,
    x2: 0,
    y2: height,
    class: 'gizmo-crosshair',
    visibility: 'hidden',
  });
  const crossH = svgEl('line', {
    x1: 0,
    y1: 0,
    x2: width,
    y2: 0,
    class: 'gizmo-crosshair',
    visibility: 'hidden',
  });
  crosshairLayer.appendChild(crossV);
  crosshairLayer.appendChild(crossH);
  return { crossV, crossH };
}

// ---------------------------------------------------------------------------
// Instance Discovery & Multi-View Mounting
//
// `data-gizmo="type#id"` links arbitrary elements across the page to one
// shared Rust GizmoHandle; `data-gizmo="type"` (without `#id`) scopes an
// instance to that element and its descendants. Both SVG panels and WebGPU
// canvas stages attach uniformly via `data-view="<id>"`.
// ---------------------------------------------------------------------------

function collectGizmoGroups(root) {
  const groups = new Map();
  let anonCounter = 0;

  for (const el of root.querySelectorAll('[data-gizmo]')) {
    if (el.dataset.gizmoMounted === 'true') continue;
    const raw = (el.dataset.gizmo || '').trim();
    if (!raw) continue;
    const hash = raw.indexOf('#');
    const type = (hash >= 0 ? raw.slice(0, hash) : raw).trim();
    if (!type) continue;
    const key = hash >= 0 ? raw : `__anon_${++anonCounter}`;
    let group = groups.get(key);
    if (!group) {
      group = { key, type, roots: [], rootsSet: new Set() };
      groups.set(key, group);
    }
    group.roots.push(el);
    group.rootsSet.add(el);
  }
  return Array.from(groups.values());
}

function queryInGroup(group, selector) {
  const found = [];
  const seen = new Set();
  const addIfOwned = (el) => {
    if (seen.has(el)) return;
    const owner = el.closest('[data-gizmo]');
    if (!owner || !group.rootsSet.has(owner)) return;
    seen.add(el);
    found.push(el);
  };
  for (const r of group.roots) {
    if (r.matches(selector)) addIfOwned(r);
    for (const child of r.querySelectorAll(selector)) addIfOwned(child);
  }
  return found;
}

async function resolveManifest(group) {
  let merged = {};
  const mergeObj = (src) => {
    if (!src || typeof src !== 'object') return;
    const prevViews = merged.views || {};
    const nextViews = src.views || {};
    merged = { ...merged, ...src, views: { ...prevViews, ...nextViews } };
  };

  const reg = registeredManifests.get(group.key);
  if (typeof reg === 'string') {
    const resp = await fetch(reg);
    if (resp.ok) mergeObj(await resp.json());
  } else if (reg && typeof reg === 'object') {
    mergeObj(reg);
  }

  for (const r of group.roots) {
    if (r.tagName === 'SCRIPT' && r.type === 'application/json') {
      try {
        if (r.dataset.manifest) {
          const resp = await fetch(r.dataset.manifest);
          if (resp.ok) mergeObj(await resp.json());
        } else if (r.textContent.trim()) {
          mergeObj(JSON.parse(r.textContent));
        }
      } catch (err) {
        console.warn(`[gizmo:${group.type}] Invalid JSON manifest:`, err);
      }
    } else if (r.dataset.manifest) {
      try {
        const resp = await fetch(r.dataset.manifest);
        if (resp.ok) mergeObj(await resp.json());
      } catch (err) {
        console.warn(`[gizmo:${group.type}] Failed to fetch manifest:`, err);
      }
    }
  }
  return merged;
}

async function mountGizmoGroup(group) {
  for (const r of group.roots) r.dataset.gizmoMounted = 'true';

  const name = group.type;
  const manifest = await resolveManifest(group);
  const viewsManifest = manifest.views || {};

  const candidateViewEls = queryInGroup(group, '.gizmo-stage, [data-view]').filter(
    (el) => el.tagName !== 'SCRIPT'
  );
  const gpuViewEls = [];
  const svgSpecs = [];
  for (const el of candidateViewEls) {
    const viewId = el.dataset.view || 'main';
    const vCfg = viewsManifest[viewId] || {};
    if (el.querySelector('.gizmo-canvas') !== null) {
      gpuViewEls.push({ el, viewId, vCfg });
    } else {
      const svgUrl = el.dataset.svg || vCfg.svg;
      if (svgUrl) {
        svgSpecs.push({
          el,
          viewId,
          svgUrl,
          keyframesUrl: el.dataset.keyframes || vCfg.keyframes || null,
          vCfg,
        });
      }
    }
  }

  if (gpuViewEls.length === 0 && svgSpecs.length === 0) return;

  const poster =
    manifest.poster || group.roots.find((r) => r.dataset.poster)?.dataset.poster || '';
  if (gpuViewEls.length > 0) {
    const support = await checkWebGpuSupport();
    if (!support.ok) {
      for (const { el } of gpuViewEls) {
        renderFallback(el, el.dataset.poster || poster, support.reason);
      }
      return;
    }
  }

  // Prepare canvas dimensions before creating WebGPU surfaces
  const dpr = window.devicePixelRatio || 1;
  const gpuSpecs = gpuViewEls.map(({ el, viewId, vCfg }) => {
    const canvas = el.querySelector('.gizmo-canvas');
    const rect = el.getBoundingClientRect();
    canvas.width = Math.max(1, Math.round(rect.width * dpr));
    canvas.height = Math.max(1, Math.round(rect.height * dpr));
    return { el, canvas, viewId, vCfg };
  });

  let handle;
  try {
    const wasm = await loadWasmModule();
    if (gpuSpecs.length > 0) {
      const first = gpuSpecs[0];
      handle = await wasm.create_gizmo(name, first.viewId, first.canvas);
      for (let i = 1; i < gpuSpecs.length; i++) {
        await handle.add_canvas(gpuSpecs[i].viewId, gpuSpecs[i].canvas);
      }
    } else {
      handle = await wasm.create_gizmo(name, undefined, undefined);
    }
  } catch (err) {
    const msg = err?.message || String(err);
    const target = gpuViewEls[0]?.el || svgSpecs[0]?.el || group.roots[0];
    renderFallback(target, poster, msg);
    return;
  }

  const metricsEls = queryInGroup(group, '.gizmo-metrics');
  const zoomGlobal =
    manifest.zoom === true || group.roots.some((r) => r.dataset.zoom === 'true');
  const exportEnabled =
    manifest.export === true ||
    group.roots.some((r) => r.dataset.export === 'true') ||
    queryInGroup(group, '[data-export="true"]').length > 0;

  let paused = false;
  let rafId = 0;
  let lastTime = performance.now();
  let lastMetricsTime = 0;
  let recordingFixedDt = 0;
  const visibleViews = new Set();

  // Mount SVG views whose Keyframes are evaluated in Rust
  const svgViews = [];
  for (const spec of svgSpecs) {
    const { el: panelEl, viewId, svgUrl, keyframesUrl, vCfg } = spec;
    try {
      const [svgResp, kfResp] = await Promise.all([
        fetch(svgUrl),
        keyframesUrl ? fetch(keyframesUrl) : Promise.resolve(null),
      ]);
      if (!svgResp.ok) continue;
      panelEl.innerHTML = await svgResp.text();
      const svgRoot = panelEl.querySelector('svg');
      const dynamicLayer = svgRoot ? svgRoot.querySelector('[data-dynamic-layer]') : null;
      let applier = null;
      if (svgRoot && kfResp && kfResp.ok) {
        const fmtJson = handle.load_keyframes(viewId, await kfResp.text());
        applier = createSvgApplier(svgRoot, JSON.parse(fmtJson || '{}'));
      }
      let panelDown = false;
      const panelNorm = (ev) => {
        const target = svgRoot || panelEl;
        const r = target.getBoundingClientRect();
        return {
          nx: Math.min(1, Math.max(0, (ev.clientX - r.left) / Math.max(1, r.width))),
          ny: Math.min(1, Math.max(0, 1 - (ev.clientY - r.top) / Math.max(1, r.height))),
        };
      };
      panelEl.addEventListener('pointerdown', (ev) => {
        if (ev.button !== 0) return;
        panelDown = true;
        panelEl.setPointerCapture(ev.pointerId);
        const { nx, ny } = panelNorm(ev);
        handle.view_pointer(viewId, nx, ny, true);
        syncUiValues(true);
        syncSvgViews();
        syncMetrics(performance.now());
      });
      panelEl.addEventListener('pointermove', (ev) => {
        const { nx, ny } = panelNorm(ev);
        handle.view_pointer(viewId, nx, ny, panelDown);
        if (panelDown) syncUiValues(true);
        syncSvgViews();
        if (panelDown) syncMetrics(performance.now());
      });
      const endPanel = (ev) => {
        if (!panelDown) return;
        panelDown = false;
        const { nx, ny } = panelNorm(ev);
        handle.view_pointer(viewId, nx, ny, false);
        syncSvgViews();
      };
      panelEl.addEventListener('pointerup', endPanel);
      panelEl.addEventListener('pointercancel', endPanel);
      panelEl.addEventListener('pointerleave', () => {
        handle.view_pointer(viewId, -1, -1, false);
        syncSvgViews();
      });
      if (panelEl.dataset.zoom === 'true' || vCfg.zoom === true || zoomGlobal) {
        panelEl.addEventListener(
          'wheel',
          (ev) => {
            ev.preventDefault();
            const { nx, ny } = panelNorm(ev);
            handle.view_wheel(viewId, nx, ny, ev.deltaY);
            syncSvgViews();
          },
          { passive: false }
        );
      }
      svgViews.push({ viewId, panelEl, svgRoot, dynamicLayer, applier, lastDynamicSvg: '' });
    } catch (err) {
      console.warn(`[gizmo:${name}] Failed to mount SVG view '${viewId}':`, err);
    }
  }

  function syncSvgViews(force = false) {
    for (const sv of svgViews) {
      if (sv.dynamicLayer) {
        const w = sv.panelEl.clientWidth || 540;
        const h = sv.panelEl.clientHeight || 380;
        const markup = handle.view_overlay_svg(sv.viewId, w, h) || '';
        if (force || markup !== sv.lastDynamicSvg) {
          sv.lastDynamicSvg = markup;
          sv.dynamicLayer.innerHTML = markup;
        }
      }
      if (sv.applier) {
        const diffJson = handle.eval_keyframes(sv.viewId, force);
        if (diffJson) {
          try {
            sv.applier.apply(JSON.parse(diffJson));
          } catch {
            // Ignore malformed frame diff
          }
        }
      }
    }
  }

  // Mount WebGPU views ([data-view] / .gizmo-stage with .gizmo-canvas)
  const gpuViews = [];
  const maxTex = handle.max_texture_dimension();
  const resizeObserver = new ResizeObserver((entries) => {
    for (const entry of entries) {
      const gv = gpuViews.find((v) => v.stage === entry.target);
      if (!gv) continue;
      const { width, height } = entry.contentRect;
      if (width <= 0 || height <= 0) continue;
      gv.stageW = width;
      gv.stageH = height;
      const curDpr = window.devicePixelRatio || 1;
      const pw = Math.min(maxTex, Math.max(1, Math.round(width * curDpr)));
      const ph = Math.min(maxTex, Math.max(1, Math.round(height * curDpr)));
      if (gv.canvas.width !== pw || gv.canvas.height !== ph) {
        gv.canvas.width = pw;
        gv.canvas.height = ph;
      }
      handle.resize_view(gv.viewId, pw, ph);
      syncGpuViewOverlay(gv, true);
      if (paused) renderOnce(0);
    }
  });

  function syncGpuViewOverlay(gv, force = false) {
    if (!gv.overlay || !gv.axesLayer || !gv.customLayer || !gv.crosshairLayer) return;
    gv.overlay.setAttribute('viewBox', `0 0 ${gv.stageW} ${gv.stageH}`);

    const b = handle.view_bounds(gv.viewId);
    if (!b) {
      if (gv.lastBoundsKey !== '') {
        gv.axesLayer.replaceChildren();
        gv.crosshairLayer.replaceChildren();
        gv.lastBoundsKey = '';
        gv.crosshair = null;
      }
    } else {
      const key = `${gv.stageW}x${gv.stageH}|${b.x_min.toFixed(4)},${b.x_max.toFixed(4)},${b.y_min.toFixed(4)},${b.y_max.toFixed(4)}`;
      if (force || key !== gv.lastBoundsKey) {
        gv.lastBoundsKey = key;
        gv.crosshair = renderOverlayAxes(
          gv.axesLayer,
          gv.crosshairLayer,
          gv.stageW,
          gv.stageH,
          b,
          gv.axisOpts
        );
      }
    }

    const custom = handle.view_overlay_svg(gv.viewId, gv.stageW, gv.stageH) || '';
    if (force || custom !== gv.lastCustomSvg) {
      gv.lastCustomSvg = custom;
      gv.customLayer.innerHTML = custom;
    }
  }

  function syncOverlays(force = false) {
    for (const gv of gpuViews) syncGpuViewOverlay(gv, force);
  }

  for (const spec of gpuSpecs) {
    const stage = spec.el;
    const canvas = spec.canvas;
    const viewId = spec.viewId;
    const vCfg = spec.vCfg || {};
    const overlay = stage.querySelector('.gizmo-overlay');
    const ownerDs = stage.closest('[data-gizmo]')?.dataset || {};
    const axisOpts = {
      xLabel: stage.dataset.xLabel || vCfg.xLabel || ownerDs.xLabel || '',
      yLabel: stage.dataset.yLabel || vCfg.yLabel || ownerDs.yLabel || '',
      xUnit: stage.dataset.xUnit || vCfg.xUnit || ownerDs.xUnit || '',
      yUnit: stage.dataset.yUnit || vCfg.yUnit || ownerDs.yUnit || '',
      xLog: (stage.dataset.xLog || ownerDs.xLog) === 'true' || vCfg.xLog === true,
      yLog: (stage.dataset.yLog || ownerDs.yLog) === 'true' || vCfg.yLog === true,
    };

    const readoutEl = document.createElement('div');
    readoutEl.className = 'gizmo-readout';
    stage.appendChild(readoutEl);

    const printImg = document.createElement('img');
    printImg.className = 'gizmo-print-snapshot';
    printImg.alt = '';
    stage.appendChild(printImg);

    let axesLayer = null;
    let customLayer = null;
    let crosshairLayer = null;
    if (overlay) {
      overlay.replaceChildren();
      axesLayer = svgEl('g', { class: 'gizmo-axes-layer' });
      customLayer = svgEl('g', { class: 'gizmo-custom-layer' });
      crosshairLayer = svgEl('g', { class: 'gizmo-crosshair-layer' });
      overlay.append(axesLayer, customLayer, crosshairLayer);
    }

    const gv = {
      viewId,
      stage,
      canvas,
      overlay,
      axesLayer,
      customLayer,
      crosshairLayer,
      readoutEl,
      printImg,
      axisOpts,
      stageW: Math.max(1, stage.clientWidth),
      stageH: Math.max(1, stage.clientHeight),
      lastBoundsKey: '',
      lastCustomSvg: '',
      crosshair: null,
    };
    gpuViews.push(gv);

    let pointerDown = false;
    const normCoords = (ev) => {
      const rect = stage.getBoundingClientRect();
      const nx = Math.min(1, Math.max(0, (ev.clientX - rect.left) / Math.max(1, rect.width)));
      const ny = Math.min(1, Math.max(0, 1 - (ev.clientY - rect.top) / Math.max(1, rect.height)));
      return { nx, ny, px: ev.clientX - rect.left, py: ev.clientY - rect.top };
    };
    const updateCrosshair = (ev) => {
      const b = handle.view_bounds(viewId);
      if (!b) {
        readoutEl.classList.remove('visible');
        return;
      }
      const { nx, ny, px, py } = normCoords(ev);
      const wx = b.x_min + nx * (b.x_max - b.x_min);
      const wy = b.y_min + ny * (b.y_max - b.y_min);
      readoutEl.textContent = `${axisOpts.xLabel || 'x'}=${formatSI(wx, axisOpts.xUnit)}  ${axisOpts.yLabel || 'y'}=${formatSI(wy, axisOpts.yUnit)}`;
      readoutEl.classList.add('visible');
      if (gv.crosshair) {
        gv.crosshair.crossV.setAttribute('x1', px.toFixed(1));
        gv.crosshair.crossV.setAttribute('x2', px.toFixed(1));
        gv.crosshair.crossV.setAttribute('visibility', 'visible');
        gv.crosshair.crossH.setAttribute('y1', py.toFixed(1));
        gv.crosshair.crossH.setAttribute('y2', py.toFixed(1));
        gv.crosshair.crossH.setAttribute('visibility', 'visible');
      }
    };

    stage.addEventListener('pointerdown', (ev) => {
      if (ev.button !== 0) return;
      pointerDown = true;
      stage.setPointerCapture(ev.pointerId);
      const { nx, ny } = normCoords(ev);
      handle.view_pointer(viewId, nx, ny, true);
      syncUiValues(true);
      updateCrosshair(ev);
      if (paused) renderOnce(0);
    });
    stage.addEventListener('pointermove', (ev) => {
      const { nx, ny } = normCoords(ev);
      handle.view_pointer(viewId, nx, ny, pointerDown);
      if (pointerDown) {
        syncUiValues(true);
        syncGpuViewOverlay(gv, false);
      }
      if (paused) renderOnce(0);
      updateCrosshair(ev);
    });
    const endPointer = (ev) => {
      if (!pointerDown) return;
      pointerDown = false;
      const { nx, ny } = normCoords(ev);
      handle.view_pointer(viewId, nx, ny, false);
    };
    stage.addEventListener('pointerup', endPointer);
    stage.addEventListener('pointercancel', endPointer);
    stage.addEventListener('pointerleave', () => {
      readoutEl.classList.remove('visible');
      if (gv.crosshair) {
        gv.crosshair.crossV.setAttribute('visibility', 'hidden');
        gv.crosshair.crossH.setAttribute('visibility', 'hidden');
      }
    });
    stage.addEventListener(
      'wheel',
      (ev) => {
        if (!(stage.dataset.zoom === 'true' || vCfg.zoom === true || zoomGlobal)) return;
        ev.preventDefault();
        const { nx, ny } = normCoords(ev);
        handle.view_wheel(viewId, nx, ny, ev.deltaY);
        syncGpuViewOverlay(gv, false);
        if (paused) renderOnce(0);
      },
      { passive: false }
    );

    resizeObserver.observe(stage);
  }

  // Optional per-instance JSON config (manifest.config, data-config URL, or script.gizmo-config)
  try {
    let configJson = null;
    if (typeof manifest.config === 'string') {
      const resp = await fetch(manifest.config);
      if (resp.ok) configJson = await resp.text();
    } else if (manifest.config && typeof manifest.config === 'object') {
      configJson = JSON.stringify(manifest.config);
    } else {
      const cfgUrl =
        group.roots.find((r) => r.dataset.config)?.dataset.config ||
        queryInGroup(group, '[data-config]')[0]?.dataset.config;
      if (cfgUrl) {
        const resp = await fetch(cfgUrl);
        if (resp.ok) configJson = await resp.text();
      } else {
        const inline = queryInGroup(group, 'script.gizmo-config[type="application/json"]')[0];
        if (inline) configJson = inline.textContent;
      }
    }
    if (configJson) handle.load_config(configJson);
  } catch (err) {
    console.warn(`[gizmo:${name}] Failed to load config:`, err);
  }

  function syncMetrics(now) {
    if (metricsEls.length === 0 || now - lastMetricsTime < 180) return;
    lastMetricsTime = now;
    const raw = handle.metrics();
    if (!raw) return;
    try {
      const items = JSON.parse(raw);
      if (!Array.isArray(items)) return;
      const html = items
        .map(
          (m) =>
            `<div class="gizmo-metric"><div class="gizmo-metric-label">${m.label}</div><div class="gizmo-metric-value">${m.value}</div></div>`
        )
        .join('');
      for (const el of metricsEls) el.innerHTML = html;
    } catch {
      // Ignore malformed metrics JSON
    }
  }

  function readUiValue(el) {
    if (el.type === 'checkbox') return el.checked ? 1.0 : 0.0;
    return parseFloat(el.value);
  }

  // Bind [data-ui-value] controls & sync initial DOM values into Rust
  const uiControls = [];
  for (const el of queryInGroup(group, '[data-ui-value]')) {
    const uiName = el.dataset.uiValue;
    let valSpan = null;
    if (el.type === 'range' && el.parentElement) {
      valSpan = el.parentElement.querySelector('.gizmo-val');
      if (!valSpan) {
        valSpan = document.createElement('span');
        valSpan.className = 'gizmo-val';
        el.parentElement.appendChild(valSpan);
      }
    }
    const defaultVal = el.type === 'checkbox' ? el.checked : el.value;
    const formatDisplay = (v) => (el.dataset.unit ? formatSI(v, el.dataset.unit) : String(v));
    const apply = () => {
      const v = readUiValue(el);
      if (Number.isFinite(v)) {
        handle.set_ui_value(uiName, v);
        if (valSpan) valSpan.textContent = formatDisplay(v);
        if (paused) renderOnce(0);
      }
    };
    const setFromRust = (v) => {
      if (el.type === 'checkbox') {
        el.checked = v >= 0.5;
      } else {
        el.value = String(v);
        if (valSpan) valSpan.textContent = formatDisplay(Number(el.value));
      }
    };
    el.addEventListener('input', apply);
    el.addEventListener('change', apply);
    uiControls.push({ name: uiName, el, defaultVal, apply, setFromRust });
    apply();
  }

  function syncUiValues(force = false) {
    for (const uc of uiControls) {
      if (!force && document.activeElement === uc.el) continue;
      const v = handle.get_ui_value(uc.name);
      if (v === undefined || !Number.isFinite(v)) continue;
      const cur = readUiValue(uc.el);
      if (Math.abs(v - cur) > 1e-4) uc.setFromRust(v);
    }
  }

  // Bind [data-action] buttons
  for (const btn of queryInGroup(group, '[data-action]')) {
    const act = btn.dataset.action;
    btn.addEventListener('click', () => {
      if (act === 'pause') {
        paused = !paused;
        btn.textContent = paused ? 'Play' : 'Pause';
        if (!paused && visibleViews.size > 0) scheduleLoop();
      } else {
        if (act === 'reset') {
          for (const uc of uiControls) {
            if (uc.el.type === 'checkbox') uc.el.checked = uc.defaultVal;
            else uc.el.value = uc.defaultVal;
            uc.apply();
          }
        }
        handle.action(act);
        syncUiValues(true);
        syncOverlays(true);
        syncSvgViews();
        if (paused) renderOnce(0);
      }
    });
  }

  // Optional presentation export controls (data-export="true")
  if (exportEnabled) {
    let controls = queryInGroup(group, '.gizmo-controls')[0];
    if (!controls) {
      controls = document.createElement('div');
      controls.className = 'gizmo-controls';
      const anchor = gpuViews[0]?.stage || svgViews[0]?.panelEl || group.roots[0];
      anchor.after(controls);
    }
    const bar = document.createElement('div');
    bar.className = 'gizmo-export-bar';

    if (gpuViews.length > 0) {
      const pngBtn = document.createElement('button');
      pngBtn.type = 'button';
      pngBtn.textContent = 'PNG';
      pngBtn.title = 'Save snapshot as PNG (includes SVG axes)';
      pngBtn.addEventListener('click', () => exportPng(gpuViews[0]));

      const webmBtn = document.createElement('button');
      webmBtn.type = 'button';
      webmBtn.textContent = '5s WebM';
      webmBtn.title = 'Record a 5-second fixed-dt WebM loop for slides';
      webmBtn.addEventListener('click', () => exportWebm(gpuViews[0].canvas, webmBtn));

      bar.append(pngBtn, webmBtn);
    } else if (svgViews.length > 0) {
      const svgBtn = document.createElement('button');
      svgBtn.type = 'button';
      svgBtn.textContent = 'SVG';
      svgBtn.title = 'Save current vector figure as SVG';
      svgBtn.addEventListener('click', () => exportSvg());
      bar.append(svgBtn);
    }
    controls.appendChild(bar);
  }

  function exportSvg() {
    renderOnce(0);
    const svgs = svgViews.map((sv) => sv.svgRoot).filter(Boolean);
    if (svgs.length === 0) return;
    let markup;
    if (svgs.length === 1) {
      const clone = svgs[0].cloneNode(true);
      clone.setAttribute('xmlns', SVG_NS);
      markup = new XMLSerializer().serializeToString(clone);
    } else {
      const gap = 16;
      const dims = svgs.map((s) => {
        const vb = s.viewBox && s.viewBox.baseVal;
        const w = vb && vb.width > 0 ? vb.width : s.clientWidth || 300;
        const h = vb && vb.height > 0 ? vb.height : s.clientHeight || 300;
        return { w, h };
      });
      const maxH = Math.max(...dims.map((d) => d.h));
      let xOff = 0;
      const rootSvg = document.createElementNS(SVG_NS, 'svg');
      rootSvg.setAttribute('xmlns', SVG_NS);
      svgs.forEach((s, i) => {
        const scale = maxH / dims[i].h;
        const g = document.createElementNS(SVG_NS, 'g');
        g.setAttribute('transform', `translate(${xOff.toFixed(1)},0) scale(${scale.toFixed(4)})`);
        const clone = s.cloneNode(true);
        clone.removeAttribute('xmlns');
        g.appendChild(clone);
        rootSvg.appendChild(g);
        xOff += dims[i].w * scale + (i + 1 < svgs.length ? gap : 0);
      });
      rootSvg.setAttribute('viewBox', `0 0 ${xOff.toFixed(1)} ${maxH.toFixed(1)}`);
      rootSvg.setAttribute('width', xOff.toFixed(0));
      rootSvg.setAttribute('height', maxH.toFixed(0));
      markup = new XMLSerializer().serializeToString(rootSvg);
    }
    const blob = new Blob([markup], { type: 'image/svg+xml;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${name}.svg`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 5000);
  }

  function renderOnce(dt) {
    try {
      handle.frame(dt);
      syncUiValues(false);
      syncOverlays(false);
      syncSvgViews();
      syncMetrics(performance.now());
    } catch (err) {
      console.error(`[gizmo:${name}] Frame error:`, err);
      paused = true;
    }
  }

  function canvasDataUrl(canvas) {
    renderOnce(0);
    const out = document.createElement('canvas');
    out.width = canvas.width;
    out.height = canvas.height;
    out.getContext('2d').drawImage(canvas, 0, 0);
    return out.toDataURL('image/png');
  }

  async function exportPng(gv) {
    renderOnce(0);
    const out = document.createElement('canvas');
    out.width = gv.canvas.width;
    out.height = gv.canvas.height;
    const ctx = out.getContext('2d');
    ctx.drawImage(gv.canvas, 0, 0);

    if (gv.overlay && gv.overlay.childNodes.length > 0) {
      const clone = gv.overlay.cloneNode(true);
      clone.setAttribute('xmlns', SVG_NS);
      const style = document.createElementNS(SVG_NS, 'style');
      const cs = getComputedStyle(gv.stage);
      style.textContent = `
        .gizmo-grid-line { stroke: ${cs.getPropertyValue('--gizmo-grid') || 'rgba(255,255,255,0.2)'}; stroke-width: 1; }
        .gizmo-axis-zero { stroke: ${cs.getPropertyValue('--gizmo-axis') || 'rgba(255,255,255,0.5)'}; stroke-width: 1.25; }
        .gizmo-tick-label, .gizmo-axis-title { fill: ${cs.getPropertyValue('--gizmo-tick') || '#f1f5f9'}; font: 11px monospace; paint-order: stroke; stroke: rgba(15,23,42,0.85); stroke-width: 3px; }
        .gizmo-crosshair { visibility: hidden; }
      `;
      clone.prepend(style);
      const svgBlob = new Blob([new XMLSerializer().serializeToString(clone)], {
        type: 'image/svg+xml;charset=utf-8',
      });
      const url = URL.createObjectURL(svgBlob);
      try {
        await new Promise((resolve, reject) => {
          const img = new Image();
          img.onload = () => {
            ctx.drawImage(img, 0, 0, out.width, out.height);
            resolve();
          };
          img.onerror = reject;
          img.src = url;
        });
      } finally {
        URL.revokeObjectURL(url);
      }
    }

    const a = document.createElement('a');
    a.href = out.toDataURL('image/png');
    a.download = `${name}.png`;
    a.click();
  }

  function exportWebm(canvas, btn) {
    if (typeof MediaRecorder === 'undefined' || !canvas.captureStream) {
      alert('MediaRecorder / captureStream is not supported in this browser.');
      return;
    }
    const mime = MediaRecorder.isTypeSupported('video/webm;codecs=vp9')
      ? 'video/webm;codecs=vp9'
      : 'video/webm';
    const stream = canvas.captureStream(60);
    const recorder = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 6_000_000 });
    const chunks = [];
    recorder.ondataavailable = (e) => {
      if (e.data && e.data.size > 0) chunks.push(e.data);
    };
    recorder.onstop = () => {
      recordingFixedDt = 0;
      btn.disabled = false;
      btn.textContent = '5s WebM';
      const blob = new Blob(chunks, { type: mime });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = `${name}.webm`;
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
    };

    const wasPaused = paused;
    paused = false;
    recordingFixedDt = 1 / 60;
    btn.disabled = true;
    btn.textContent = 'Recording…';
    recorder.start();
    scheduleLoop();

    setTimeout(() => {
      if (recorder.state === 'recording') recorder.stop();
      paused = wasPaused;
    }, 5000);
  }

  // Power-saving IntersectionObserver across all views in this gizmo instance
  const allViewEls = [...gpuViews.map((v) => v.stage), ...svgViews.map((v) => v.panelEl)];
  for (const el of allViewEls) visibleViews.add(el);
  const intersectionObserver = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) visibleViews.add(entry.target);
        else visibleViews.delete(entry.target);
      }
      if (visibleViews.size > 0 && !paused) {
        lastTime = performance.now();
        scheduleLoop();
      } else if (visibleViews.size === 0 && rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
    },
    { threshold: 0.02 }
  );
  for (const el of allViewEls) intersectionObserver.observe(el);

  function tick(now) {
    rafId = 0;
    if (visibleViews.size === 0 || paused) return;
    const rawDt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
    lastTime = now;
    const dt = recordingFixedDt > 0 ? recordingFixedDt : rawDt;
    renderOnce(dt);
    scheduleLoop();
  }

  function scheduleLoop() {
    if (!rafId && visibleViews.size > 0 && !paused) {
      rafId = requestAnimationFrame(tick);
    }
  }

  if (gpuViews.length > 0) {
    installPrintHooks();
    activeInstances.add({
      capturePrintSnapshot() {
        for (const gv of gpuViews) {
          try {
            gv.printImg.src = canvasDataUrl(gv.canvas);
            gv.printImg.classList.add('ready');
            gv.canvas.classList.add('has-print-snapshot');
          } catch {
            // Ignore if canvas cannot be read
          }
        }
      },
      clearPrintSnapshot() {
        for (const gv of gpuViews) {
          gv.printImg.classList.remove('ready');
          gv.canvas.classList.remove('has-print-snapshot');
        }
      },
    });
  }

  renderOnce(0);
  scheduleLoop();
}

export async function initGizmos(root = document) {
  for (const group of collectGizmoGroups(root)) {
    await mountGizmoGroup(group);
  }
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', () => initGizmos());
} else {
  initGizmos();
}

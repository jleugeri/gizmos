const SVG_NS = 'http://www.w3.org/2000/svg';

const wasmModulePromises = new Map();
let gpuSupportPromise = null;
const activeInstances = new Set();
const registeredManifests = new Map();
const viewerRegistry = new Map();
let printHooksInstalled = false;

const mountedGroups = new Set();

/** Register an already-initialized WASM module under a key/URL (e.g. `uploaded://my-gizmo`). */
export function registerWasmModule(urlKey, mod) {
  wasmModulePromises.set(String(urlKey), Promise.resolve(mod));
}

/** Load and initialize a `wasm-bindgen` (`--target web`) module directly from JS text + WASM bytes. */
export async function loadWasmFromBlobs(urlKey, jsText, wasmBytes) {
  const jsUrl = URL.createObjectURL(new Blob([jsText], { type: 'text/javascript' }));
  try {
    const mod = await import(jsUrl);
    await mod.default({ module_or_path: wasmBytes });
    registerWasmModule(urlKey, mod);
    return mod;
  } finally {
    URL.revokeObjectURL(jsUrl);
  }
}

/**
 * Register a viewer plugin for a `view.kind` (e.g. `'svg'`, `'timeline'`, `'gpu'`, or custom).
 * `factory` receives `{ el, viewId, vCfg, handle, sendInput, requestSync, manifest, group }`
 * and returns `{ apply(patch), exportSvg?(), destroy?() }`.
 */
export function registerViewer(kind, factory) {
  viewerRegistry.set(String(kind).trim(), factory);
}

/**
 * Register the runtime manifest of a gizmo group (`definePackageInstance` does this for a package
 * instance): `{ wasm, create, createGpu?, values?, export?, poster?, views: { [slot]: { kind, … } } }`.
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

/** Format a timestamp with fixed integer width and 2 decimal places so playhead/nav readouts never jump. */
function formatFixedTime(val, tMin = 0, tMax = 10, unit = '') {
  if (!Number.isFinite(val)) return '—';
  const maxAbs = Math.max(Math.abs(tMin || 0), Math.abs(tMax || 0), Math.abs(val));
  const intDigits = Math.max(1, Math.floor(Math.log10(Math.max(1, maxAbs))) + 1);
  const sign = val < 0 ? '-' : '';
  const abs = Math.abs(val);
  const fixed = abs.toFixed(2);
  const [intPart, fracPart] = fixed.split('.');
  const paddedInt = intPart.padStart(intDigits, '0');
  return `${sign}${paddedInt}.${fracPart}${unit ? ' ' + unit : ''}`;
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

function mountInShadow(el, nodeOrHtml) {
  const shadow = el.shadowRoot || el.attachShadow({ mode: 'open' });
  const style = document.createElement('style');
  style.textContent = 'svg{display:block;width:100%;height:100%;}';
  if (typeof nodeOrHtml === 'string') {
    shadow.innerHTML = nodeOrHtml;
    shadow.prepend(style);
  } else {
    shadow.replaceChildren(style, nodeOrHtml);
  }
  return shadow;
}

function rgbaCss(c, fallback = '#334155') {
  if (!Array.isArray(c) || c.length < 3) return fallback;
  const r = Math.round(Math.min(1, Math.max(0, c[0])) * 255);
  const g = Math.round(Math.min(1, Math.max(0, c[1])) * 255);
  const b = Math.round(Math.min(1, Math.max(0, c[2])) * 255);
  const a = c.length >= 4 ? Math.min(1, Math.max(0, c[3])) : 1;
  return a >= 0.999 ? `rgb(${r},${g},${b})` : `rgba(${r},${g},${b},${a.toFixed(3)})`;
}

// ---------------------------------------------------------------------------
// Thin SVG Applier (applies Rust-evaluated Frame diffs to SVG DOM attributes)
// ---------------------------------------------------------------------------

/**
 * Apply a view's patch (`{ "<id>.<attr>": text }`, the attribute text as gizmo-keyframes writes
 * it) to an SVG subtree; `@…` parameters are the overlay's.
 */
function createSvgApplier(svgRoot) {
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
        if (key.startsWith('@')) continue; // overlay targets (`@ann:<id>.<prop>`)
        const dot = key.lastIndexOf('.');
        if (dot <= 0) continue;
        const el = getEl(key.slice(0, dot));
        if (!el) continue;
        const attr = key.slice(dot + 1);
        const text = String(val);
        if (attr === 'text') {
          if (el.firstChild && el.firstChild.nodeType === 3 && el.childNodes.length === 1) {
            if (el.firstChild.data !== text) el.firstChild.data = text;
          } else if (el.textContent !== text) {
            el.textContent = text;
          }
        } else {
          el.setAttribute(attr, text);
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

function loadWasmModule(rawUrl) {
  if (!rawUrl) throw new Error('no package module');
  const url = rawUrl.includes('://') ? rawUrl : new URL(rawUrl, document.baseURI).href;

  if (!wasmModulePromises.has(url)) {
    wasmModulePromises.set(
      url,
      (async () => {
        const mod = await import(url);
        await mod.default();
        return mod;
      })()
    );
  }
  return wasmModulePromises.get(url);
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

// >>> gizmo-annotations (shared with cmos-gizmos/web/annotation-layer.js; keep in sync)
// ---------------------------------------------------------------------------
// Annotation overlay: notes, TeX labels, lines/arrows, rectangles and axes drawn above an SVG,
// in the SVG's viewBox coordinates. Declared in `keyframes.json` under `annotations`; any
// engine animates them through keyframe targets `@ann:<id>.<prop>` (visible, opacity, active,
// x, y, value, rotate), conventionally from the keys `ann(<id>)` and `ann(<id>):active`.
// Plain script (no import/export) so non-module pages can load it too.
// ---------------------------------------------------------------------------

(function (global) {
  const SVGNS = 'http://www.w3.org/2000/svg';
  const RED = '#dc2626';

  // -- TeX ------------------------------------------------------------------
  const GREEK = {
    alpha: 'α', beta: 'β', gamma: 'γ', delta: 'δ', epsilon: 'ε', varepsilon: 'ε', zeta: 'ζ',
    eta: 'η', theta: 'θ', iota: 'ι', kappa: 'κ', lambda: 'λ', mu: 'μ', nu: 'ν', xi: 'ξ', pi: 'π',
    rho: 'ρ', sigma: 'σ', tau: 'τ', phi: 'φ', varphi: 'φ', chi: 'χ', psi: 'ψ', omega: 'ω',
    Gamma: 'Γ', Delta: 'Δ', Theta: 'Θ', Lambda: 'Λ', Xi: 'Ξ', Pi: 'Π', Sigma: 'Σ', Phi: 'Φ',
    Psi: 'Ψ', Omega: 'Ω',
  };
  const SYMBOLS = {
    cdot: '·', times: '×', pm: '±', mp: '∓', leq: '≤', le: '≤', geq: '≥', ge: '≥', neq: '≠',
    approx: '≈', sim: '∼', to: '→', rightarrow: '→', leftarrow: '←', infty: '∞', partial: '∂',
    sum: 'Σ', int: '∫', propto: '∝', degree: '°', ldots: '…', cdots: '⋯', ',': ' ',
    ';': ' ', ':': ' ', quad: ' ', qquad: '  ', '!': '', '%': '%',
    '{': '{', '}': '}', _: '_', '\\': ' ',
  };
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

  // Minimal TeX (math mode) -> HTML, used when KaTeX is not on the page.
  function texFallback(tex) {
    let i = 0;
    const s = String(tex);
    const group = (upright) => {
      if (s[i] === '{') {
        i++;
        const out = seq(upright, '}');
        i++;
        return out;
      }
      return atom(upright);
    };
    const atom = (upright) => {
      const c = s[i];
      if (c === undefined) return '';
      if (c === '\\') {
        i++;
        let name = '';
        if (/[a-zA-Z]/.test(s[i] || '')) while (/[a-zA-Z]/.test(s[i] || '')) name += s[i++];
        else name = s[i++] || '';
        if (name === 'mathrm' || name === 'text' || name === 'textrm' || name === 'operatorname') return `<span class="gz-tex-rm">${group(true)}</span>`;
        if (name === 'mathit' || name === 'textit') return `<i>${group(false)}</i>`;
        if (name === 'mathbf' || name === 'textbf') return `<b>${group(upright)}</b>`;
        if (name === 'overline' || name === 'bar') return `<span class="gz-tex-ov">${group(upright)}</span>`;
        if (name === 'hat') return `${group(upright)}̂`;
        if (name === 'vec') return `${group(upright)}⃗`;
        if (name === 'frac') { const a = group(upright); const b = group(upright); return `${a}/${b}`; }
        if (name === 'sqrt') return `√<span class="gz-tex-ov">${group(upright)}</span>`;
        if (name === 'left' || name === 'right') return atom(upright);
        if (GREEK[name]) return `<span class="gz-tex-rm">${GREEK[name]}</span>`;
        if (name in SYMBOLS) return `<span class="gz-tex-rm">${SYMBOLS[name]}</span>`;
        return esc(name);
      }
      i++;
      if (c === '{') { const out = seq(upright, '}'); i++; return out; }
      if (c === '_') return `<sub>${group(upright)}</sub>`;
      if (c === '^') return `<sup>${group(upright)}</sup>`;
      if (c === '~') return ' ';
      if (c === ' ') return upright ? ' ' : '';
      if (/[a-zA-Z]/.test(c) && !upright) return `<i>${c}</i>`;
      if (c === '-') return '−';
      if (/[=+<>]/.test(c) && !upright) return ` ${esc(c)} `;
      return esc(c);
    };
    const seq = (upright, end) => {
      let out = '';
      while (i < s.length && s[i] !== end) out += atom(upright);
      return out;
    };
    return `<span class="gz-tex">${seq(false)}</span>`;
  }

  function texHtml(tex) {
    const k = global.katex;
    if (k && typeof k.renderToString === 'function') {
      try { return k.renderToString(String(tex), { throwOnError: false }); } catch (_) {}
    }
    return texFallback(tex);
  }

  // Plain text with inline `$...$` math.
  function richHtml(text) {
    return String(text).split(/(\$[^$]+\$)/g).map((part) => (
      part.length > 2 && part[0] === '$' && part[part.length - 1] === '$'
        ? texHtml(part.slice(1, -1))
        : esc(part).replace(/\n/g, '<br>')
    )).join('');
  }

  // -- Styles ---------------------------------------------------------------
  const CSS = `
.gz-ann { position: absolute; left: 0; top: 0; width: 100%; height: 100%; pointer-events: none; container-type: size; z-index: 5; }
.gz-ann > * { position: absolute; inset: 0; pointer-events: none; overflow: visible; }
.gz-ann svg.gz-ann-strokes, .gz-ann svg.gz-ann-leaders { width: 100%; height: 100%; }
.gz-ann-item { transition: opacity 0.18s; }
.gz-ann-item.gz-hidden { display: none; }
.gz-ann-label { position: absolute; transform-origin: 0 0; white-space: nowrap; line-height: 1.15; font-family: ui-sans-serif, system-ui, sans-serif; color: #1e293b; }
.gz-ann-label.gz-boxed { background: rgba(255,255,255,0.85); border-radius: 0.3em; padding: 0.05em 0.3em; }
.gz-tex { font-family: 'Latin Modern Math', 'STIX Two Math', 'Cambria Math', 'Times New Roman', serif; }
.gz-tex-rm { font-style: normal; }
.gz-tex-ov { text-decoration: overline; }
.gz-tex sub, .gz-tex sup { font-size: 0.72em; line-height: 0; }
.gz-ann-pin { position: absolute; border-radius: 50%; pointer-events: auto; cursor: pointer; touch-action: none; transform: translate(-50%, -50%); }
.gz-ann-pin > span { position: absolute; border-radius: 50%; transition: opacity 0.2s, transform 0.2s; }
.gz-ann-pin .gz-idle { inset: 6%; display: flex; align-items: center; justify-content: center;
  background: rgba(255,255,255,0.5); border: 1px solid #a3acb9; color: #6b7482;
  font: 700 0.47em/1 ui-sans-serif, system-ui, sans-serif; letter-spacing: -0.02em; }
.gz-ann-pin:hover .gz-idle { transform: scale(1.1); border-color: #64748b; }
.gz-ann-pin .gz-core { inset: 6%; background: rgba(255,255,255,0.5); border: 1.6px solid ${RED}; opacity: 0; }
.gz-ann-pin .gz-dot { left: 36%; top: 36%; width: 28%; height: 28%; background: ${RED}; opacity: 0; }
.gz-ann-pin .gz-ring { inset: 0; border: 2px solid ${RED}; opacity: 0; }
.gz-ann-pin.gz-on .gz-idle { opacity: 0; }
.gz-ann-pin.gz-on .gz-core, .gz-ann-pin.gz-on .gz-dot { opacity: 1; }
.gz-ann-pin.gz-on .gz-ring { opacity: 1; animation: gz-ann-pulse 1.6s ease-out infinite; }
.gz-ann-pin.gz-drag { cursor: grabbing; }
.gz-ann-pin.gz-drag .gz-ring { animation: none; }
@keyframes gz-ann-pulse { 0% { transform: scale(0.55); opacity: 0.9; } 100% { transform: scale(1.9); opacity: 0; } }
.gz-ann-bubble { position: absolute; width: max-content; background: #fff; border-radius: 0.75em;
  border: 1.6px solid transparent; padding: 0.75em 2.3em 0.75em 1em; line-height: 1.45;
  box-shadow: 0 0.8em 2.8em rgba(15,23,42,0.22), 0 0.15em 0.6em rgba(15,23,42,0.08);
  font-family: ui-sans-serif, system-ui, sans-serif; color: #1e293b; white-space: normal;
  opacity: 0; transition: opacity 0.18s; pointer-events: none; }
.gz-ann-bubble.gz-on { border-color: ${RED}; }
/* An open or peeked bubble is always fully legible, even when its marker is faded/ghosted. */
.gz-ann-bubble.gz-on, .gz-ann-bubble.gz-peek { opacity: 1 !important; pointer-events: auto; }
.gz-ann-bubble .gz-x { position: absolute; top: 0.3em; right: 0.3em; width: 1.7em; height: 1.7em; padding: 0;
  border: none; border-radius: 50%; background: transparent; color: #94a3b8; font: 1.25em/1.35 ui-sans-serif, system-ui, sans-serif; cursor: pointer; }
.gz-ann-bubble .gz-x:hover { background: #f1f5f9; color: #334155; }
.gz-ann-bubble:not(.gz-on) .gz-x { visibility: hidden; }
.gz-ann-leader { opacity: 0; transition: opacity 0.18s; }
.gz-ann-leader.gz-on { opacity: 1; }
`;

  // -- Helpers --------------------------------------------------------------
  const ANCHOR = {
    c: [-50, -50], n: [-50, 0], s: [-50, -100], e: [-100, -50], w: [0, -50],
    ne: [-100, 0], nw: [0, 0], se: [-100, -100], sw: [0, -100],
  };
  const num = (v, d) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
  const pt = (p, d = [0, 0]) => (Array.isArray(p) && p.length >= 2 ? [num(+p[0], d[0]), num(+p[1], d[1])] : d);
  const svgEl = (tag, attrs = {}) => {
    const el = document.createElementNS(SVGNS, tag);
    for (const [k, v] of Object.entries(attrs)) if (v !== undefined && v !== null) el.setAttribute(k, String(v));
    return el;
  };
  const fmtValue = (v, decimals) => (typeof v === 'number' ? v.toFixed(num(decimals, 2)) : String(v));
  // Arrow head polygon at `tip`, pointing along `dir` (unit), size in viewBox units.
  const headPath = (tip, dir, size) => {
    const [x, y] = tip, [ux, uy] = dir, w = size * 0.45;
    const bx = x - ux * size, by = y - uy * size;
    return `M ${x} ${y} L ${bx - uy * w} ${by + ux * w} L ${bx + uy * w} ${by - ux * w} Z`;
  };
  const niceTicks = (a, b, step) => {
    const lo = Math.min(a, b), hi = Math.max(a, b);
    if (!(step > 0)) {
      const raw = (hi - lo) / 5 || 1, mag = 10 ** Math.floor(Math.log10(raw));
      step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= raw) || raw;
    }
    const out = [];
    for (let v = Math.ceil(lo / step - 1e-9) * step; v <= hi + step * 1e-9; v += step) out.push(+v.toFixed(10));
    return out;
  };

  /**
   * Create an annotation layer inside `parent` (an element or shadow root). Without `fitTo`,
   * the layer fills its positioned parent, which must have the SVG viewBox's box. With
   * `fitTo: svgElement` it tracks that SVG's rendered viewBox (preserveAspectRatio meet),
   * relative to `frame` (the positioned element the layer sits in; default `parent`).
   * opts: { viewBox: [x,y,w,h], annotations: [], fitTo, frame, katexCss,
   *         onActivate(id, on), onMove(id, [x,y]), snap([x,y]) -> [x,y] }
   */
  function createAnnotationLayer(parent, opts = {}) {
    const host = opts.frame || parent;
    const [vx, vy, vw, vh] = opts.viewBox || [0, 0, 100, 100];
    const root = document.createElement('div');
    root.className = 'gz-ann';
    const style = document.createElement('style');
    style.textContent = CSS;
    root.appendChild(style);
    const rootNode = parent.getRootNode ? parent.getRootNode() : parent;
    if (global.ShadowRoot && (parent instanceof global.ShadowRoot || rootNode instanceof global.ShadowRoot)) {
      // KaTeX styles do not reach into shadow roots: link them in.
      const href = opts.katexCss || [...document.querySelectorAll('link[rel="stylesheet"]')].map((l) => l.href).find((h) => /katex/i.test(h));
      if (href) root.appendChild(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
    }
    const vb = `${vx} ${vy} ${vw} ${vh}`;
    const strokes = svgEl('svg', { class: 'gz-ann-strokes', viewBox: vb, preserveAspectRatio: 'none' });
    const texts = document.createElement('div');
    const pins = document.createElement('div');
    const leaders = svgEl('svg', { class: 'gz-ann-leaders', viewBox: vb, preserveAspectRatio: 'none' });
    const bubbles = document.createElement('div');
    root.append(strokes, texts, pins, leaders, bubbles);
    parent.appendChild(root);

    const u = (v) => `calc(${v} * 100cqw / ${vw})`; // viewBox units -> CSS length
    const pctX = (x) => `${((x - vx) / vw) * 100}%`;
    const pctY = (y) => `${((y - vy) / vh) * 100}%`;

    // Track the SVG's rendered viewBox (preserveAspectRatio meet) when asked to.
    let ro = null;
    const reclamp = new Set(); // per-note "keep the bubble inside the figure" passes
    if (opts.fitTo) {
      const fit = () => {
        const r = opts.fitTo.getBoundingClientRect(), h = host.getBoundingClientRect();
        const s = Math.min(r.width / vw, r.height / vh);
        const w = vw * s, hh = vh * s;
        Object.assign(root.style, {
          left: `${r.left - h.left + (r.width - w) / 2}px`, top: `${r.top - h.top + (r.height - hh) / 2}px`,
          width: `${w}px`, height: `${hh}px`,
        });
        reclamp.forEach((f) => f());
      };
      fit();
      if (global.ResizeObserver) { ro = new ResizeObserver(fit); ro.observe(opts.fitTo); }
    }

    const items = new Map(); // id -> { spec, props, els, override }

    function textHtml(spec, props) {
      let src = spec.tex != null ? spec.tex : (spec.text != null ? spec.text : '');
      if (props.value !== undefined) src = String(src).replace(/\{\}/g, fmtValue(props.value, spec.decimals));
      return spec.tex != null ? texHtml(src) : richHtml(src);
    }

    function makeLabel(spec, props, parent) {
      const el = document.createElement('div');
      el.className = 'gz-ann-label' + (spec.box ? ' gz-boxed' : '') + (spec.class ? ` ${spec.class}` : '');
      el.style.fontSize = u(num(spec.size, 12));
      if (spec.color) el.style.color = spec.color;
      if (spec.weight) el.style.fontWeight = spec.weight;
      parent.appendChild(el);
      return el;
    }
    function placeLabel(el, at, anchor, rotate) {
      const [ax, ay] = ANCHOR[anchor] || ANCHOR.c;
      el.style.left = pctX(at[0]);
      el.style.top = pctY(at[1]);
      el.style.transform = `rotate(${rotate || 0}deg) translate(${ax}%, ${ay}%)`;
    }

    // ---- kinds -------------------------------------------------------------
    function buildLabel(it) {
      const el = makeLabel(it.spec, it.props, texts);
      el.classList.add('gz-ann-item');
      it.els = [el];
      it.update = () => {
        const p = it.props;
        el.innerHTML = textHtml(it.spec, p);
        placeLabel(el, [p.x, p.y], it.spec.anchor || 'c', p.rotate);
      };
    }

    function strokeAttrs(spec, dflt = '#334155') {
      return {
        stroke: spec.color || dflt, 'stroke-width': num(spec.width, 1.2), fill: 'none',
        'stroke-dasharray': spec.dash || null, 'stroke-linecap': 'round', 'stroke-linejoin': 'round',
      };
    }

    function buildLine(it) {
      const spec = it.spec;
      const g = svgEl('g', { class: 'gz-ann-item' });
      const pts = (spec.points || [spec.from, spec.to]).map((p) => pt(p));
      const path = svgEl('path', { ...strokeAttrs(spec), d: pts.map((p, i) => `${i ? 'L' : 'M'} ${p[0]} ${p[1]}`).join(' ') });
      g.appendChild(path);
      const head = spec.head || (spec.kind === 'arrow' ? 'end' : 'none');
      const hs = num(spec.head_size, 4 + num(spec.width, 1.2) * 2.5);
      const addHead = (tip, prev) => {
        const dx = tip[0] - prev[0], dy = tip[1] - prev[1], l = Math.hypot(dx, dy) || 1;
        g.appendChild(svgEl('path', { d: headPath(tip, [dx / l, dy / l], hs), fill: spec.color || '#334155' }));
      };
      if (pts.length >= 2 && (head === 'end' || head === 'both')) addHead(pts[pts.length - 1], pts[pts.length - 2]);
      if (pts.length >= 2 && (head === 'start' || head === 'both')) addHead(pts[0], pts[1]);
      strokes.appendChild(g);
      it.els = [g];
      it.update = () => g.setAttribute('transform', `translate(${it.props.x - it.x0} ${it.props.y - it.y0})`);
    }

    function buildRect(it) {
      const spec = it.spec;
      const [w, h] = pt(spec.size, [10, 10]);
      const r = svgEl('rect', { ...strokeAttrs(spec, RED), width: w, height: h, rx: num(spec.rx, 0), fill: spec.fill || 'none', class: 'gz-ann-item' });
      strokes.appendChild(r);
      it.els = [r];
      it.update = () => { r.setAttribute('x', it.props.x); r.setAttribute('y', it.props.y); };
    }

    function buildAxis(it) {
      const spec = it.spec;
      const from = pt(spec.from), to = pt(spec.to);
      const dx = to[0] - from[0], dy = to[1] - from[1], len = Math.hypot(dx, dy) || 1;
      const ux = dx / len, uy = dy / len;
      // Ticks and labels go to one side: "right"/"left" of the direction of travel on screen.
      let side = spec.side;
      if (side !== 'left' && side !== 'right') side = Math.abs(ux) >= Math.abs(uy) ? (ux >= 0 ? 'right' : 'left') : (uy <= 0 ? 'left' : 'right');
      const [nx, ny] = side === 'right' ? [-uy, ux] : [uy, -ux];
      const [d0, d1] = Array.isArray(spec.domain) ? spec.domain : [0, 1];
      const at = (v) => { const t = (v - d0) / ((d1 - d0) || 1); return [from[0] + dx * t, from[1] + dy * t]; };
      const tl = num(spec.tick_len, 4), size = num(spec.size, 10), gap = num(spec.gap, 3);
      const g = svgEl('g', { class: 'gz-ann-item' });
      const sa = strokeAttrs(spec);
      g.appendChild(svgEl('line', { ...sa, x1: from[0], y1: from[1], x2: to[0], y2: to[1] }));
      if (spec.arrow) g.appendChild(svgEl('path', { d: headPath(to, [ux, uy], num(spec.head_size, 7)), fill: spec.color || '#334155' }));
      const anchor = Math.abs(nx) >= Math.abs(ny) ? (nx > 0 ? 'w' : 'e') : (ny > 0 ? 'n' : 's');
      const labels = [];
      const tickVals = Array.isArray(spec.ticks) ? spec.ticks.map((t) => (typeof t === 'object' ? t.at : t)) : (spec.ticks === false ? [] : niceTicks(d0, d1, num(spec.step, 0)));
      const tickTex = Array.isArray(spec.ticks) ? spec.ticks.map((t) => (typeof t === 'object' ? t.tex : null)) : [];
      tickVals.forEach((v, k) => {
        const p = at(v);
        if (spec.grid) g.appendChild(svgEl('line', { stroke: spec.grid_color || '#e2e8f0', 'stroke-width': 0.8, x1: p[0], y1: p[1], x2: p[0] - nx * spec.grid, y2: p[1] - ny * spec.grid }));
        g.appendChild(svgEl('line', { ...sa, x1: p[0], y1: p[1], x2: p[0] + nx * tl, y2: p[1] + ny * tl }));
        if (spec.tick_labels === false) return;
        const tex = tickTex[k] != null ? tickTex[k] : fmtValue(v, spec.decimals != null ? spec.decimals : (Number.isInteger(v) ? 0 : 2));
        const el = makeLabel({ size, color: spec.color }, {}, texts);
        el.innerHTML = texHtml(tex);
        placeLabel(el, [p[0] + nx * (tl + gap), p[1] + ny * (tl + gap)], anchor, 0);
        labels.push(el);
      });
      if (spec.label) {
        const L = typeof spec.label === 'string' ? { tex: spec.label } : spec.label;
        const mid = at((d0 + d1) / 2);
        // Clear the tick labels: their extent along the normal, plus half the axis label's height.
        const across = Math.abs(nx) >= Math.abs(ny)
          ? labels.reduce((m, l) => Math.max(m, l.textContent.length), 0) * 0.58 * size
          : (labels.length ? size * 1.25 : 0);
        const off = num(L.offset, tl + gap + across + gap + num(L.size, size * 1.1) * 0.7);
        const rot = L.rotate != null ? L.rotate : (Math.abs(uy) > Math.abs(ux) ? -90 : 0);
        const el = makeLabel({ size: num(L.size, size * 1.1), color: L.color || spec.color }, {}, texts);
        el.innerHTML = L.tex != null ? texHtml(L.tex) : richHtml(L.text || '');
        placeLabel(el, L.at ? pt(L.at) : [mid[0] + nx * off, mid[1] + ny * off], 'c', 0);
        if (rot) el.style.transform = `rotate(${rot}deg) translate(-50%, -50%)`;
        labels.push(el);
      }
      strokes.appendChild(g);
      labels.forEach((l) => l.classList.add('gz-ann-item'));
      it.els = [g, ...labels];
      it.update = () => {};
    }

    function buildNote(it) {
      const spec = it.spec;
      const r = num(spec.marker, 9);
      const pin = document.createElement('div');
      pin.className = 'gz-ann-pin gz-ann-item';
      pin.style.width = pin.style.height = u(2 * r);
      pin.style.fontSize = u(2 * r);
      pin.innerHTML = '<span class="gz-idle">?!</span><span class="gz-ring"></span><span class="gz-core"></span><span class="gz-dot"></span>';
      const bub = document.createElement('div');
      bub.className = 'gz-ann-bubble gz-ann-item';
      bub.style.fontSize = u(num(spec.size, 11.5));
      bub.style.maxWidth = u(num(spec.max_width, 240));
      bub.innerHTML = `<button type="button" class="gz-x" title="Close">×</button><div class="gz-ann-text"></div>`;
      const lead = svgEl('line', { class: 'gz-ann-leader gz-ann-item', stroke: RED, 'stroke-width': 1.6, 'stroke-linecap': 'round' });
      pins.appendChild(pin);
      leaders.appendChild(lead);
      bubbles.appendChild(bub);
      it.els = [pin, bub, lead];
      const gx = num(spec.gap_x, 28), gy = num(spec.gap_y, 22);
      it.update = () => {
        const p = it.props;
        bub.querySelector('.gz-ann-text').innerHTML = textHtml(spec, p);
        let place = spec.place && spec.place !== 'auto' ? spec.place : null;
        if (!place) place = ((p.y - vy) / vh < 0.25 ? 's' : 'n') + ((p.x - vx) / vw > 0.62 ? 'w' : 'e');
        const sx = place.includes('w') ? -1 : 1, sy = place.includes('s') ? 1 : -1;
        for (const el of [pin, bub]) { el.style.left = pctX(p.x); el.style.top = pctY(p.y); }
        bub.style.transform = `translate(${sx < 0 ? `calc(-100% - ${u(gx)})` : u(gx)}, ${sy < 0 ? `calc(-100% - ${u(gy)})` : u(gy)})`;
        // Leader: from the marker's rim to just inside the bubble's near corner.
        const ex = sx * (gx + 9), ey = sy * (gy + 9), l = Math.hypot(ex, ey), rr = r + 0.5;
        lead.setAttribute('x1', p.x + (ex / l) * rr); lead.setAttribute('y1', p.y + (ey / l) * rr);
        lead.setAttribute('x2', p.x + ex); lead.setAttribute('y2', p.y + ey);
        clamp();
      };
      // Nudge the bubble back inside the figure if it would stick out (the leader still meets it,
      // since the nudge only moves the bubble's far edges towards the marker).
      const clamp = () => {
        const R = root.getBoundingClientRect();
        if (!R.width) return;
        bub.style.translate = '';
        const b = bub.getBoundingClientRect(), pad = (4 * R.width) / vw;
        if (!b.width) return; // hidden: measured again when shown
        let dx = 0, dy = 0;
        if (b.right > R.right - pad) dx = R.right - pad - b.right;
        if (b.left + dx < R.left + pad) dx = R.left + pad - b.left;
        if (b.bottom > R.bottom - pad) dy = R.bottom - pad - b.bottom;
        if (b.top + dy < R.top + pad) dy = R.top + pad - b.top;
        const k = vw / R.width;
        if (dx || dy) bub.style.translate = `${u(dx * k)} ${u(dy * k)}`;
      };
      reclamp.add(clamp);
      it.clamp = clamp;
      it.isOpen = () => (it.override != null ? it.override : num(it.props.active, 0) >= 0.5);
      it.paint = () => {
        const on = it.isOpen();
        for (const el of it.els) el.classList.toggle('gz-on', on);
        if (on) bub.classList.remove('gz-peek');
      };
      const setOpen = (on) => {
        if (opts.onActivate) opts.onActivate(spec.id, on);
        else { it.override = on; it.paint(); }
      };
      bub.querySelector('.gz-x').addEventListener('click', (ev) => { ev.stopPropagation(); setOpen(false); });
      bub.addEventListener('pointerdown', (ev) => ev.stopPropagation());
      let peekTimer = null;
      const peek = (on) => {
        clearTimeout(peekTimer);
        if (on && !it.isOpen()) bub.classList.add('gz-peek');
        else if (!on) peekTimer = setTimeout(() => bub.classList.remove('gz-peek'), 250);
      };
      for (const el of [pin, bub]) {
        el.addEventListener('pointerenter', () => peek(true));
        el.addEventListener('pointerleave', () => peek(false));
      }
      pin.addEventListener('pointerdown', (ev) => {
        if (ev.button !== 0) return;
        ev.stopPropagation();
        ev.preventDefault();
        const rect = root.getBoundingClientRect();
        const toVb = (e) => [vx + ((e.clientX - rect.left) / rect.width) * vw, vy + ((e.clientY - rect.top) / rect.height) * vh];
        const start = toVb(ev), x0 = it.props.x, y0 = it.props.y;
        let moved = false, cur = [x0, y0];
        const onMove = (me) => {
          if (!opts.onMove) return;
          const q = toVb(me);
          if (!moved && Math.hypot((me.clientX - ev.clientX), (me.clientY - ev.clientY)) < 3) return;
          if (!moved) { moved = true; pin.classList.add('gz-drag'); bub.classList.remove('gz-peek'); }
          cur = [x0 + q[0] - start[0], y0 + q[1] - start[1]];
          if (opts.snap) cur = opts.snap(cur);
          it.props.x = cur[0]; it.props.y = cur[1];
          it.update();
        };
        const onUp = () => {
          global.removeEventListener('pointermove', onMove, true);
          global.removeEventListener('pointerup', onUp, true);
          pin.classList.remove('gz-drag');
          if (!moved) { bub.classList.remove('gz-peek'); if (!it.isOpen()) setOpen(true); return; }
          if (cur[0] !== x0 || cur[1] !== y0) opts.onMove(spec.id, cur);
        };
        global.addEventListener('pointermove', onMove, true);
        global.addEventListener('pointerup', onUp, true);
      });
    }

    const BUILD = { label: buildLabel, text: buildLabel, line: buildLine, arrow: buildLine, rect: buildRect, axis: buildAxis, note: buildNote };

    function paintVisibility(it) {
      const vis = num(it.props.visible, 1) * num(it.props.opacity, 1);
      for (const el of it.els) {
        el.classList.toggle('gz-hidden', vis <= 0.01);
        el.style.opacity = vis >= 0.999 ? '' : String(vis);
      }
      if (it.clamp && vis > 0.01) it.clamp();
    }

    function setAnnotations(list) {
      for (const it of items.values()) for (const el of it.els || []) el.remove();
      items.clear();
      reclamp.clear();
      for (const spec of list || []) {
        if (!spec || spec.id == null) continue;
        const kind = spec.kind || 'label';
        const build = BUILD[kind];
        if (!build) continue;
        const at = pt(spec.at || spec.from || (spec.points && spec.points[0]));
        const it = {
          spec: { ...spec, id: String(spec.id), kind },
          props: { visible: spec.visible === false ? 0 : 1, opacity: num(spec.opacity, 1), active: spec.active ? 1 : 0, x: at[0], y: at[1], rotate: num(spec.rotate, 0), value: spec.value },
          x0: at[0], y0: at[1], override: null,
        };
        build(it);
        it.update();
        if (it.paint) it.paint();
        paintVisibility(it);
        items.set(it.spec.id, it);
      }
    }

    // Apply engine values: { "@ann:<id>.<prop>": number, ... } (other keys are ignored).
    function apply(attrs) {
      let sceneMovedNotes = false;
      const touched = new Set();
      for (const [key, val] of Object.entries(attrs || {})) {
        if (!key.startsWith('@ann:')) continue;
        const dot = key.lastIndexOf('.');
        const it = items.get(key.slice(5, dot));
        if (!it) continue;
        const prop = key.slice(dot + 1);
        const v = typeof val === 'number' ? val : (Array.isArray(val) ? val[0] : parseFloat(val));
        if (it.props[prop] === v) continue;
        it.props[prop] = v;
        touched.add(it);
        if (it.spec.kind === 'note' && (prop === 'active' || prop === 'visible')) sceneMovedNotes = true;
      }
      // The scene changed a note (e.g. the next step): it takes back control of all notes.
      if (sceneMovedNotes) for (const it of items.values()) if (it.override != null) { it.override = null; touched.add(it); }
      for (const it of touched) {
        it.update();
        if (it.paint) it.paint();
        paintVisibility(it);
      }
    }

    setAnnotations(opts.annotations);
    return {
      root,
      apply,
      setAnnotations,
      get: (id) => items.get(String(id)),
      destroy() { if (ro) ro.disconnect(); root.remove(); },
    };
  }

  global.GizmoAnnotations = { createAnnotationLayer, texHtml, richHtml };
})(typeof globalThis !== 'undefined' ? globalThis : window);
// <<< gizmo-annotations

// ---------------------------------------------------------------------------
// Built-in Viewer 1: Keyframed SVG ('svg')
// ---------------------------------------------------------------------------

registerViewer('svg', async ({ el, viewId, vCfg, handle, sendInput, requestSync }) => {
  const svgUrl = vCfg.svg;
  const keyframesUrl = vCfg.keyframes || null;
  if (!svgUrl) return null;

  const [svgResp, kfResp] = await Promise.all([
    fetch(svgUrl),
    keyframesUrl ? fetch(keyframesUrl) : Promise.resolve(null),
  ]);
  if (!svgResp.ok) return null;
  const shadow = mountInShadow(el, await svgResp.text());

  const svgRoot = shadow.querySelector('svg');
  let applier = null;
  let annotations = null;
  if (svgRoot && kfResp && kfResp.ok) {
    const kfText = await kfResp.text();
    handle.configure_view(viewId, kfText);
    applier = createSvgApplier(svgRoot);
    // Annotation overlay (notes, TeX labels, lines, axes) declared next to the keyframes.
    let list = null;
    try { list = JSON.parse(kfText).annotations; } catch (_) {}
    if (Array.isArray(list) && list.length) {
      const vb = (svgRoot.getAttribute('viewBox') || '').trim().split(/[\s,]+/).map(Number);
      if (getComputedStyle(el).position === 'static') el.style.position = 'relative';
      annotations = globalThis.GizmoAnnotations.createAnnotationLayer(shadow, {
        viewBox: vb.length === 4 && vb[2] > 0 ? vb : [0, 0, svgRoot.clientWidth || 100, svgRoot.clientHeight || 100],
        annotations: list,
        fitTo: svgRoot,
        frame: el,
        katexCss: vCfg.katex_css || el.dataset.katexCss || undefined,
      });
    }
  }

  let panelDown = false;
  const panelNorm = (ev) => {
    const target = svgRoot || el;
    const r = target.getBoundingClientRect();
    return {
      nx: Math.min(1, Math.max(0, (ev.clientX - r.left) / Math.max(1, r.width))),
      ny: Math.min(1, Math.max(0, 1 - (ev.clientY - r.top) / Math.max(1, r.height))),
    };
  };

  el.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    panelDown = true;
    el.setPointerCapture(ev.pointerId);
    const { nx, ny } = panelNorm(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: true });
    requestSync(true);
  });
  el.addEventListener('pointermove', (ev) => {
    const { nx, ny } = panelNorm(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: panelDown });
    requestSync(panelDown);
  });
  const endPanel = (ev) => {
    if (!panelDown) return;
    panelDown = false;
    const { nx, ny } = panelNorm(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: false });
    requestSync(false);
  };
  el.addEventListener('pointerup', endPanel);
  el.addEventListener('pointercancel', endPanel);
  el.addEventListener('pointerleave', () => {
    sendInput({ type: 'pointer', nx: -1, ny: -1, pressed: false });
    requestSync(false);
  });
  if (el.dataset.zoom === 'true' || vCfg.zoom === true) {
    el.addEventListener(
      'wheel',
      (ev) => {
        ev.preventDefault();
        const { nx, ny } = panelNorm(ev);
        sendInput({ type: 'wheel', nx, ny, delta_y: ev.deltaY });
        requestSync(false);
      },
      { passive: false }
    );
  }

  return {
    apply(patch) {
      if (applier && patch && patch.attrs) {
        applier.apply(patch.attrs);
        if (annotations) annotations.apply(patch.attrs);
      }
    },
    exportSvg() {
      return svgRoot;
    },
  };
});

// ---------------------------------------------------------------------------
// Built-in Viewer 2: Data-Driven SVG Timeline ('timeline')
//   - Retained DOM layers: lane bands, clipped grid + marks, pooled/recycled
//     x-axis ticks, draggable playhead, draggable lanes & marks.
//   - Finite mode: moves playhead marker; optional zoom & horizontal pan.
//   - Rolling mode: freezes playhead at anchor_x (default 0.5) & slides/recycles ticks.
// ---------------------------------------------------------------------------

function decimateMinMaxSeries(times, values, tMin, tMax, maxBuckets) {
  const n = Math.min(times.length, values.length);
  if (n === 0) return [];
  let i0 = 0;
  while (i0 < n && times[i0] < tMin) i0++;
  if (i0 > 0) i0--;
  let i1 = i0;
  while (i1 < n && times[i1] <= tMax) i1++;
  if (i1 < n) i1++;

  const count = i1 - i0;
  if (count <= maxBuckets * 2) {
    const pts = [];
    for (let i = i0; i < i1; i++) pts.push([times[i], values[i]]);
    return pts;
  }

  const pts = [];
  const span = Math.max(1e-9, tMax - tMin);
  for (let b = 0; b < maxBuckets; b++) {
    const b0 = tMin + (b / maxBuckets) * span;
    const b1 = tMin + ((b + 1) / maxBuckets) * span;
    let loT = b0;
    let loV = Infinity;
    let hiT = b0;
    let hiV = -Infinity;
    let first = true;
    while (i0 < i1 && times[i0] <= b1) {
      const t = times[i0];
      const v = values[i0];
      if (first) {
        loT = t;
        loV = v;
        hiT = t;
        hiV = v;
        first = false;
      } else {
        if (v < loV) {
          loV = v;
          loT = t;
        }
        if (v > hiV) {
          hiV = v;
          hiT = t;
        }
      }
      i0++;
    }
    if (!first) {
      if (loT <= hiT) {
        pts.push([loT, loV]);
        if (hiT !== loT || hiV !== loV) pts.push([hiT, hiV]);
      } else {
        pts.push([hiT, hiV]);
        pts.push([loT, loV]);
      }
    }
  }
  return pts;
}

registerViewer('timeline', async ({ el, viewId, handle, sendInput, requestSync }) => {
  const SVG_W = 540;
  const PLOT_X0 = 58;
  const PLOT_X1 = 512;
  const PLOT_W = PLOT_X1 - PLOT_X0;
  const PLOT_Y0 = 40;
  const LANE_H = 33;
  const AXIS_BOTTOM_H = 43;
  const CLIP_ID = `tl-clip-${Math.random().toString(36).slice(2, 10)}`;

  const svg = svgEl('svg', {
    xmlns: SVG_NS,
    viewBox: `0 0 ${SVG_W} 200`,
    role: 'img',
    'aria-label': 'Interactive timeline',
    class: 'gizmo-timeline-svg',
  });

  const defs = svgEl('defs');
  const clipRect = svgEl('rect', { x: PLOT_X0, y: 0, width: PLOT_W, height: 200 });
  const clipPath = svgEl('clipPath', { id: CLIP_ID });
  clipPath.appendChild(clipRect);
  defs.appendChild(clipPath);
  svg.appendChild(defs);

  const bgRect = svgEl('rect', { x: 0, y: 0, width: SVG_W, height: 200, fill: '#ffffff' });
  const hintText = svgEl('text', {
    x: PLOT_X1,
    y: 19,
    'text-anchor': 'end',
    fill: '#94a3b8',
    'font-family': 'system-ui, -apple-system, sans-serif',
    'font-size': '9.5',
  });

  const lanesBgLayer = svgEl('g');
  const lanesHlLayer = svgEl('g', { 'pointer-events': 'none' });
  const laneLinesLayer = svgEl('g', { 'pointer-events': 'none' });
  const laneLabelsLayer = svgEl('g', {
    'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace',
    'font-size': '11',
    'text-anchor': 'end',
  });

  const plotClipped = svgEl('g', { 'clip-path': `url(#${CLIP_ID})` });
  const gridLayer = svgEl('g');
  const marksLayer = svgEl('g');
  plotClipped.append(gridLayer, marksLayer);

  const axisTickLabelsLayer = svgEl('g', {
    'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace',
    'font-size': '10.5',
    fill: '#475569',
    'text-anchor': 'middle',
  });
  const axisTitle = svgEl('text', {
    x: (PLOT_X0 + PLOT_X1) * 0.5,
    y: 190,
    'font-family': 'system-ui, -apple-system, sans-serif',
    'font-size': '11',
    'font-weight': '600',
    fill: '#64748b',
    'text-anchor': 'middle',
  });

  const playheadGroup = svgEl('g', {
    transform: `translate(${PLOT_X0},0)`,
    'pointer-events': 'none',
  });
  const phLine = svgEl('line', {
    x1: 0,
    y1: PLOT_Y0,
    x2: 0,
    y2: 150,
    stroke: '#dc2626',
    'stroke-width': '1.6',
    'stroke-opacity': '0.88',
  });
  const phTri = svgEl('polygon', { points: '-3.5,39 3.5,39 0,44', fill: '#dc2626' });
  const phBadge = svgEl('rect', {
    x: -26,
    y: 25.5,
    width: 52,
    height: 14,
    rx: 3.5,
    fill: '#dc2626',
  });
  const phLabel = svgEl(
    'text',
    {
      x: 0,
      y: 35.5,
      'text-anchor': 'middle',
      fill: '#ffffff',
      'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace',
      'font-size': '9.5',
      'font-weight': '700',
    },
    '0'
  );
  playheadGroup.append(phLine, phTri, phBadge, phLabel);

  svg.append(
    bgRect,
    hintText,
    lanesBgLayer,
    lanesHlLayer,
    laneLinesLayer,
    laneLabelsLayer,
    plotClipped,
    axisTickLabelsLayer,
    axisTitle,
    playheadGroup
  );
  mountInShadow(el, svg);

  // Retained state
  let scene = null;
  let lastFrame = null;
  let svgH = 200;
  let plotY1 = 150;
  const hlRects = [];
  const tickPool = []; // { k: number | null, line, label }
  let markNodes = []; // { mark, el, extras }
  let lastMarksViewKey = '';
  let lastPhXStr = '';
  let lastPhVisible = null;
  let lastPhText = '0';
  let lastHl = null;

  const mapT = (t, vMin, vMax) => PLOT_X0 + ((t - vMin) / Math.max(1e-9, vMax - vMin)) * PLOT_W;
  const xToT = (x, vMin, vMax) => vMin + ((x - PLOT_X0) / PLOT_W) * (vMax - vMin);

  const laneYRange = (laneIdx, override) => {
    if (override) return override;
    const lane = scene?.lanes?.[laneIdx];
    return lane?.y_range || [0, 1];
  };

  const mapYInLane = (laneIdx, val, override) => {
    const [yMin, yMax] = laneYRange(laneIdx, override);
    const yTop = PLOT_Y0 + laneIdx * LANE_H + 4;
    const yBot = PLOT_Y0 + (laneIdx + 1) * LANE_H - 4;
    const frac = (val - yMin) / Math.max(1e-9, yMax - yMin);
    return yBot - Math.min(1, Math.max(0, frac)) * (yBot - yTop);
  };

  function spanToYBounds(span) {
    const n = Math.max(1, scene?.lanes?.length || 1);
    if (!span || span.scope === 'all_lanes') return [PLOT_Y0, PLOT_Y0 + n * LANE_H];
    if (span.scope === 'single_lane') {
      const l = Math.min(n - 1, Math.max(0, span.lane || 0));
      return [PLOT_Y0 + l * LANE_H, PLOT_Y0 + (l + 1) * LANE_H];
    }
    if (span.scope === 'lane_range') {
      const a = Math.min(n - 1, Math.max(0, span.from || 0));
      const b = Math.min(n - 1, Math.max(a, span.to || a));
      return [PLOT_Y0 + a * LANE_H, PLOT_Y0 + (b + 1) * LANE_H];
    }
    return [PLOT_Y0, PLOT_Y0 + n * LANE_H];
  }

  function rebuildSceneStructure(newScene) {
    scene = newScene;
    const n = Math.max(1, scene.lanes.length);
    plotY1 = PLOT_Y0 + n * LANE_H;
    svgH = plotY1 + AXIS_BOTTOM_H;

    svg.setAttribute('viewBox', `0 0 ${SVG_W} ${svgH}`);
    bgRect.setAttribute('height', svgH);
    clipRect.setAttribute('height', svgH);
    phLine.setAttribute('y2', plotY1);
    const phCol = rgbaCss(scene.playhead_color, '#dc2626');
    phLine.setAttribute('stroke', phCol);
    phTri.setAttribute('fill', phCol);
    phBadge.setAttribute('fill', phCol);

    axisTitle.setAttribute('y', svgH - 8);
    axisTitle.textContent = scene.axis?.label || '';
    hintText.textContent = scene.hint || '';

    // Rebuild lanes
    lanesBgLayer.replaceChildren();
    lanesHlLayer.replaceChildren();
    laneLinesLayer.replaceChildren();
    laneLabelsLayer.replaceChildren();
    hlRects.length = 0;
    lastHl = null;

    scene.lanes.forEach((lane, i) => {
      const y = PLOT_Y0 + i * LANE_H;
      const bgFill = lane.bg_tint ? rgbaCss(lane.bg_tint) : i % 2 === 0 ? '#f8fafc' : '#ffffff';
      lanesBgLayer.appendChild(
        svgEl('rect', { x: PLOT_X0, y, width: PLOT_W, height: LANE_H, fill: bgFill })
      );
      const hl = svgEl('rect', {
        x: PLOT_X0,
        y,
        width: PLOT_W,
        height: LANE_H,
        fill: rgbaCss(lane.color),
        opacity: 0,
      });
      lanesHlLayer.appendChild(hl);
      hlRects.push(hl);

      laneLinesLayer.appendChild(
        svgEl('line', {
          x1: PLOT_X0,
          y1: y,
          x2: PLOT_X1,
          y2: y,
          stroke: lane.separator_before ? '#cbd5e1' : '#e2e8f0',
          'stroke-width': lane.separator_before ? '1.2' : '0.9',
        })
      );
      laneLabelsLayer.appendChild(
        svgEl(
          'text',
          {
            x: PLOT_X0 - 8,
            y: y + 20.5,
            fill: rgbaCss(lane.color),
            'font-weight': lane.draggable ? '600' : '700',
          },
          lane.label
        )
      );
    });
    laneLinesLayer.appendChild(
      svgEl('line', {
        x1: PLOT_X0,
        y1: plotY1,
        x2: PLOT_X1,
        y2: plotY1,
        stroke: '#94a3b8',
        'stroke-width': '1.2',
      })
    );

    // Clear tick pool on scene structure change so labels match new height
    gridLayer.replaceChildren();
    axisTickLabelsLayer.replaceChildren();
    tickPool.length = 0;

    // Rebuild mark nodes
    marksLayer.replaceChildren();
    markNodes = (scene.marks || []).map((mark) => {
      let node;
      if (mark.kind === 'pulse') {
        const h = LANE_H * (mark.height_frac || 0.66);
        const y = PLOT_Y0 + mark.lane * LANE_H + (LANE_H - h) * 0.5;
        node = svgEl('rect', {
          x: PLOT_X0,
          y: y.toFixed(1),
          width: 4,
          height: h.toFixed(1),
          rx: mark.rx ?? 3,
          fill: rgbaCss(mark.fill),
          stroke: mark.stroke ? rgbaCss(mark.stroke) : 'none',
          'stroke-width': mark.stroke ? mark.stroke_width ?? 1.2 : 0,
        });
      } else if (mark.kind === 'vline') {
        const [y0, y1] = spanToYBounds(mark.span);
        const g = svgEl('g');
        const line = svgEl('line', {
          x1: PLOT_X0,
          y1: y0,
          x2: PLOT_X0,
          y2: y1,
          stroke: rgbaCss(mark.color),
          'stroke-width': mark.width ?? 2,
          'stroke-linecap': 'round',
        });
        if (mark.dash) line.setAttribute('stroke-dasharray', mark.dash);
        g.appendChild(line);
        let badge = null;
        if (mark.badge) {
          badge = svgEl(
            'text',
            {
              x: PLOT_X0 + 3,
              y: y0 + 10,
              fill: rgbaCss(mark.color),
              'font-family': 'ui-monospace, SFMono-Regular, Menlo, monospace',
              'font-size': '9',
              'font-weight': '600',
            },
            mark.badge
          );
          g.appendChild(badge);
        }
        node = { group: g, line, badge, y0, y1 };
      } else if (mark.kind === 'series') {
        let times = mark.times || [];
        let values = mark.values || [];
        if (mark.buffer_channel && handle.view_buffer_f32) {
          const bt = handle.view_buffer_f32(viewId, `${mark.buffer_channel}.t`);
          const bv = handle.view_buffer_f32(viewId, `${mark.buffer_channel}.y`);
          if (bt && bv) {
            times = bt;
            values = bv;
          }
        }
        node = {
          el: svgEl('path', {
            fill: 'none',
            stroke: rgbaCss(mark.color),
            'stroke-width': mark.width ?? 1.75,
            'stroke-linejoin': 'round',
            'stroke-linecap': 'round',
          }),
          times,
          values,
        };
      } else if (mark.kind === 'span') {
        const [y0, y1] = spanToYBounds(mark.span);
        node = svgEl('rect', {
          x: PLOT_X0,
          y: y0,
          width: 4,
          height: y1 - y0,
          fill: rgbaCss(mark.fill),
        });
      } else if (mark.kind === 'arrow') {
        // Up (an event, where an interval starts) or down (where it ends), across most of its lane.
        const top = PLOT_Y0 + mark.lane * LANE_H + LANE_H * 0.14;
        const bottom = PLOT_Y0 + (mark.lane + 1) * LANE_H - LANE_H * 0.14;
        node = svgEl('path', {
          fill: 'none',
          stroke: rgbaCss(mark.color),
          'stroke-width': mark.width ?? 2,
          'stroke-linecap': 'round',
          'stroke-linejoin': 'round',
        });
        node.dataset.top = top;
        node.dataset.bottom = bottom;
      } else if (mark.kind === 'point') {
        const cy = mapYInLane(mark.lane, mark.y, mark.y_range);
        node = svgEl('circle', {
          cx: PLOT_X0,
          cy: cy.toFixed(1),
          r: mark.radius ?? 3,
          fill: rgbaCss(mark.fill),
        });
      }
      if (node) {
        const root = node.group || node.el || node;
        // What a test (or a reader's tool) can find: the mark's id and whether it can be dragged.
        if (mark.id) root.setAttribute('data-mark', mark.id);
        root.setAttribute('data-kind', mark.kind);
        if (mark.draggable) root.setAttribute('data-draggable', '');
        marksLayer.appendChild(root);
      }
      return { mark, node };
    });
    lastMarksViewKey = '';
  }

  // Recycled / pooled axis ticks (supports sliding Rolling mode without DOM churn)
  function updateTicks(vMin, vMax) {
    const span = Math.max(1e-6, vMax - vMin);
    const step = niceStep(span, 5);
    const kMin = Math.ceil(vMin / step - 1e-6);
    const kMax = Math.floor(vMax / step + 1e-6);

    const active = new Map();
    const free = [];
    for (const item of tickPool) {
      if (item.k !== null && item.k >= kMin && item.k <= kMax && !active.has(item.k)) {
        active.set(item.k, item);
      } else {
        item.k = null;
        free.push(item);
      }
    }

    const labelY = plotY1 + 16;
    for (let k = kMin; k <= kMax; k++) {
      let item = active.get(k);
      if (!item) {
        if (free.length > 0) {
          item = free.pop();
        } else {
          const line = svgEl('line', {
            x1: 0,
            y1: PLOT_Y0,
            x2: 0,
            y2: plotY1,
            stroke: '#e2e8f0',
            'stroke-width': '0.9',
            'stroke-dasharray': '3 3',
          });
          const label = svgEl('text', { x: 0, y: labelY });
          gridLayer.appendChild(line);
          axisTickLabelsLayer.appendChild(label);
          item = { k: null, line, label };
          tickPool.push(item);
        }
        item.k = k;
        const val = Math.abs(k * step) < step * 1e-9 ? 0 : k * step;
        item.label.textContent = formatSI(val);
      }
      const px = mapT(k * step, vMin, vMax);
      const pxStr = px.toFixed(1);
      item.line.setAttribute('x1', pxStr);
      item.line.setAttribute('x2', pxStr);
      item.line.setAttribute('y2', plotY1);
      item.line.setAttribute('visibility', 'visible');
      item.label.setAttribute('x', pxStr);
      item.label.setAttribute('y', labelY);
      item.label.setAttribute('visibility', px >= PLOT_X0 - 4 && px <= PLOT_X1 + 4 ? 'visible' : 'hidden');
    }

    for (const item of free) {
      item.line.setAttribute('visibility', 'hidden');
      item.label.setAttribute('visibility', 'hidden');
    }
  }

  function layoutMarks(vMin, vMax) {
    const viewKey = `${vMin.toFixed(4)}:${vMax.toFixed(4)}`;
    if (viewKey === lastMarksViewKey) return;
    lastMarksViewKey = viewKey;

    updateTicks(vMin, vMax);

    for (const { mark, node } of markNodes) {
      if (!node) continue;
      if (mark.kind === 'pulse') {
        const x0 = mapT(mark.t_start, vMin, vMax);
        const x1 = mapT(mark.t_end, vMin, vMax);
        const w = Math.max(2.5, x1 - x0);
        node.setAttribute('x', x0.toFixed(1));
        node.setAttribute('width', w.toFixed(1));
      } else if (mark.kind === 'vline') {
        const x = mapT(mark.t, vMin, vMax).toFixed(1);
        node.line.setAttribute('x1', x);
        node.line.setAttribute('x2', x);
        if (node.badge) node.badge.setAttribute('x', (Number(x) + 3).toFixed(1));
      } else if (mark.kind === 'span') {
        const x0 = mapT(mark.t_start, vMin, vMax);
        const x1 = mapT(mark.t_end, vMin, vMax);
        node.setAttribute('x', x0.toFixed(1));
        node.setAttribute('width', Math.max(1.0, x1 - x0).toFixed(1));
      } else if (mark.kind === 'arrow') {
        const x = mapT(mark.t, vMin, vMax);
        const top = Number(node.dataset.top);
        const bottom = Number(node.dataset.bottom);
        const [tip, tail] = mark.up ? [top, bottom] : [bottom, top];
        const head = mark.up ? 5 : -5;
        node.setAttribute(
          'd',
          `M${x.toFixed(1)},${tail.toFixed(1)}V${tip.toFixed(1)}M${(x - 4).toFixed(1)},${(tip + head).toFixed(1)}L${x.toFixed(1)},${tip.toFixed(1)}L${(x + 4).toFixed(1)},${(tip + head).toFixed(1)}`
        );
      } else if (mark.kind === 'point') {
        node.setAttribute('cx', mapT(mark.t, vMin, vMax).toFixed(1));
      } else if (mark.kind === 'series') {
        const pts = decimateMinMaxSeries(node.times, node.values, vMin, vMax, Math.round(PLOT_W));
        if (pts.length === 0) {
          node.el.setAttribute('d', '');
          continue;
        }
        let d = '';
        let prevX = 0;
        let prevY = 0;
        for (let i = 0; i < pts.length; i++) {
          const px = mapT(pts[i][0], vMin, vMax);
          const py = mapYInLane(mark.lane, pts[i][1], mark.y_range);
          if (i === 0) {
            d += `M${px.toFixed(1)},${py.toFixed(1)}`;
          } else if (mark.step) {
            d += `H${px.toFixed(1)}V${py.toFixed(1)}`;
          } else {
            d += `L${px.toFixed(1)},${py.toFixed(1)}`;
          }
          prevX = px;
          prevY = py;
        }
        void prevX;
        void prevY;
        node.el.setAttribute('d', d);
      }
    }
  }

  // Pointer & wheel interaction
  let dragState = null; // { kind: 'scrub'|'lane'|'mark'|'pan', ... }

  const svgPoint = (ev) => {
    const r = svg.getBoundingClientRect();
    return {
      x: ((ev.clientX - r.left) / Math.max(1, r.width)) * SVG_W,
      y: ((ev.clientY - r.top) / Math.max(1, r.height)) * svgH,
    };
  };

  const hitTest = (x, y) => {
    if (!scene || !lastFrame) return { lane: null, mark: null, onPlayhead: false, inPlot: false };
    const { view_min, view_max, t_now } = lastFrame;
    const n = scene.lanes.length;
    const inPlot = x >= PLOT_X0 && x <= PLOT_X1 && y >= PLOT_Y0 && y <= plotY1;
    const lane =
      inPlot && n > 0 ? Math.min(n - 1, Math.max(0, Math.floor((y - PLOT_Y0) / LANE_H))) : null;

    const phX = mapT(t_now, view_min, view_max);
    const onPlayhead =
      scene.playhead_draggable &&
      Math.abs(x - phX) <= 7 &&
      y >= 24 &&
      y <= plotY1;

    let hitMark = null;
    for (let i = (scene.marks || []).length - 1; i >= 0; i--) {
      const m = scene.marks[i];
      if ((!m.draggable && !m.removable) || !m.id) continue;
      if (m.kind === 'vline') {
        const [y0, y1] = spanToYBounds(m.span);
        if (y >= y0 && y <= y1 && Math.abs(x - mapT(m.t, view_min, view_max)) <= 6) {
          hitMark = m;
          break;
        }
      } else if (m.kind === 'arrow') {
        const y0 = PLOT_Y0 + m.lane * LANE_H;
        if (y >= y0 && y <= y0 + LANE_H && Math.abs(x - mapT(m.t, view_min, view_max)) <= 5) {
          hitMark = m;
          break;
        }
      } else if (m.kind === 'pulse') {
        const y0 = PLOT_Y0 + m.lane * LANE_H;
        if (y >= y0 && y <= y0 + LANE_H) {
          const x0 = mapT(m.t_start, view_min, view_max);
          const x1 = mapT(m.t_end, view_min, view_max);
          if (x >= x0 - 4 && x <= x1 + 4) {
            hitMark = m;
            break;
          }
        }
      } else if (m.kind === 'point') {
        const mx = mapT(m.t, view_min, view_max);
        const my = mapYInLane(m.lane, m.y, m.y_range);
        if (Math.hypot(x - mx, y - my) <= 8) {
          hitMark = m;
          break;
        }
      }
    }
    return { lane, mark: hitMark, onPlayhead, inPlot };
  };

  el.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0 || !scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { lane, mark, onPlayhead } = hitTest(x, y);
    const { view_min, view_max } = lastFrame;
    const t = xToT(Math.min(PLOT_X1, Math.max(PLOT_X0, x)), view_min, view_max);

    el.setPointerCapture(ev.pointerId);
    if (mark && ev.altKey && mark.removable) {
      ev.preventDefault();
      sendInput({ type: 'remove_mark', id: mark.id });
      requestSync(false);
      return;
    }
    if (mark && mark.draggable) {
      dragState = { kind: 'mark', id: mark.id, startT: t };
      sendInput({ type: 'drag_mark', id: mark.id, t, dt: 0, phase: 'start' });
    } else if (onPlayhead) {
      dragState = { kind: 'scrub' };
      sendInput({ type: 'scrub', t, phase: 'start' });
    } else if (lane !== null && scene.lanes[lane]?.draggable) {
      dragState = { kind: 'lane', lane, startT: t };
      sendInput({ type: 'drag_lane', lane, t, dt: 0, phase: 'start' });
    } else if (
      scene.axis?.mode?.mode === 'finite' &&
      scene.axis.mode.pannable &&
      x >= PLOT_X0 &&
      x <= PLOT_X1 &&
      y >= PLOT_Y0 &&
      (view_max - view_min) < (scene.axis.mode.t_max - scene.axis.mode.t_min) - 1e-4
    ) {
      dragState = { kind: 'pan', startX: x, origMin: view_min, origMax: view_max };
    } else if (scene.playhead_draggable && x >= PLOT_X0 && x <= PLOT_X1 && y >= 24) {
      dragState = { kind: 'scrub' };
      sendInput({ type: 'scrub', t, phase: 'start' });
    }
    if (dragState) {
      el.style.cursor = dragState.kind === 'pan' ? 'grabbing' : 'ew-resize';
      requestSync(false);
    }
  });

  el.addEventListener('pointermove', (ev) => {
    if (!scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { view_min, view_max } = lastFrame;
    const clampedX = Math.min(PLOT_X1, Math.max(PLOT_X0, x));

    if (dragState) {
      if (dragState.kind === 'pan') {
        const dt = ((dragState.startX - x) / PLOT_W) * (dragState.origMax - dragState.origMin);
        sendInput({
          type: 'viewport',
          view_min: dragState.origMin + dt,
          view_max: dragState.origMax + dt,
        });
      } else {
        const t = xToT(clampedX, view_min, view_max);
        if (dragState.kind === 'scrub') {
          sendInput({ type: 'scrub', t, phase: 'move' });
        } else if (dragState.kind === 'lane') {
          sendInput({ type: 'drag_lane', lane: dragState.lane, t, dt: t - dragState.startT, phase: 'move' });
        } else if (dragState.kind === 'mark') {
          sendInput({ type: 'drag_mark', id: dragState.id, t, dt: t - dragState.startT, phase: 'move' });
        }
      }
      requestSync(false);
      return;
    }

    const { lane, mark, onPlayhead, inPlot } = hitTest(x, y);
    const t = xToT(clampedX, view_min, view_max);
    if ((mark && mark.draggable) || onPlayhead) el.style.cursor = 'ew-resize';
    else if (mark && mark.removable) el.style.cursor = 'pointer';
    else if (lane !== null && scene.lanes[lane]?.draggable) el.style.cursor = 'grab';
    else if (inPlot && scene.playhead_draggable) el.style.cursor = 'crosshair';
    else el.style.cursor = 'default';

    sendInput({
      type: 'hover',
      lane: inPlot ? lane : null,
      mark_id: mark ? mark.id : null,
      t,
    });
    requestSync(false);
  });

  const endDrag = (ev) => {
    if (!dragState || !lastFrame) return;
    const { x } = svgPoint(ev);
    const t = xToT(Math.min(PLOT_X1, Math.max(PLOT_X0, x)), lastFrame.view_min, lastFrame.view_max);
    if (dragState.kind === 'scrub') {
      sendInput({ type: 'scrub', t, phase: 'end' });
    } else if (dragState.kind === 'lane') {
      sendInput({ type: 'drag_lane', lane: dragState.lane, t, dt: t - dragState.startT, phase: 'end' });
    } else if (dragState.kind === 'mark') {
      sendInput({ type: 'drag_mark', id: dragState.id, t, dt: t - dragState.startT, phase: 'end' });
    }
    dragState = null;
    el.style.cursor = 'default';
    requestSync(false);
  };
  el.addEventListener('pointerup', endDrag);
  el.addEventListener('pointercancel', endDrag);
  el.addEventListener('pointerleave', () => {
    if (!dragState) {
      el.style.cursor = 'default';
      sendInput({ type: 'leave' });
      requestSync(false);
    }
  });

  el.addEventListener('dblclick', (ev) => {
    if (!scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { lane, mark } = hitTest(x, y);
    if (mark || lane === null || !scene.lanes[lane]?.creatable) return;
    const t = xToT(Math.min(PLOT_X1, Math.max(PLOT_X0, x)), lastFrame.view_min, lastFrame.view_max);
    sendInput({ type: 'add_mark', lane, t });
    requestSync(false);
  });

  el.addEventListener('contextmenu', (ev) => {
    if (!scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { mark } = hitTest(x, y);
    if (mark && mark.removable) {
      ev.preventDefault();
      sendInput({ type: 'remove_mark', id: mark.id });
      requestSync(false);
    }
  });

  el.addEventListener(
    'wheel',
    (ev) => {
      if (!scene || !lastFrame) return;
      const mode = scene.axis?.mode;
      if (!mode || mode.mode !== 'finite' || !mode.zoomable) return;
      ev.preventDefault();
      const { x } = svgPoint(ev);
      const frac = Math.min(1, Math.max(0, (x - PLOT_X0) / PLOT_W));
      const { view_min, view_max } = lastFrame;
      const span = view_max - view_min;
      const anchor = view_min + frac * span;
      const factor = Math.min(1.35, Math.max(0.75, 1 + Math.max(-120, Math.min(120, ev.deltaY)) * 0.0018));
      const newSpan = span * factor;
      const newMin = anchor - frac * newSpan;
      sendInput({ type: 'viewport', view_min: newMin, view_max: newMin + newSpan });
      requestSync(false);
    },
    { passive: false }
  );

  return {
    apply(patch) {
      if (!patch) return;
      if (patch.scene) rebuildSceneStructure(patch.scene);
      if (patch.frame && scene) {
        lastFrame = patch.frame;
        const { t_now, view_min, view_max, hover_lane, active_lane } = patch.frame;
        layoutMarks(view_min, view_max);

        const phX = mapT(t_now, view_min, view_max);
        const phXStr = phX.toFixed(2);
        if (phXStr !== lastPhXStr) {
          lastPhXStr = phXStr;
          playheadGroup.setAttribute('transform', `translate(${phXStr},0)`);
        }
        const phVisible = phX >= PLOT_X0 - 1 && phX <= PLOT_X1 + 1;
        if (phVisible !== lastPhVisible) {
          lastPhVisible = phVisible;
          playheadGroup.setAttribute('visibility', phVisible ? 'visible' : 'hidden');
        }
        const unit = scene.axis?.unit || '';
        const mode = scene.axis?.mode;
        const tMin = mode?.mode === 'finite' ? mode.t_min : view_min;
        const tMax = mode?.mode === 'finite' ? mode.t_max : view_max;
        const nextPhText = formatFixedTime(t_now, tMin, tMax, unit);
        if (nextPhText !== lastPhText) {
          lastPhText = nextPhText;
          if (phLabel.firstChild && phLabel.firstChild.nodeType === 3) {
            phLabel.firstChild.data = nextPhText;
          } else {
            phLabel.textContent = nextPhText;
          }
        }

        const hl = active_lane ?? hover_lane ?? null;
        if (hl !== lastHl) {
          lastHl = hl;
          for (let i = 0; i < hlRects.length; i++) {
            const op = hl === i ? scene.lanes[i]?.highlight_opacity ?? 0.16 : 0;
            hlRects[i].setAttribute('opacity', op);
          }
        }
      }
    },
    exportSvg() {
      return svg;
    },
  };
});

// ---------------------------------------------------------------------------
// Built-in Viewer 3: WebGPU Canvas + Synchronized SVG Axes/Overlay ('gpu')
// ---------------------------------------------------------------------------

registerViewer('gpu', async ({ el, viewId, vCfg, handle, sendInput, requestSync, ownerDs }) => {
  const canvas = el.querySelector('.gizmo-canvas');
  if (!canvas) return null;

  const overlay = el.querySelector('.gizmo-overlay');
  const axisOpts = {
    xLabel: el.dataset.xLabel || vCfg.xLabel || ownerDs.xLabel || '',
    yLabel: el.dataset.yLabel || vCfg.yLabel || ownerDs.yLabel || '',
    xUnit: el.dataset.xUnit || vCfg.xUnit || ownerDs.xUnit || '',
    yUnit: el.dataset.yUnit || vCfg.yUnit || ownerDs.yUnit || '',
    xLog: (el.dataset.xLog || ownerDs.xLog) === 'true' || vCfg.xLog === true,
    yLog: (el.dataset.yLog || ownerDs.yLog) === 'true' || vCfg.yLog === true,
  };

  const readoutEl = document.createElement('div');
  readoutEl.className = 'gizmo-readout';
  el.appendChild(readoutEl);

  const printImg = document.createElement('img');
  printImg.className = 'gizmo-print-snapshot';
  printImg.alt = '';
  el.appendChild(printImg);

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
    stage: el,
    canvas,
    overlay,
    axesLayer,
    customLayer,
    crosshairLayer,
    readoutEl,
    printImg,
    axisOpts,
    stageW: Math.max(1, el.clientWidth),
    stageH: Math.max(1, el.clientHeight),
    bounds: null,
    lastBoundsKey: '',
    lastCustomSvg: '',
    crosshair: null,
  };

  function syncOverlayLayout(force = false) {
    if (!gv.overlay || !gv.axesLayer || !gv.customLayer || !gv.crosshairLayer) return;
    gv.overlay.setAttribute('viewBox', `0 0 ${gv.stageW} ${gv.stageH}`);
    if (!gv.bounds) {
      if (gv.lastBoundsKey !== '') {
        gv.axesLayer.replaceChildren();
        gv.crosshairLayer.replaceChildren();
        gv.lastBoundsKey = '';
        gv.crosshair = null;
      }
    } else {
      const b = gv.bounds;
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
  }

  const maxTex = handle.max_texture_dimension();
  const resizeObserver = new ResizeObserver((entries) => {
    for (const entry of entries) {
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
      sendInput({ type: 'resize', width, height });
      syncOverlayLayout(true);
      requestSync(true);
    }
  });
  resizeObserver.observe(el);

  let pointerDown = false;
  const normCoords = (ev) => {
    const rect = el.getBoundingClientRect();
    const nx = Math.min(1, Math.max(0, (ev.clientX - rect.left) / Math.max(1, rect.width)));
    const ny = Math.min(1, Math.max(0, 1 - (ev.clientY - rect.top) / Math.max(1, rect.height)));
    return { nx, ny, px: ev.clientX - rect.left, py: ev.clientY - rect.top };
  };
  const updateCrosshair = (ev) => {
    const b = gv.bounds;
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

  el.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    pointerDown = true;
    el.setPointerCapture(ev.pointerId);
    const { nx, ny } = normCoords(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: true });
    requestSync(true);
    updateCrosshair(ev);
  });
  el.addEventListener('pointermove', (ev) => {
    const { nx, ny } = normCoords(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: pointerDown });
    if (pointerDown) requestSync(false);
    updateCrosshair(ev);
  });
  const endPointer = (ev) => {
    if (!pointerDown) return;
    pointerDown = false;
    const { nx, ny } = normCoords(ev);
    sendInput({ type: 'pointer', nx, ny, pressed: false });
  };
  el.addEventListener('pointerup', endPointer);
  el.addEventListener('pointercancel', endPointer);
  el.addEventListener('pointerleave', () => {
    readoutEl.classList.remove('visible');
    if (gv.crosshair) {
      gv.crosshair.crossV.setAttribute('visibility', 'hidden');
      gv.crosshair.crossH.setAttribute('visibility', 'hidden');
    }
  });
  el.addEventListener('dblclick', (ev) => {
    if (!scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { lane, mark } = hitTest(x, y);
    if (mark || lane === null || !scene.lanes[lane]?.creatable) return;
    const t = xToT(Math.min(PLOT_X1, Math.max(PLOT_X0, x)), lastFrame.view_min, lastFrame.view_max);
    sendInput({ type: 'add_mark', lane, t });
    requestSync(false);
  });

  el.addEventListener('contextmenu', (ev) => {
    if (!scene || !lastFrame) return;
    const { x, y } = svgPoint(ev);
    const { mark } = hitTest(x, y);
    if (mark && mark.removable) {
      ev.preventDefault();
      sendInput({ type: 'remove_mark', id: mark.id });
      requestSync(false);
    }
  });

  el.addEventListener(
    'wheel',
    (ev) => {
      if (!(el.dataset.zoom === 'true' || vCfg.zoom === true || ownerDs.zoom === 'true')) return;
      ev.preventDefault();
      const { nx, ny } = normCoords(ev);
      sendInput({ type: 'wheel', nx, ny, delta_y: ev.deltaY });
      requestSync(false);
    },
    { passive: false }
  );

  // Send initial logical viewport size
  sendInput({ type: 'resize', width: gv.stageW, height: gv.stageH });

  return {
    gpuView: gv,
    apply(patch) {
      if (!patch) return;
      if ('bounds' in patch) {
        gv.bounds = patch.bounds;
        syncOverlayLayout(false);
      }
      if ('overlay_svg' in patch && gv.customLayer) {
        const custom = patch.overlay_svg || '';
        if (custom !== gv.lastCustomSvg) {
          gv.lastCustomSvg = custom;
          gv.customLayer.innerHTML = custom;
        }
      }
    },
  };
});

// ---------------------------------------------------------------------------
// Built-in Viewer 4: Capability-Aware Navigation / Controls ('nav')
//   - Viewer decides presentation (plain HTML or viewer config JSON).
//   - Gizmo advertises supported params/actions via `capabilities_json()`.
// ---------------------------------------------------------------------------

registerViewer('nav', async ({ el, vCfg, handle, capabilities, requestSync }) => {
  const navCfg = { ...vCfg };

  const paramMap = new Map((capabilities?.params || []).map((p) => [p.id, p]));
  const actionMap = new Map((capabilities?.actions || []).map((a) => [a.id, a]));
  const unsupportedMode = navCfg.unsupported || 'disable';

  // Authored layout from the manifest (`html`) when the page brings none of its own, e.g. a
  // layout built in Gizmo Studio's controls editor.
  const pageAuthored = el.querySelector('[data-ui-value], [data-action], [data-readout]') !== null;
  if (!pageAuthored && navCfg.html) {
    el.innerHTML = navCfg.html;
    el.classList.add('gizmo-controls');
  }

  const hasAuthored =
    el.querySelector('[data-ui-value], [data-action], [data-readout]') !== null;

  function buildAutoControls() {
    el.classList.add('gizmo-controls');
    const items = Array.isArray(navCfg.items)
      ? navCfg.items
      : [
          ...(capabilities?.actions || []).map((a) => a.id),
          ...(capabilities?.params || [])
            .filter((p) => p.kind !== 'step' && p.auto_nav !== false)
            .map((p) => p.id),
          ...(paramMap.has('step') ? ['step_readout'] : []),
          // Declared readouts: numeric ones (e.g. FSM variables) and the caption line.
          ...(capabilities?.readouts || [])
            .filter((r) => r.kind === 'number')
            .map((r) => ({ id: `readout:${r.id}`, readout: r.id })),
          ...(paramMap.has('step') || (capabilities?.readouts || []).some((r) => r.id === 'caption')
            ? ['caption']
            : []),
        ];

    // Items are ids, `{ id, label }`, `{ readout, label }`, or groups `{ group, items: [...] }`.
    const appendItems = (list, el) => {
    for (const rawItem of list) {
      if (rawItem && typeof rawItem === 'object' && Array.isArray(rawItem.items)) {
        const group = document.createElement('div');
        group.className = 'gizmo-controls-group';
        if (rawItem.group) {
          const title = document.createElement('span');
          title.className = 'gizmo-controls-title';
          title.textContent = rawItem.group;
          group.appendChild(title);
        }
        el.appendChild(group);
        appendItems(rawItem.items, group);
        continue;
      }
      const item = typeof rawItem === 'string' ? { id: rawItem } : rawItem;
      if (!item || !item.id) continue;

      if (
        item.readout ||
        item.id === 'caption' ||
        item.id === 'step_readout' ||
        item.id === 'time_readout'
      ) {
        const key =
          item.readout ||
          (item.id === 'step_readout'
            ? 'step'
            : item.id === 'time_readout'
              ? 'time'
              : item.id);
        const span = document.createElement('span');
        span.className = key === 'caption' ? 'gizmo-nav-caption' : 'gizmo-nav-readout';
        span.dataset.readout = key;
        // Labelled numeric readouts: "Label <value>".
        const rSpec = (capabilities?.readouts || []).find((r) => r.id === key && r.kind === 'number');
        const rLabel = item.label ?? rSpec?.label;
        if (rSpec && rLabel && key !== 'time') {
          const wrap = document.createElement('span');
          wrap.className = 'gizmo-nav-readout';
          wrap.append(`${rLabel} `, span);
          span.className = 'gizmo-nav-value';
          el.appendChild(wrap);
        } else {
          el.appendChild(span);
        }
        continue;
      }

      if (actionMap.has(item.id)) {
        const spec = actionMap.get(item.id);
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.dataset.action = spec.id;
        btn.textContent = item.label || spec.label;
        // A label the bar chose (an instance's own) stays; the engine's may follow its state.
        if (item.label && item.label !== spec.label) btn.dataset.ownLabel = '';
        el.appendChild(btn);
        continue;
      }

      if (paramMap.has(item.id)) {
        const spec = paramMap.get(item.id);
        const labelText = item.label || spec.label;
        if (spec.kind === 'float') {
          const lbl = document.createElement('label');
          lbl.textContent = `${labelText} `;
          const input = document.createElement('input');
          input.type = 'range';
          input.dataset.uiValue = spec.id;
          input.min = String(spec.min);
          input.max = String(spec.max);
          if (spec.step !== undefined && spec.step !== null) input.step = String(spec.step);
          if (spec.unit) input.dataset.unit = spec.unit;
          input.value = String(spec.default ?? spec.min);
          lbl.appendChild(input);
          el.appendChild(lbl);
        } else if (spec.kind === 'bool') {
          const lbl = document.createElement('label');
          const input = document.createElement('input');
          input.type = 'checkbox';
          input.dataset.uiValue = spec.id;
          input.checked = (spec.default ?? 0) >= 0.5;
          lbl.append(input, ` ${labelText}`);
          el.appendChild(lbl);
        } else if (spec.kind === 'choice') {
          const lbl = document.createElement('label');
          lbl.textContent = `${labelText} `;
          const sel = document.createElement('select');
          sel.dataset.uiValue = spec.id;
          (spec.options || []).forEach((opt, idx) => {
            const o = document.createElement('option');
            o.value = String(idx);
            o.textContent = opt;
            sel.appendChild(o);
          });
          sel.value = String(Math.round(spec.default ?? 0));
          lbl.appendChild(sel);
          el.appendChild(lbl);
        } else if (spec.kind === 'step') {
          const span = document.createElement('span');
          span.className = 'gizmo-nav-readout';
          span.dataset.readout = 'step';
          el.appendChild(span);
        }
        continue;
      }

      if (capabilities && unsupportedMode === 'disable') {
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'gizmo-unsupported';
        btn.disabled = true;
        btn.title = `Unsupported by this gizmo: ${item.id}`;
        btn.textContent = item.label || item.id;
        el.appendChild(btn);
      }
    }
    };
    appendItems(items, el);
  }

  if (!hasAuthored) {
    buildAutoControls();
  }

  const readVal = (ctrl) => (ctrl.type === 'checkbox' ? (ctrl.checked ? 1.0 : 0.0) : parseFloat(ctrl.value));
  const navControls = [];
  for (const ctrl of el.querySelectorAll('[data-ui-value]')) {
    const id = ctrl.dataset.uiValue;
    const spec = paramMap.get(id);
    if (capabilities && (!spec || spec.writable === false)) {
      ctrl.disabled = true;
      ctrl.classList.add('gizmo-unsupported');
      if (unsupportedMode === 'hide') {
        (ctrl.closest('label') || ctrl).hidden = true;
      }
      continue;
    }
    if (spec && spec.kind === 'float') {
      if (!ctrl.min) ctrl.min = String(spec.min);
      if (!ctrl.max) ctrl.max = String(spec.max);
      if (!ctrl.step && spec.step !== undefined && spec.step !== null) ctrl.step = String(spec.step);
      if (!ctrl.dataset.unit && spec.unit) ctrl.dataset.unit = spec.unit;
    }
    let valSpan = null;
    if (ctrl.type === 'range' && ctrl.parentElement) {
      valSpan = ctrl.parentElement.querySelector('.gizmo-val');
      if (!valSpan) {
        valSpan = document.createElement('span');
        valSpan.className = 'gizmo-val';
        ctrl.parentElement.appendChild(valSpan);
      }
    }
    const formatDisplay = (v) => (ctrl.dataset.unit ? formatSI(v, ctrl.dataset.unit) : String(v));
    const applyCtrl = () => {
      const v = readVal(ctrl);
      if (Number.isFinite(v)) {
        handle.set_ui_value(id, v);
        if (valSpan) valSpan.textContent = formatDisplay(v);
        requestSync(true);
      }
    };
    const setFromRust = (v) => {
      if (ctrl.type === 'checkbox') {
        ctrl.checked = v >= 0.5;
      } else {
        ctrl.value = String(v);
        if (valSpan) valSpan.textContent = formatDisplay(Number(ctrl.value));
      }
    };
    const initVal = handle.get_ui_value(id);
    if (initVal !== undefined && Number.isFinite(initVal)) {
      setFromRust(initVal);
    } else if (valSpan) {
      valSpan.textContent = formatDisplay(readVal(ctrl));
    }
    ctrl.addEventListener('input', applyCtrl);
    ctrl.addEventListener('change', applyCtrl);
    navControls.push({ id, el: ctrl, setFromRust });
  }

  const navActions = [];
  for (const btn of el.querySelectorAll('[data-action]')) {
    const act = btn.dataset.action;
    if (capabilities && !actionMap.has(act)) {
      btn.disabled = true;
      btn.classList.add('gizmo-unsupported');
      if (unsupportedMode === 'hide') btn.hidden = true;
      continue;
    }
    btn.addEventListener('click', () => {
      handle.action(act);
      requestSync(true);
    });
    navActions.push({ act, btn, own: hasAuthored || 'ownLabel' in btn.dataset });
  }

  const readouts = Array.from(el.querySelectorAll('[data-readout]')).map((node) => ({
    key: node.dataset.readout,
    node,
  }));
  const readoutSpecs = new Map((capabilities?.readouts || []).map((r) => [r.id, r]));

  function applyCapabilities(caps) {
    if (!caps) return;
    const pMap = new Map((caps.params || []).map((p) => [p.id, p]));
    const aMap = new Map((caps.actions || []).map((a) => [a.id, a]));
    for (const nc of navControls) {
      const spec = pMap.get(nc.id);
      const ok = Boolean(spec && spec.writable !== false && spec.enabled !== false);
      nc.el.disabled = !ok;
      nc.el.classList.toggle('gizmo-unsupported', !ok);
      if (unsupportedMode === 'hide') {
        (nc.el.closest('label') || nc.el).hidden = !ok;
      }
    }
    for (const na of navActions) {
      const spec = aMap.get(na.act);
      const ok = Boolean(spec && spec.enabled !== false);
      na.btn.disabled = !ok;
      na.btn.classList.toggle('gizmo-unsupported', !ok);
      if (unsupportedMode === 'hide') {
        na.btn.hidden = !ok;
      } else if (spec && spec.label && na.act !== 'pause' && !na.own) {
        na.btn.textContent = spec.label;
      }
    }
  }

  return {
    apply(patch) {
      if (!patch) return;
      if (patch.capabilities) applyCapabilities(patch.capabilities);
      for (const nc of navControls) {
        if (document.activeElement === nc.el) continue;
        const v = patch.values && nc.id in patch.values ? patch.values[nc.id] : handle.get_ui_value(nc.id);
        if (v !== undefined && Number.isFinite(v) && Math.abs(v - readVal(nc.el)) > 1e-4) {
          nc.setFromRust(v);
        }
      }
      for (const na of navActions) {
        if (na.act === 'pause' && 'playing' in patch) {
          const label = patch.playing ? 'Pause' : 'Play';
          if (na.btn.textContent !== label) na.btn.textContent = label;
        }
      }
      for (const r of readouts) {
        if (r.key === 'caption' && 'caption' in patch) {
          r.node.textContent = patch.caption || '';
        } else if (r.key === 'state' && 'state_label' in patch) {
          r.node.textContent = patch.state_label || '';
        } else if (r.key === 'step' && 'step_index' in patch) {
          const lbl = patch.step_label ? `: ${patch.step_label}` : '';
          r.node.textContent = `Step ${patch.step_index + 1} / ${patch.step_count}${lbl}`;
        } else if (r.key === 'time' && 't_now' in patch) {
          r.node.textContent = formatFixedTime(
            patch.t_now,
            patch.t_min ?? 0,
            patch.t_max ?? 10,
            patch.unit || ''
          );
        } else if (patch.readouts && r.key in patch.readouts) {
          // Engine-advertised readouts (capabilities.readouts) published by id.
          const v = patch.readouts[r.key];
          const spec = readoutSpecs.get(r.key);
          r.node.textContent =
            typeof v === 'number' ? formatSI(v, spec?.unit || r.node.dataset.unit || '') : String(v ?? '');
        }
      }
    },
  };
});

// ---------------------------------------------------------------------------
// Instance Discovery & Multi-View Mounting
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
  mergeObj(registeredManifests.get(group.key));
  return merged;
}

/** Panel/footer elements for an instance's views (svg, timeline, gpu panels; nav in the footer). */
function buildInstanceFigure(fig, m, key) {
  const panels = document.createElement('div');
  panels.className = 'gizmo-panels';
  if (m.panel_columns) panels.style.gridTemplateColumns = m.panel_columns;
  const footer = [];
  for (const [slot, v] of Object.entries(m.views || {})) {
    let el;
    if (v.kind === 'gpu') {
      el = document.createElement('div');
      el.className = 'gizmo-stage';
      el.innerHTML = '<canvas class="gizmo-canvas"></canvas><svg class="gizmo-overlay" aria-hidden="true"></svg>';
    } else {
      el = document.createElement('div');
      el.className = v.kind === 'nav' ? '' : 'gizmo-panel';
      el.dataset.viewKind = v.kind;
    }
    el.dataset.gizmo = key;
    el.dataset.view = slot;
    if (v.aspect_ratio) el.style.aspectRatio = v.aspect_ratio;
    if (v.kind === 'nav') footer.push(el);
    else panels.appendChild(el);
  }
  fig.replaceChildren();
  if (panels.childElementCount) fig.appendChild(panels);
  for (const el of footer) fig.appendChild(el);
  if (m.caption) {
    const cap = document.createElement('figcaption');
    cap.textContent = m.caption;
    fig.appendChild(cap);
  }
}

// ---------------------------------------------------------------------------
// Package instances (docs/packages.md): <figure data-gizmo-src="…/instances/<slug>/"> holding
//
//   instance.json                   the instance document ("gizmo": "<id>@<version>")
//   assets/…                        files it references ({ "asset": "assets/…" })
//   generated/views/<slot>/…        written by the package: view.svg, keyframes.json, controls.json
//
// The package's module is `data-package` on the figure, else `../../packages/<id>/package.js`
// (a bundle's layout). It creates the engine from the document (`package_create`); the views
// come from the package's manifest and the generated files.
// ---------------------------------------------------------------------------

/** `<id>` of an instance document's `"gizmo": "<id>@<version>"`. */
export function packageIdOf(doc) {
  const g = doc && doc.gizmo;
  const at = typeof g === 'string' ? g.lastIndexOf('@') : -1;
  if (at <= 0) throw new Error('instance.json: `gizmo` must be "<id>@<version>"');
  return g.slice(0, at);
}

/** Paths of the files an instance document references (`{ "asset": path }`, anywhere). */
export function assetPathsOf(doc, out = new Set()) {
  if (Array.isArray(doc)) for (const v of doc) assetPathsOf(v, out);
  else if (doc && typeof doc === 'object') {
    if (typeof doc.asset === 'string') out.add(doc.asset);
    for (const v of Object.values(doc)) assetPathsOf(v, out);
  }
  return out;
}

/** A nav bar's items from a package's `controls.json` (`{ items: [{ id, kind, label }], html? }`). */
function navItemsOf(controls) {
  return (controls.items || []).map((it) =>
    it.kind === 'output' ? { id: `readout:${it.id}`, readout: it.id, label: it.label } : { id: it.id, label: it.label }
  );
}

let packageInstanceCounter = 0;

/**
 * Set up `fig` to show a package instance; `initGizmos(fig)` (or the page's own) then mounts it.
 *
 *   module   URL of the package's module (or a key given to `registerWasmModule`)
 *   doc      the instance document (object)
 *   assets   Map path → Uint8Array of the files it references
 *   file     async (path) → URL of a generated file (`views/<slot>/view.svg`)
 *   text     async (path) → text of a generated file
 */
export async function definePackageInstance(fig, { module, doc, assets, file, text }) {
  const id = packageIdOf(doc);
  const wasm = await loadWasmModule(module);
  if (typeof wasm.package_views !== 'function') throw new Error(`${module} is not a gizmo package module`);
  const viewsJson = wasm.package_views(id);
  if (viewsJson == null) throw new Error(`the package module has no \`${id}\``);
  const views = {};
  // The instance's `layout` places them: `{ columns, views: { <slot>: { aspect_ratio, … } } }`
  // (its view settings override the package's).
  for (const v of JSON.parse(viewsJson)) {
    const r = { kind: v.kind, ...(v.props || {}), ...(doc.layout?.views?.[v.slot] || {}) };
    if (v.kind === 'svg') {
      r.svg = await file(`views/${v.slot}/view.svg`);
      r.keyframes = await file(`views/${v.slot}/keyframes.json`);
    } else if (v.kind === 'nav') {
      const controls = JSON.parse(await text(`views/${v.slot}/controls.json`));
      if (controls.html) r.html = controls.html;
      else r.items = navItemsOf(controls);
    }
    views[v.slot] = r;
  }
  const docText = JSON.stringify(doc);
  const key = `${id}#package-${++packageInstanceCounter}`;
  fig.classList.add('gizmo');
  defineGizmo(key, {
    wasm: module,
    views,
    create: (w) => w.package_create(id, docText, assets),
    createGpu: (w, viewId, canvas) => w.package_create_gpu(id, docText, assets, viewId, canvas),
  });
  buildInstanceFigure(fig, { views, caption: doc.caption, panel_columns: doc.layout?.columns }, key);
  return { id, key };
}

/** Set up a figure from a package instance folder; false if `base` has no instance.json. It runs
 * the instance as generated (`generated/instance.json`: adapted blocks filled in), so the page's
 * module needs no adaptor. */
async function expandPackageFolder(fig, base) {
  const resp = await fetch(new URL('generated/instance.json', base));
  if (!resp.ok) {
    if (!(await fetch(new URL('instance.json', base))).ok) return false;
    throw new Error('generated/instance.json is missing (run `gizmo generate`)');
  }
  const doc = await resp.json();
  const id = packageIdOf(doc);
  const module = new URL(fig.dataset.package || `../../packages/${id}/package.js`, fig.dataset.package ? document.baseURI : base).href;
  const assets = new Map();
  for (const path of assetPathsOf(doc)) {
    const r = await fetch(new URL(path, base));
    if (!r.ok) throw new Error(`${path}: HTTP ${r.status}`);
    assets.set(path, new Uint8Array(await r.arrayBuffer()));
  }
  const gen = (path) => new URL(`generated/${path}`, base).href;
  await definePackageInstance(fig, {
    module,
    doc,
    assets,
    file: async (path) => gen(path),
    text: async (path) => {
      const r = await fetch(gen(path));
      if (!r.ok) throw new Error(`generated/${path}: HTTP ${r.status} (run \`gizmo generate\`)`);
      return r.text();
    },
  });
  return true;
}

async function expandInstanceFigures(root) {
  for (const fig of root.querySelectorAll('[data-gizmo-src]')) {
    if (fig.dataset.gizmoExpanded === 'true') continue;
    fig.dataset.gizmoExpanded = 'true';
    const base = new URL(fig.dataset.gizmoSrc.replace(/\/?$/, '/'), document.baseURI);
    try {
      if (!(await expandPackageFolder(fig, base))) throw new Error('no instance.json here');
    } catch (err) {
      console.warn(`[gizmo] ${base.href}:`, err);
      renderFallback(fig, '', err?.message || String(err));
    }
  }
}

async function mountGizmoGroup(group) {
  for (const r of group.roots) r.dataset.gizmoMounted = 'true';

  const name = group.type;
  const manifest = await resolveManifest(group);
  const viewsManifest = manifest.views || {};
  const ownerDs = group.roots.find((r) => r.dataset)?.dataset || {};
  const wasmUrlOverride = manifest.wasm || group.roots.find((r) => r.dataset.wasm)?.dataset.wasm || null;

  const candidateViewEls = queryInGroup(group, '.gizmo-stage, [data-view]').filter(
    (el) => el.tagName !== 'SCRIPT'
  );
  const specs = candidateViewEls.map((el) => {
    // A view slot (`data-view` / manifest `views` key) binds to an engine channel, which is
    // the slot id unless the slot names another (`channel`), so two slots can show one
    // channel with different settings (e.g. a toolbar and a caption, both on `nav`).
    const slotId = el.dataset.view || 'main';
    const vCfg = viewsManifest[slotId] || {};
    const viewId = el.dataset.channel || vCfg.channel || slotId;
    const hasCanvas = el.querySelector('.gizmo-canvas') !== null;
    const kind =
      el.dataset.viewKind ||
      vCfg.kind ||
      (hasCanvas
        ? 'gpu'
        : vCfg.svg
          ? 'svg'
          : viewId === 'nav'
            ? 'nav'
            : 'timeline');
    return { el, slotId, viewId, vCfg, kind, hasCanvas };
  });

  if (specs.length === 0) return;

  const gpuSpecs = specs.filter((s) => s.kind === 'gpu' && s.hasCanvas);
  const poster =
    manifest.poster || group.roots.find((r) => r.dataset.poster)?.dataset.poster || '';
  if (gpuSpecs.length > 0) {
    const support = await checkWebGpuSupport();
    if (!support.ok) {
      for (const { el } of gpuSpecs) {
        renderFallback(el, el.dataset.poster || poster, support.reason);
      }
      return;
    }
  }

  const dpr = window.devicePixelRatio || 1;
  for (const s of gpuSpecs) {
    const canvas = s.el.querySelector('.gizmo-canvas');
    const rect = s.el.getBoundingClientRect();
    canvas.width = Math.max(1, Math.round(rect.width * dpr));
    canvas.height = Math.max(1, Math.round(rect.height * dpr));
    s.canvas = canvas;
  }

  let handle;
  try {
    const wasm = await loadWasmModule(wasmUrlOverride);
    if (manifest.create && gpuSpecs.length > 0) {
      // A package instance with GPU views: created on the first canvas, the others attached.
      const first = gpuSpecs[0];
      handle = await manifest.createGpu(wasm, first.viewId, first.canvas);
      for (let i = 1; i < gpuSpecs.length; i++) {
        await handle.add_canvas(gpuSpecs[i].viewId, gpuSpecs[i].canvas);
      }
    } else if (manifest.create) {
      // A package instance: its package creates the engine from the instance document.
      handle = await manifest.create(wasm);
    } else {
      throw new Error(`${group.key}: not a package instance (no instance.json)`);
    }
  } catch (err) {
    const msg = err?.message || String(err);
    const target = specs[0]?.el || group.roots[0];
    renderFallback(target, poster, msg);
    return;
  }

  const exportEnabled =
    manifest.export === true ||
    group.roots.some((r) => r.dataset.export === 'true') ||
    queryInGroup(group, '[data-export="true"]').length > 0;

  let paused = false;
  let rafId = 0;
  let lastTime = performance.now();
  let recordingFixedDt = 0;
  const visibleViews = new Set();

  const mountedViews = [];
  const patchListeners = new Set();
  let capabilities = null;
  function syncViews(force = false) {
    const byViewId = new Map();
    for (const mv of mountedViews) {
      let list = byViewId.get(mv.viewId);
      if (!list) {
        list = [];
        byViewId.set(mv.viewId, list);
      }
      list.push(mv);
    }
    for (const [viewId, targets] of byViewId.entries()) {
      const patchJson = handle.poll_view(viewId, force);
      if (!patchJson) continue;
      let patch;
      try {
        patch = JSON.parse(patchJson);
      } catch (err) {
        console.warn(`[gizmo:${name}] Failed to parse patch for '${viewId}':`, err);
        continue;
      }
      if (patch && patch.capabilities) capabilities = patch.capabilities;
      for (const fn of patchListeners) {
        try {
          fn(viewId, patch);
        } catch (err) {
          console.warn(`[gizmo:${name}] Patch listener failed:`, err);
        }
      }
      for (const mv of targets) {
        try {
          mv.instance.apply(patch);
        } catch (err) {
          console.warn(`[gizmo:${name}] Failed to apply patch for '${viewId}':`, err);
        }
      }
    }
  }

  function requestSync(fromInteraction = false) {
    if (fromInteraction) syncUiValues(true);
    syncViews(false);
    if (paused && gpuSpecs.length > 0) renderOnce(0);
  }

  const refreshCapabilities = () => {
    try {
      const capsJson = handle.capabilities_json?.();
      if (capsJson) capabilities = JSON.parse(capsJson);
    } catch (err) {
      console.warn(`[gizmo:${name}] Failed to parse capabilities:`, err);
    }
  };

  // Mount non-'nav' views first (so e.g. 'svg' configures keyframes before 'nav' inspects them)
  const orderedSpecs = [
    ...specs.filter((s) => s.kind !== 'nav'),
    ...specs.filter((s) => s.kind === 'nav'),
  ];
  // Initial UI values from the manifest (`values: { id: number }`), applied once the content
  // views are configured (some engines learn their params from e.g. keyframes) and before
  // `nav` reads them.
  let initialValuesApplied = false;
  const applyInitialValues = () => {
    if (initialValuesApplied) return;
    initialValuesApplied = true;
    const vals = manifest.values;
    if (!vals || typeof vals !== 'object') return;
    for (const [id, v] of Object.entries(vals)) {
      const num = typeof v === 'boolean' ? (v ? 1 : 0) : Number(v);
      if (Number.isFinite(num)) handle.set_ui_value(id, num);
    }
  };
  let navCapabilitiesReady = false;
  for (const spec of orderedSpecs) {
    if (spec.kind === 'nav' && !navCapabilitiesReady) {
      applyInitialValues();
      refreshCapabilities();
      navCapabilitiesReady = true;
    }
    const factory = viewerRegistry.get(spec.kind);
    if (!factory) {
      console.warn(`[gizmo:${name}] No viewer registered for kind '${spec.kind}'`);
      continue;
    }
    try {
      const instance = await factory({
        el: spec.el,
        viewId: spec.viewId,
        vCfg: spec.vCfg,
        handle,
        capabilities,
        manifest,
        group,
        ownerDs,
        sendInput: (ev) => handle.view_input(spec.viewId, JSON.stringify(ev)),
        requestSync,
      });
      if (instance) {
        mountedViews.push({ ...spec, instance });
      }
    } catch (err) {
      console.warn(`[gizmo:${name}] Failed to mount '${spec.kind}' view '${spec.viewId}':`, err);
    }
  }
  applyInitialValues();

  function readUiValue(el) {
    if (el.type === 'checkbox') return el.checked ? 1.0 : 0.0;
    return parseFloat(el.value);
  }

  const navRoots = new Set(mountedViews.filter((v) => v.kind === 'nav').map((v) => v.el));
  const inNavRoot = (el) => {
    for (const nr of navRoots) {
      if (nr.contains(el)) return true;
    }
    return false;
  };

  const uiControls = [];
  for (const el of queryInGroup(group, '[data-ui-value]')) {
    if (inNavRoot(el)) continue;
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

  const pauseBtns = [];
  function syncUiValues(force = false) {
    for (const uc of uiControls) {
      if (!force && document.activeElement === uc.el) continue;
      const v = handle.get_ui_value(uc.name);
      if (v === undefined || !Number.isFinite(v)) continue;
      const cur = readUiValue(uc.el);
      if (Math.abs(v - cur) > 1e-4) uc.setFromRust(v);
    }
    if (pauseBtns.length > 0) {
      const rustPlaying = handle.get_ui_value('playing');
      if (rustPlaying !== undefined) {
        const label = rustPlaying >= 0.5 ? 'Pause' : 'Play';
        for (const btn of pauseBtns) {
          if (btn.textContent !== label) btn.textContent = label;
        }
      }
    }
  }

  for (const btn of queryInGroup(group, '[data-action]')) {
    if (inNavRoot(btn)) continue;
    const act = btn.dataset.action;
    if (act === 'pause') pauseBtns.push(btn);
    btn.addEventListener('click', () => {
      if (act === 'pause' && handle.get_ui_value('playing') === undefined) {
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
        syncViews(false);
        if (paused) renderOnce(0);
      }
    });
  }

  const mountedGpuViews = mountedViews.map((v) => v.instance.gpuView).filter(Boolean);
  const svgExportable = () => mountedViews.map((v) => v.instance.exportSvg?.()).filter(Boolean);

  if (exportEnabled) {
    let controls = queryInGroup(group, '.gizmo-controls')[0];
    if (!controls) {
      controls = document.createElement('div');
      controls.className = 'gizmo-controls';
      const anchor = mountedViews[0]?.el || group.roots[0];
      anchor.after(controls);
    }
    const bar = document.createElement('div');
    bar.className = 'gizmo-export-bar';

    if (mountedGpuViews.length > 0) {
      const pngBtn = document.createElement('button');
      pngBtn.type = 'button';
      pngBtn.textContent = 'PNG';
      pngBtn.title = 'Save snapshot as PNG (includes SVG axes)';
      pngBtn.addEventListener('click', () => exportPng(mountedGpuViews[0]));

      const webmBtn = document.createElement('button');
      webmBtn.type = 'button';
      webmBtn.textContent = '5s WebM';
      webmBtn.title = 'Record a 5-second fixed-dt WebM loop for slides';
      webmBtn.addEventListener('click', () => exportWebm(mountedGpuViews[0].canvas, webmBtn));

      bar.append(pngBtn, webmBtn);
    } else if (svgExportable().length > 0) {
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
    const svgs = svgExportable();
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
      syncViews(false);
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

  const allViewEls = mountedViews.map((v) => v.el);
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

  if (mountedGpuViews.length > 0) {
    installPrintHooks();
    activeInstances.add({
      capturePrintSnapshot() {
        for (const gv of mountedGpuViews) {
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
        for (const gv of mountedGpuViews) {
          gv.printImg.classList.remove('ready');
          gv.canvas.classList.remove('has-print-snapshot');
        }
      },
    });
  }

  renderOnce(0);
  scheduleLoop();

  if (!capabilities) refreshCapabilities();
  const introspection = {
    key: group.key,
    name,
    handle,
    manifest,
    get capabilities() {
      return capabilities;
    },
    views: mountedViews.map(({ slotId, viewId, kind, el }) => ({ slot: slotId, channel: viewId, kind, el })),
    /** Call `fn(channel, patch)` for every view patch; returns an unsubscribe function. */
    onPatch(fn) {
      patchListeners.add(fn);
      return () => patchListeners.delete(fn);
    },
    /** Re-read capabilities and push every view's state (e.g. after an editor changed config). */
    refresh() {
      refreshCapabilities();
      syncViews(true);
    },
  };
  mountedByKey.set(group.key, introspection);

  mountedGroups.add({
    roots: group.roots,
    destroy() {
      mountedByKey.delete(group.key);
      patchListeners.clear();
      paused = true;
      if (rafId) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
      intersectionObserver.disconnect();
      for (const mv of mountedViews) {
        try {
          mv.instance.destroy?.();
        } catch {}
      }
      for (const r of group.roots) {
        delete r.dataset.gizmoMounted;
      }
    },
  });
}

const mountedByKey = new Map();

/**
 * Live view of a mounted gizmo for tools such as Gizmo Studio: its WASM `handle`, current
 * `capabilities`, resolved `manifest`, mounted `views`, and `onPatch(fn)` to follow its state.
 * `key` is the `data-gizmo` value (`"fsm#proto"`); `null` when nothing with that key is mounted.
 */
export function getMountedGizmo(key) {
  return mountedByKey.get(key) || null;
}

export function unmountGizmos(root = document) {
  for (const entry of Array.from(mountedGroups)) {
    if (entry.roots.some((r) => root === document || root.contains(r))) {
      entry.destroy();
      mountedGroups.delete(entry);
    }
  }
}

// While a drag is under way (pointer pressed on a view, slider or drag handle), the page
// selects no text: <body> carries `gizmo-dragging` until the pointer is released.
const DRAG_SOURCES = '.gizmo-panel, .gizmo-stage, input[type="range"], [draggable="true"], .ps-tabs, .ps-instances';
let dragGuard = false;
function installDragGuard() {
  if (dragGuard || typeof document === 'undefined') return;
  dragGuard = true;
  const end = () => document.body?.classList.remove('gizmo-dragging');
  document.addEventListener('pointerdown', (ev) => {
    if (ev.button === 0 && ev.target instanceof Element && ev.target.closest(DRAG_SOURCES)) {
      document.body?.classList.add('gizmo-dragging');
    }
  }, true);
  document.addEventListener('pointerup', end, true);
  document.addEventListener('pointercancel', end, true);
  document.addEventListener('dragend', end, true);
}

export async function initGizmos(root = document) {
  installDragGuard();
  await expandInstanceFigures(root);
  for (const group of collectGizmoGroups(root)) {
    await mountGizmoGroup(group);
  }
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', () => initGizmos());
} else {
  initGizmos();
}

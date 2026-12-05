import initWasm, { create_gizmo } from './pkg/site_wasm.js';

const SVG_NS = 'http://www.w3.org/2000/svg';

let wasmInitPromise = null;
let gpuSupportPromise = null;
const activeInstances = new Set();
let printHooksInstalled = false;

/** Format numbers cleanly with SI prefixes (adapted from learning_analog_design/src/plot.js). */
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

function ensureWasmInit() {
  if (!wasmInitPromise) {
    wasmInitPromise = initWasm();
  }
  return wasmInitPromise;
}

function renderFallback(figure, stage, reason) {
  const poster = figure.dataset.poster;
  const box = document.createElement('div');
  box.className = 'gizmo-fallback';
  if (poster) {
    const img = document.createElement('img');
    img.src = poster;
    img.alt = figure.querySelector('figcaption')?.textContent?.trim() || 'Interactive figure fallback';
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

async function mountGizmo(figure) {
  if (figure.dataset.gizmoMounted === 'true') return;
  figure.dataset.gizmoMounted = 'true';

  const name = figure.dataset.gizmo;
  const stage = figure.querySelector('.gizmo-stage');
  const canvas = figure.querySelector('.gizmo-canvas');
  const overlay = figure.querySelector('.gizmo-overlay');
  const metricsEl = figure.querySelector('.gizmo-metrics');
  if (!name || !stage || !canvas) return;

  const support = await checkWebGpuSupport();
  if (!support.ok) {
    renderFallback(figure, stage, support.reason);
    return;
  }

  let handle;
  try {
    await ensureWasmInit();
    const rect = stage.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.round(rect.width * dpr));
    canvas.height = Math.max(1, Math.round(rect.height * dpr));
    handle = await create_gizmo(name, canvas);
  } catch (err) {
    renderFallback(figure, stage, err?.message || String(err));
    return;
  }

  const axisOpts = {
    xLabel: figure.dataset.xLabel || '',
    yLabel: figure.dataset.yLabel || '',
    xUnit: figure.dataset.xUnit || '',
    yUnit: figure.dataset.yUnit || '',
    xLog: figure.dataset.xLog === 'true',
    yLog: figure.dataset.yLog === 'true',
  };

  // Optional per-instance JSON config (data-config URL or inline script.gizmo-config)
  try {
    let configJson = null;
    if (figure.dataset.config) {
      const resp = await fetch(figure.dataset.config);
      if (resp.ok) configJson = await resp.text();
    } else {
      const inline = figure.querySelector('script.gizmo-config[type="application/json"]');
      if (inline) configJson = inline.textContent;
    }
    if (configJson) handle.load_config(configJson);
  } catch (err) {
    console.warn(`[gizmo:${name}] Failed to load config:`, err);
  }

  // Hover coordinate readout pill
  const readoutEl = document.createElement('div');
  readoutEl.className = 'gizmo-readout';
  stage.appendChild(readoutEl);

  // Print snapshot image
  const printImg = document.createElement('img');
  printImg.className = 'gizmo-print-snapshot';
  printImg.alt = '';
  stage.appendChild(printImg);

  let paused = false;
  let visible = true;
  let rafId = 0;
  let lastTime = performance.now();
  let lastMetricsTime = 0;
  let lastBoundsKey = '';
  let lastCustomSvg = '';
  let crosshair = null;
  let stageW = Math.max(1, stage.clientWidth);
  let stageH = Math.max(1, stage.clientHeight);
  let recordingFixedDt = 0;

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

  function syncOverlay(force = false) {
    if (!overlay || !axesLayer || !customLayer || !crosshairLayer) return;
    overlay.setAttribute('viewBox', `0 0 ${stageW} ${stageH}`);

    const b = handle.bounds();
    if (!b) {
      if (lastBoundsKey !== '') {
        axesLayer.replaceChildren();
        crosshairLayer.replaceChildren();
        lastBoundsKey = '';
        crosshair = null;
      }
    } else {
      const key = `${stageW}x${stageH}|${b.x_min.toFixed(4)},${b.x_max.toFixed(4)},${b.y_min.toFixed(4)},${b.y_max.toFixed(4)}`;
      if (force || key !== lastBoundsKey) {
        lastBoundsKey = key;
        crosshair = renderOverlayAxes(axesLayer, crosshairLayer, stageW, stageH, b, axisOpts);
      }
    }

    if (typeof handle.overlay_svg === 'function') {
      const custom = handle.overlay_svg(stageW, stageH) || '';
      if (force || custom !== lastCustomSvg) {
        lastCustomSvg = custom;
        customLayer.innerHTML = custom;
      }
    }
  }

  function syncMetrics(now) {
    if (!metricsEl || now - lastMetricsTime < 180) return;
    lastMetricsTime = now;
    const raw = handle.metrics();
    if (!raw) return;
    try {
      const items = JSON.parse(raw);
      if (!Array.isArray(items)) return;
      metricsEl.innerHTML = items
        .map(
          (m) =>
            `<div class="gizmo-metric"><div class="gizmo-metric-label">${m.label}</div><div class="gizmo-metric-value">${m.value}</div></div>`
        )
        .join('');
    } catch {
      // Ignore malformed metrics JSON
    }
  }

  function readParamValue(el) {
    if (el.type === 'checkbox') return el.checked ? 1.0 : 0.0;
    return parseFloat(el.value);
  }

  // Bind [data-param] controls & sync initial DOM values into Rust
  for (const el of figure.querySelectorAll('[data-param]')) {
    const paramName = el.dataset.param;
    let valSpan = null;
    if (el.type === 'range' && el.parentElement) {
      valSpan = el.parentElement.querySelector('.gizmo-val');
      if (!valSpan) {
        valSpan = document.createElement('span');
        valSpan.className = 'gizmo-val';
        el.parentElement.appendChild(valSpan);
      }
    }
    const apply = () => {
      const v = readParamValue(el);
      if (Number.isFinite(v)) {
        handle.set_param(paramName, v);
        if (valSpan) valSpan.textContent = el.dataset.unit ? formatSI(v, el.dataset.unit) : el.value;
        if (paused) renderOnce(0);
      }
    };
    el.addEventListener('input', apply);
    el.addEventListener('change', apply);
    apply();
  }

  // Bind [data-action] buttons
  for (const btn of figure.querySelectorAll('[data-action]')) {
    const act = btn.dataset.action;
    btn.addEventListener('click', () => {
      if (act === 'pause') {
        paused = !paused;
        btn.textContent = paused ? 'Play' : 'Pause';
        if (!paused && visible) scheduleLoop();
      } else {
        handle.action(act);
        syncOverlay(true);
        if (paused) renderOnce(0);
      }
    });
  }

  // Optional presentation export controls (data-export="true")
  if (figure.dataset.export === 'true') {
    let controls = figure.querySelector('.gizmo-controls');
    if (!controls) {
      controls = document.createElement('div');
      controls.className = 'gizmo-controls';
      stage.after(controls);
    }
    const bar = document.createElement('div');
    bar.className = 'gizmo-export-bar';

    const pngBtn = document.createElement('button');
    pngBtn.type = 'button';
    pngBtn.textContent = 'PNG';
    pngBtn.title = 'Save snapshot as PNG (includes SVG axes)';
    pngBtn.addEventListener('click', () => exportPng());

    const webmBtn = document.createElement('button');
    webmBtn.type = 'button';
    webmBtn.textContent = '5s WebM';
    webmBtn.title = 'Record a 5-second fixed-dt WebM loop for slides';
    webmBtn.addEventListener('click', () => exportWebm(webmBtn));

    bar.append(pngBtn, webmBtn);
    controls.appendChild(bar);
  }

  function renderOnce(dt) {
    try {
      handle.frame(dt);
      syncOverlay(false);
      syncMetrics(performance.now());
    } catch (err) {
      console.error(`[gizmo:${name}] Frame error:`, err);
      paused = true;
    }
  }

  function compositePngDataUrl() {
    renderOnce(0);
    const out = document.createElement('canvas');
    out.width = canvas.width;
    out.height = canvas.height;
    const ctx = out.getContext('2d');
    ctx.drawImage(canvas, 0, 0);
    return out.toDataURL('image/png');
  }

  async function exportPng() {
    renderOnce(0);
    const out = document.createElement('canvas');
    out.width = canvas.width;
    out.height = canvas.height;
    const ctx = out.getContext('2d');
    ctx.drawImage(canvas, 0, 0);

    if (overlay && overlay.childNodes.length > 0) {
      const clone = overlay.cloneNode(true);
      clone.setAttribute('xmlns', SVG_NS);
      // Inline computed styles so serialized SVG matches page theme
      const style = document.createElementNS(SVG_NS, 'style');
      const cs = getComputedStyle(figure);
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

  function exportWebm(btn) {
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

  // Pointer & hover crosshair forwarding (norm_y = 0 bottom, 1 top)
  let pointerDown = false;
  function normCoords(ev) {
    const rect = stage.getBoundingClientRect();
    const nx = Math.min(1, Math.max(0, (ev.clientX - rect.left) / Math.max(1, rect.width)));
    const ny = Math.min(1, Math.max(0, 1 - (ev.clientY - rect.top) / Math.max(1, rect.height)));
    return { nx, ny, px: ev.clientX - rect.left, py: ev.clientY - rect.top };
  }

  function updateCrosshair(ev) {
    const b = handle.bounds();
    if (!b) {
      readoutEl.classList.remove('visible');
      return;
    }
    const { nx, ny, px, py } = normCoords(ev);
    const wx = b.x_min + nx * (b.x_max - b.x_min);
    const wy = b.y_min + ny * (b.y_max - b.y_min);
    readoutEl.textContent = `${axisOpts.xLabel || 'x'}=${formatSI(wx, axisOpts.xUnit)}  ${axisOpts.yLabel || 'y'}=${formatSI(wy, axisOpts.yUnit)}`;
    readoutEl.classList.add('visible');
    if (crosshair) {
      crosshair.crossV.setAttribute('x1', px.toFixed(1));
      crosshair.crossV.setAttribute('x2', px.toFixed(1));
      crosshair.crossV.setAttribute('visibility', 'visible');
      crosshair.crossH.setAttribute('y1', py.toFixed(1));
      crosshair.crossH.setAttribute('y2', py.toFixed(1));
      crosshair.crossH.setAttribute('visibility', 'visible');
    }
  }

  stage.addEventListener('pointerdown', (ev) => {
    if (ev.button !== 0) return;
    pointerDown = true;
    stage.setPointerCapture(ev.pointerId);
    const { nx, ny } = normCoords(ev);
    handle.pointer(nx, ny, true);
    updateCrosshair(ev);
    if (paused) renderOnce(0);
  });

  stage.addEventListener('pointermove', (ev) => {
    const { nx, ny } = normCoords(ev);
    handle.pointer(nx, ny, pointerDown);
    if (pointerDown) {
      syncOverlay(false);
    }
    if (paused) renderOnce(0);
    updateCrosshair(ev);
  });

  function endPointer(ev) {
    if (!pointerDown) return;
    pointerDown = false;
    const { nx, ny } = normCoords(ev);
    handle.pointer(nx, ny, false);
  }
  stage.addEventListener('pointerup', endPointer);
  stage.addEventListener('pointercancel', endPointer);
  stage.addEventListener('pointerleave', () => {
    readoutEl.classList.remove('visible');
    if (crosshair) {
      crosshair.crossV.setAttribute('visibility', 'hidden');
      crosshair.crossH.setAttribute('visibility', 'hidden');
    }
  });

  stage.addEventListener(
    'wheel',
    (ev) => {
      if (figure.dataset.zoom !== 'true') return;
      ev.preventDefault();
      const { nx, ny } = normCoords(ev);
      handle.wheel(nx, ny, ev.deltaY);
      syncOverlay(false);
      if (paused) renderOnce(0);
    },
    { passive: false }
  );

  // DPR-aware ResizeObserver
  const maxTex = handle.max_texture_dimension();
  const resizeObserver = new ResizeObserver((entries) => {
    for (const entry of entries) {
      const { width, height } = entry.contentRect;
      if (width <= 0 || height <= 0) continue;
      stageW = width;
      stageH = height;
      const dpr = window.devicePixelRatio || 1;
      const pw = Math.min(maxTex, Math.max(1, Math.round(width * dpr)));
      const ph = Math.min(maxTex, Math.max(1, Math.round(height * dpr)));
      if (canvas.width !== pw || canvas.height !== ph) {
        canvas.width = pw;
        canvas.height = ph;
      }
      handle.resize(pw, ph);
      syncOverlay(true);
      if (paused) renderOnce(0);
    }
  });
  resizeObserver.observe(stage);

  // Power-saving IntersectionObserver
  const intersectionObserver = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        visible = entry.isIntersecting;
        if (visible && !paused) {
          lastTime = performance.now();
          scheduleLoop();
        } else if (!visible && rafId) {
          cancelAnimationFrame(rafId);
          rafId = 0;
        }
      }
    },
    { threshold: 0.02 }
  );
  intersectionObserver.observe(figure);

  function tick(now) {
    rafId = 0;
    if (!visible || paused) return;
    const rawDt = Math.min(0.05, Math.max(0, (now - lastTime) / 1000));
    lastTime = now;
    const dt = recordingFixedDt > 0 ? recordingFixedDt : rawDt;
    renderOnce(dt);
    scheduleLoop();
  }

  function scheduleLoop() {
    if (!rafId && visible && !paused) {
      rafId = requestAnimationFrame(tick);
    }
  }

  installPrintHooks();
  activeInstances.add({
    capturePrintSnapshot() {
      try {
        printImg.src = compositePngDataUrl();
        printImg.classList.add('ready');
        canvas.classList.add('has-print-snapshot');
      } catch {
        // Ignore if canvas cannot be read
      }
    },
    clearPrintSnapshot() {
      printImg.classList.remove('ready');
      canvas.classList.remove('has-print-snapshot');
    },
  });

  // Initial synchronous frame + loop start
  renderOnce(0);
  scheduleLoop();
}

export async function initGizmos(root = document) {
  const figures = Array.from(root.querySelectorAll('[data-gizmo]'));
  for (const fig of figures) {
    await mountGizmo(fig);
  }
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', () => initGizmos());
} else {
  initGizmos();
}

import {
  defineGizmo,
  initGizmos,
  unmountGizmos,
  loadWasmFromBlobs,
} from '../gizmo-host.js';

const BUILTIN_ENGINES = [
  { id: 'keyframe-inspector', label: 'keyframe-inspector (Sliders)', wasm: 'engines/player/pkg/site_wasm.js', views: ['schema', 'nav'] },
  { id: 'fsm', label: 'fsm (Protocol / States)', wasm: 'engines/player/pkg/site_wasm.js', views: ['schema', 'nav'] },
  { id: 'stepper', label: 'stepper (Linear Steps)', wasm: 'engines/player/pkg/site_wasm.js', views: ['schema', 'nav'] },
  { id: 'trace-player', label: 'trace-player (SPICE / Trace)', wasm: 'engines/player/pkg/site_wasm.js', views: ['schema', 'activity', 'nav'] },
  { id: 'dpc-svg', label: 'dpc-svg (DPC Neuron Sim)', wasm: 'engines/dpc-svg/pkg/site_wasm.js', views: ['schema', 'activity', 'nav'] },
  { id: 'dpc', label: 'dpc (WebGPU Explorer)', wasm: 'engines/dpc/pkg/site_wasm.js', views: ['main'] },
  { id: 'arm2d', label: 'arm2d (SVG + WebGPU Plot)', wasm: 'engines/arm2d/pkg/site_wasm.js', views: ['arm', 'plot'] },
  { id: 'domain-color', label: 'domain-color (WebGPU)', wasm: 'engines/domain-color/pkg/site_wasm.js', views: ['main'] },
  { id: 'wave2d', label: 'wave2d (WebGPU)', wasm: 'engines/wave2d/pkg/site_wasm.js', views: ['main'] },
  { id: 'scatter', label: 'scatter (WebGPU)', wasm: 'engines/scatter/pkg/site_wasm.js', views: ['main'] },
];

const $ = (id) => document.getElementById(id);

const studioState = {
  engines: [...BUILTIN_ENGINES],
  instances: [],
  activeIdx: 0,
  studioWasm: null,
  blobUrls: [],
  mountSeq: 0,
};

function setStatus(msg, isErr = false) {
  const el = $('studioStatus');
  el.textContent = msg;
  el.classList.toggle('err', isErr);
}

async function getStudioWasm() {
  if (!studioState.studioWasm) {
    const mod = await import('../engines/studio/pkg/gizmo_studio_wasm.js');
    await mod.default();
    studioState.studioWasm = mod;
  }
  return studioState.studioWasm;
}

// ---------------------------------------------------------------------------
// Minimal POSIX TAR Reader & Writer (for gizmo bundle .tar & studio export)
// ---------------------------------------------------------------------------

function parseTar(buf) {
  const bytes = new Uint8Array(buf);
  const files = new Map();
  let off = 0;
  const dec = new TextDecoder();
  while (off + 512 <= bytes.length) {
    const hdr = bytes.subarray(off, off + 512);
    if (hdr.every((b) => b === 0)) break;
    const rawName = dec.decode(hdr.subarray(0, 100)).replace(/\0.*$/, '');
    const prefix = dec.decode(hdr.subarray(345, 500)).replace(/\0.*$/, '');
    const name = (prefix ? `${prefix}/${rawName}` : rawName).replace(/^\.\//, '');
    const sizeOct = dec.decode(hdr.subarray(124, 136)).replace(/\0.*$/, '').trim();
    const size = parseInt(sizeOct, 8) || 0;
    const typeFlag = hdr[156];
    off += 512;
    if ((typeFlag === 0 || typeFlag === 48) && name && size >= 0) {
      files.set(name, bytes.slice(off, off + size));
    }
    off += Math.ceil(size / 512) * 512;
  }
  return files;
}

function buildTar(entries) {
  const enc = new TextEncoder();
  const blocks = [];
  for (const { name, data } of entries) {
    const bytes = typeof data === 'string' ? enc.encode(data) : new Uint8Array(data);
    const hdr = new Uint8Array(512);
    const writeStr = (off, len, s) => {
      const b = enc.encode(s);
      hdr.set(b.subarray(0, len), off);
    };
    const writeOct = (off, len, val) => {
      const s = val.toString(8).padStart(len - 1, '0') + '\0';
      writeStr(off, len, s);
    };
    writeStr(0, 100, name);
    writeOct(100, 8, 0o644);
    writeOct(108, 8, 0);
    writeOct(116, 8, 0);
    writeOct(124, 12, bytes.length);
    writeOct(136, 12, Math.floor(Date.now() / 1000));
    hdr.fill(32, 148, 156);
    hdr[156] = 48; // '0'
    writeStr(257, 6, 'ustar\0');
    writeStr(263, 2, '00');
    let sum = 0;
    for (let i = 0; i < 512; i++) sum += hdr[i];
    writeStr(148, 8, sum.toString(8).padStart(6, '0') + '\0 ');
    blocks.push(hdr);
    blocks.push(bytes);
    const rem = bytes.length % 512;
    if (rem !== 0) blocks.push(new Uint8Array(512 - rem));
  }
  blocks.push(new Uint8Array(1024));
  const total = blocks.reduce((a, b) => a + b.length, 0);
  const out = new Uint8Array(total);
  let pos = 0;
  for (const b of blocks) {
    out.set(b, pos);
    pos += b.length;
  }
  return out;
}

// ---------------------------------------------------------------------------
// Instance & Engine State Helpers
// ---------------------------------------------------------------------------

function curInst() {
  return studioState.instances[studioState.activeIdx] || null;
}

function engineById(id) {
  return studioState.engines.find((e) => e.id === id) || studioState.engines[0];
}

function makeBlobUrl(text, mime) {
  const url = URL.createObjectURL(new Blob([text], { type: mime }));
  studioState.blobUrls.push(url);
  return url;
}

function revokeBlobUrls() {
  for (const u of studioState.blobUrls) URL.revokeObjectURL(u);
  studioState.blobUrls = [];
}

function renderEngineSelect() {
  const sel = $('engineSelect');
  const inst = curInst();
  sel.innerHTML = '';
  for (const eng of studioState.engines) {
    const opt = document.createElement('option');
    opt.value = eng.id;
    opt.textContent = eng.label;
    sel.appendChild(opt);
  }
  if (inst) sel.value = inst.engineId;
}

function renderInstanceList() {
  const list = $('instanceList');
  list.innerHTML = '';
  studioState.instances.forEach((inst, idx) => {
    const row = document.createElement('div');
    row.className = 'studio-inst-item' + (idx === studioState.activeIdx ? ' active' : '');
    const left = document.createElement('span');
    left.textContent = inst.slug;
    const right = document.createElement('span');
    right.className = 'studio-badge';
    right.textContent = inst.engineId;
    row.append(left, right);
    row.addEventListener('click', () => {
      studioState.activeIdx = idx;
      syncSidebarFromInstance();
      mountActiveInstance();
    });
    list.appendChild(row);
  });
}

function renderMarkerEditor(inst) {
  const sec = $('markerSection');
  const list = $('markerList');
  if (inst.engineId !== 'trace-player') {
    sec.classList.add('hidden');
    return;
  }
  let cfg;
  try {
    cfg = JSON.parse(inst.configText || '{}');
  } catch {
    sec.classList.add('hidden');
    return;
  }
  if (!cfg.trace || !Array.isArray(cfg.trace.markers)) {
    sec.classList.add('hidden');
    return;
  }
  sec.classList.remove('hidden');
  list.innerHTML = '';
  cfg.trace.markers.forEach((m, idx) => {
    const row = document.createElement('div');
    row.className = 'studio-marker-row';
    const lbl = document.createElement('input');
    lbl.type = 'text';
    lbl.value = m.label || m.id || `M${idx + 1}`;
    lbl.placeholder = 'Label';
    const tInp = document.createElement('input');
    tInp.type = 'number';
    tInp.step = '0.1';
    tInp.value = String(m.t ?? 0);
    const del = document.createElement('button');
    del.type = 'button';
    del.textContent = '×';
    const cap = document.createElement('input');
    cap.type = 'text';
    cap.className = 'caption';
    cap.value = m.caption || '';
    cap.placeholder = 'Pause-frame caption…';

    const commit = () => {
      m.label = lbl.value;
      m.t = parseFloat(tInp.value) || 0;
      m.caption = cap.value;
      inst.configText = JSON.stringify(cfg, null, 2);
      $('configEditor').value = inst.configText;
      mountActiveInstance();
    };
    lbl.addEventListener('change', commit);
    tInp.addEventListener('change', commit);
    cap.addEventListener('change', commit);
    del.addEventListener('click', () => {
      cfg.trace.markers.splice(idx, 1);
      inst.configText = JSON.stringify(cfg, null, 2);
      $('configEditor').value = inst.configText;
      renderMarkerEditor(inst);
      mountActiveInstance();
    });
    row.append(lbl, tInp, del, cap);
    list.appendChild(row);
  });
}

function syncSidebarFromInstance() {
  const inst = curInst();
  if (!inst) return;
  renderEngineSelect();
  renderInstanceList();
  $('instSlug').value = inst.slug;
  $('navItemsInput').value = (inst.navItems || []).join(', ');
  $('configEditor').value = inst.configText || '{}';

  const badges = $('assetBadges');
  badges.innerHTML = '';
  for (const [label, present] of [
    ['svg', Boolean(inst.svgText)],
    ['keyframes', Boolean(inst.keyframesText)],
    ['config', Boolean(inst.configText && inst.configText.trim() !== '{}')],
  ]) {
    if (!present) continue;
    const b = document.createElement('span');
    b.className = 'studio-badge';
    b.textContent = label;
    badges.appendChild(b);
  }
  renderMarkerEditor(inst);
}

async function mountActiveInstance() {
  const inst = curInst();
  const stage = $('previewStage');
  unmountGizmos(stage);
  revokeBlobUrls();
  stage.innerHTML = '';
  if (!inst) return;

  const eng = engineById(inst.engineId);
  const gid = `${eng.id}#studio_${++studioState.mountSeq}`;
  const views = {};
  const fig = document.createElement('figure');
  fig.className = 'gizmo';

  const hasSvg = eng.views.includes('schema') || eng.views.includes('arm');
  const hasTimeline = eng.views.includes('activity');
  const hasGpu = eng.views.includes('main') || eng.views.includes('plot');

  if (eng.id === 'arm2d') {
    views.arm = {
      kind: 'svg',
      svg: inst.svgText ? makeBlobUrl(inst.svgText, 'image/svg+xml') : 'assets/arm.svg',
      keyframes: inst.keyframesText
        ? makeBlobUrl(inst.keyframesText, 'application/json')
        : 'assets/arm.keyframes.json',
    };
    views.plot = { kind: 'gpu', xLabel: 't', xUnit: 's', yLabel: 'θ (deg)' };
  } else if (hasGpu) {
    views.main = { kind: 'gpu' };
  } else {
    if (hasSvg && inst.svgText) {
      views.schema = {
        kind: 'svg',
        svg: makeBlobUrl(inst.svgText, 'image/svg+xml'),
        keyframes: inst.keyframesText ? makeBlobUrl(inst.keyframesText, 'application/json') : null,
      };
    }
    if (hasTimeline) {
      views.activity = { kind: 'timeline' };
    }
    if (eng.views.includes('nav')) {
      views.nav = { kind: 'nav' };
      if (inst.navItems && inst.navItems.length > 0) views.nav.items = inst.navItems;
    }
  }

  let parsedCfg = undefined;
  if (inst.configText && inst.configText.trim()) {
    try {
      parsedCfg = JSON.parse(inst.configText);
      setStatus(`Mounted ${inst.slug} (${eng.id})`);
    } catch (err) {
      setStatus(`Config JSON error: ${err.message}`, true);
      return;
    }
  }

  defineGizmo(gid, {
    wasm: eng.wasm,
    config: parsedCfg,
    export: true,
    views,
  });

  if (hasGpu && eng.id !== 'arm2d') {
    const st = document.createElement('div');
    st.className = 'gizmo-stage';
    st.dataset.gizmo = gid;
    st.dataset.view = 'main';
    st.innerHTML = '<canvas class="gizmo-canvas"></canvas><svg class="gizmo-overlay" aria-hidden="true"></svg>';
    fig.appendChild(st);
  } else if (eng.id === 'arm2d') {
    const panels = document.createElement('div');
    panels.className = 'gizmo-panels';
    panels.innerHTML = `
      <div class="gizmo-panel" data-gizmo="${gid}" data-view="arm"></div>
      <div class="gizmo-stage" data-gizmo="${gid}" data-view="plot"><canvas class="gizmo-canvas"></canvas><svg class="gizmo-overlay" aria-hidden="true"></svg></div>`;
    fig.appendChild(panels);
  } else {
    const panels = document.createElement('div');
    panels.className = 'gizmo-panels';
    if (views.schema && views.activity) {
      panels.style.gridTemplateColumns = 'minmax(200px, 280fr) minmax(280px, 500fr)';
    }
    if (views.schema) {
      const p = document.createElement('div');
      p.className = 'gizmo-panel';
      p.style.cssText = 'background:#ffffff;border:1px solid var(--gizmo-border);min-height:260px;';
      p.dataset.gizmo = gid;
      p.dataset.view = 'schema';
      panels.appendChild(p);
    }
    if (views.activity) {
      const p = document.createElement('div');
      p.className = 'gizmo-panel';
      p.style.cssText = 'background:#ffffff;border:1px solid var(--gizmo-border);min-height:260px;';
      p.dataset.gizmo = gid;
      p.dataset.view = 'activity';
      panels.appendChild(p);
    }
    fig.appendChild(panels);
    if (views.nav) {
      const nav = document.createElement('div');
      nav.dataset.gizmo = gid;
      nav.dataset.view = 'nav';
      fig.appendChild(nav);
    }
  }

  stage.appendChild(fig);
  await initGizmos(stage);
}

// ---------------------------------------------------------------------------
// File Uploads: Custom Engines (.js+.wasm / .tar) & Assets (.src.svg, .raw, etc.)
// ---------------------------------------------------------------------------

async function handleEngineFiles(fileList) {
  const files = Array.from(fileList);
  let jsFile = files.find((f) => f.name.endsWith('.js'));
  let wasmFile = files.find((f) => f.name.endsWith('.wasm'));
  const tarFile = files.find((f) => f.name.endsWith('.tar'));

  let engineName = null;
  let jsText = null;
  let wasmBytes = null;

  if (tarFile) {
    const entries = parseTar(await tarFile.arrayBuffer());
    for (const [path, data] of entries.entries()) {
      if (path.endsWith('.js') && path.includes('/pkg/')) {
        jsText = new TextDecoder().decode(data);
        const m = path.match(/engines\/([^/]+)\/pkg\//);
        if (m) engineName = m[1];
      } else if (path.endsWith('.wasm') && path.includes('/pkg/')) {
        wasmBytes = data.buffer;
      }
    }
  } else if (jsFile && wasmFile) {
    jsText = await jsFile.text();
    wasmBytes = await wasmFile.arrayBuffer();
    engineName = wasmFile.name.replace(/_bg\.wasm$|\.wasm$/, '').replace(/_/g, '-');
  } else {
    setStatus('Select both .js + .wasm, or a .tar bundle', true);
    return;
  }

  if (!jsText || !wasmBytes) {
    setStatus('No .js + .wasm engine found in upload', true);
    return;
  }

  const entered = window.prompt(
    'Gizmo type name exported by this engine (as matched in create_gizmo):',
    engineName || 'custom-gizmo'
  );
  if (!entered || !entered.trim()) return;
  const id = entered.trim();
  const urlKey = `uploaded://${id}`;

  try {
    await loadWasmFromBlobs(urlKey, jsText, wasmBytes);
    const existing = studioState.engines.find((e) => e.id === id);
    if (existing) {
      existing.wasm = urlKey;
      existing.label = `${id} (uploaded)`;
    } else {
      studioState.engines.unshift({
        id,
        label: `${id} (uploaded)`,
        wasm: urlKey,
        views: ['schema', 'activity', 'nav'],
      });
    }
    const inst = curInst();
    if (inst) inst.engineId = id;
    syncSidebarFromInstance();
    await mountActiveInstance();
    setStatus(`Loaded uploaded engine '${id}'`);
  } catch (err) {
    setStatus(`Failed to load WASM: ${err?.message || err}`, true);
  }
}

async function handleAssetFiles(fileList) {
  const inst = curInst();
  if (!inst) return;
  for (const f of Array.from(fileList)) {
    const name = f.name.toLowerCase();
    if (name.endsWith('.src.svg')) {
      const studio = await getStudioWasm();
      const res = JSON.parse(studio.compile_multilayer_svg_wasm(await f.text()));
      inst.svgText = res.svg;
      inst.keyframesText = JSON.stringify(res.keyframes, null, 2);
      inst.slug = f.name.replace(/\.src\.svg$/i, '');
    } else if (name.endsWith('.svg')) {
      inst.svgText = await f.text();
      if (!inst.slug || inst.slug === 'default') inst.slug = f.name.replace(/\.svg$/i, '');
    } else if (name.endsWith('.keyframes.json')) {
      inst.keyframesText = await f.text();
    } else if (name.endsWith('.raw') || name.endsWith('.csv') || name.endsWith('.psf')) {
      const studio = await getStudioWasm();
      const bytes = new Uint8Array(await f.arrayBuffer());
      const traceJson = studio.convert_trace_wasm(f.name, bytes, JSON.stringify({ time_unit: 'ns' }));
      const trace = JSON.parse(traceJson);
      inst.engineId = 'trace-player';
      inst.configText = JSON.stringify({ speed: 1.0, mode: 'stop_at_markers', trace }, null, 2);
    } else if (name.endsWith('.fsm.json')) {
      inst.engineId = 'fsm';
      inst.configText = await f.text();
    } else if (name.endsWith('.json')) {
      inst.configText = await f.text();
    }
  }
  syncSidebarFromInstance();
  await mountActiveInstance();
}

// ---------------------------------------------------------------------------
// Export (.tar & Embed HTML)
// ---------------------------------------------------------------------------

function exportInstanceTar() {
  const inst = curInst();
  if (!inst) return;
  const eng = engineById(inst.engineId);
  const slug = (inst.slug || 'gizmo').replace(/[^a-zA-Z0-9_-]/g, '-');
  const views = {};
  if (inst.svgText) {
    views.schema = {
      kind: 'svg',
      svg: `assets/${slug}.svg`,
      ...(inst.keyframesText ? { keyframes: `assets/${slug}.keyframes.json` } : {}),
    };
  }
  if (eng.views.includes('activity')) views.activity = { kind: 'timeline' };
  if (eng.views.includes('nav')) {
    views.nav = { kind: 'nav', ...(inst.navItems?.length ? { items: inst.navItems } : {}) };
  }
  const manifest = {
    engine: eng.id,
    config: inst.configText && inst.configText.trim() !== '{}' ? 'config.json' : undefined,
    views,
  };
  const entries = [
    { name: `instances/${slug}/gizmo.json`, data: JSON.stringify(manifest, null, 2) + '\n' },
  ];
  if (inst.svgText) entries.push({ name: `instances/${slug}/assets/${slug}.svg`, data: inst.svgText });
  if (inst.keyframesText) {
    entries.push({ name: `instances/${slug}/assets/${slug}.keyframes.json`, data: inst.keyframesText });
  }
  if (manifest.config) entries.push({ name: `instances/${slug}/config.json`, data: inst.configText });

  const tarBytes = buildTar(entries);
  const url = URL.createObjectURL(new Blob([tarBytes], { type: 'application/x-tar' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = `${slug}.tar`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 4000);
}

function showEmbedModal() {
  const inst = curInst();
  if (!inst) return;
  const eng = engineById(inst.engineId);
  const slug = inst.slug || 'my-gizmo';
  const gid = `${eng.id}#${slug}`;
  const snippet = `<script type="application/json" data-gizmo="${gid}">
{
  "wasm": "${eng.wasm}",
  "config": "instances/${slug}/config.json",
  "views": {
    "schema": { "kind": "svg", "svg": "assets/${slug}.svg", "keyframes": "assets/${slug}.keyframes.json" },
    ${eng.views.includes('activity') ? '"activity": { "kind": "timeline" },\n    ' : ''}"nav": { "kind": "nav" }
  }
}
</script>
<figure class="gizmo">
  <div class="gizmo-panels">
    <div class="gizmo-panel" data-gizmo="${gid}" data-view="schema"></div>
    ${eng.views.includes('activity') ? `<div class="gizmo-panel" data-gizmo="${gid}" data-view="activity"></div>\n  ` : ''}</div>
  <div data-gizmo="${gid}" data-view="nav"></div>
</figure>`;
  $('embedPre').textContent = snippet;
  $('embedModal').classList.remove('hidden');
}

// ---------------------------------------------------------------------------
// Boot & postMessage Handoff
// ---------------------------------------------------------------------------

async function loadInitialDemoInstance() {
  const [svg, kf, cfg] = await Promise.all([
    fetch('assets/cmos-inverter.svg').then((r) => r.text()),
    fetch('assets/cmos-inverter.keyframes.json').then((r) => r.text()),
    fetch('assets/cmos-inverter.trace.json').then((r) => r.text()),
  ]);
  studioState.instances.push({
    slug: 'cmos-inverter',
    engineId: 'keyframe-inspector',
    svgText: svg,
    keyframesText: kf,
    configText: JSON.stringify({ units: { 'v(x)': 'V', 'i(Mp:d)': 'mA' } }, null, 2),
    navItems: [],
  });
  studioState.instances.push({
    slug: 'cmos-trace',
    engineId: 'trace-player',
    svgText: svg,
    keyframesText: kf,
    configText: cfg,
    navItems: ['pause', 'reset', 'prev_marker', 'next_marker', 'stop_at_markers', 'play_speed', 'time_readout', 'caption'],
  });
  syncSidebarFromInstance();
  await mountActiveInstance();
}

window.addEventListener('message', async (ev) => {
  const msg = ev.data;
  if (!msg || msg.type !== 'gizmo-handoff') return;
  const slug = msg.slug || 'schematic';
  const keyframesText =
    typeof msg.keyframes === 'string' ? msg.keyframes : JSON.stringify(msg.keyframes || {}, null, 2);
  studioState.instances.push({
    slug,
    engineId: 'keyframe-inspector',
    svgText: msg.svg || '',
    keyframesText,
    configText: '{}',
    navItems: [],
  });
  studioState.activeIdx = studioState.instances.length - 1;
  syncSidebarFromInstance();
  await mountActiveInstance();
  setStatus(`Imported '${slug}' from schematic editor`);
});

window.addEventListener('DOMContentLoaded', async () => {
  $('engineSelect').addEventListener('change', (ev) => {
    const inst = curInst();
    if (!inst) return;
    inst.engineId = ev.target.value;
    syncSidebarFromInstance();
    mountActiveInstance();
  });
  $('btnUploadEngine').addEventListener('click', () => $('engineFileInput').click());
  $('engineFileInput').addEventListener('change', (ev) => handleEngineFiles(ev.target.files));
  $('btnImportAssets').addEventListener('click', () => $('assetFileInput').click());
  $('assetFileInput').addEventListener('change', (ev) => handleAssetFiles(ev.target.files));

  $('btnAddInst').addEventListener('click', () => {
    const base = curInst();
    studioState.instances.push({
      slug: `instance-${studioState.instances.length + 1}`,
      engineId: base ? base.engineId : 'keyframe-inspector',
      svgText: base ? base.svgText : '',
      keyframesText: base ? base.keyframesText : '',
      configText: '{}',
      navItems: [],
    });
    studioState.activeIdx = studioState.instances.length - 1;
    syncSidebarFromInstance();
    mountActiveInstance();
  });
  $('btnDupInst').addEventListener('click', () => {
    const base = curInst();
    if (!base) return;
    studioState.instances.push({ ...base, slug: `${base.slug}-copy`, navItems: [...(base.navItems || [])] });
    studioState.activeIdx = studioState.instances.length - 1;
    syncSidebarFromInstance();
    mountActiveInstance();
  });
  $('btnDelInst').addEventListener('click', () => {
    if (studioState.instances.length <= 1) return;
    studioState.instances.splice(studioState.activeIdx, 1);
    studioState.activeIdx = Math.max(0, studioState.activeIdx - 1);
    syncSidebarFromInstance();
    mountActiveInstance();
  });

  $('instSlug').addEventListener('change', (ev) => {
    const inst = curInst();
    if (inst) {
      inst.slug = ev.target.value.trim() || 'default';
      renderInstanceList();
    }
  });
  $('navItemsInput').addEventListener('change', (ev) => {
    const inst = curInst();
    if (inst) {
      inst.navItems = ev.target.value
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
      mountActiveInstance();
    }
  });
  $('btnApplyConfig').addEventListener('click', () => {
    const inst = curInst();
    if (!inst) return;
    inst.configText = $('configEditor').value;
    renderMarkerEditor(inst);
    mountActiveInstance();
  });
  $('btnAddMarker').addEventListener('click', () => {
    const inst = curInst();
    if (!inst) return;
    try {
      const cfg = JSON.parse(inst.configText || '{}');
      if (!cfg.trace) return;
      cfg.trace.markers = cfg.trace.markers || [];
      const n = cfg.trace.markers.length + 1;
      cfg.trace.markers.push({ id: `m${n}`, label: `Stop ${n}`, t: (cfg.trace.t_min + cfg.trace.t_max) * 0.5, stop: true, caption: '' });
      inst.configText = JSON.stringify(cfg, null, 2);
      $('configEditor').value = inst.configText;
      renderMarkerEditor(inst);
      mountActiveInstance();
    } catch {}
  });

  $('btnExportTar').addEventListener('click', exportInstanceTar);
  $('btnCopyEmbed').addEventListener('click', showEmbedModal);
  $('btnCloseEmbed').addEventListener('click', () => $('embedModal').classList.add('hidden'));
  $('btnCopyEmbedConfirm').addEventListener('click', async () => {
    await navigator.clipboard?.writeText($('embedPre').textContent);
    $('embedModal').classList.add('hidden');
    setStatus('Copied embed HTML');
  });

  const dz = $('dropZone');
  dz.addEventListener('dragover', (ev) => {
    ev.preventDefault();
    dz.classList.add('drag-over');
  });
  dz.addEventListener('dragleave', () => dz.classList.remove('drag-over'));
  dz.addEventListener('drop', async (ev) => {
    ev.preventDefault();
    dz.classList.remove('drag-over');
    const files = Array.from(ev.dataTransfer?.files || []);
    if (files.some((f) => f.name.endsWith('.js') || f.name.endsWith('.wasm') || f.name.endsWith('.tar'))) {
      await handleEngineFiles(files);
    } else {
      await handleAssetFiles(files);
    }
  });

  await loadInitialDemoInstance();
  if (window.opener) {
    window.opener.postMessage({ type: 'gizmo-studio-ready' }, '*');
  }
});

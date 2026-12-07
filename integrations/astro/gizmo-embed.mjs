import fs from 'node:fs';
import path from 'node:path';

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function findWasmJs(engineDir) {
  const pkgDir = path.join(engineDir, 'pkg');
  if (!fs.existsSync(pkgDir)) return null;
  for (const name of fs.readdirSync(pkgDir).sort()) {
    if (name.endsWith('.js') && !name.endsWith('_bg.js')) {
      return `pkg/${name}`;
    }
  }
  return null;
}

function joinUrl(prefix, rel) {
  if (!rel) return rel;
  if (/^(https?:)?\//.test(rel)) return rel;
  return `${prefix.replace(/\/+$/, '')}/${rel.replace(/^\/+/, '')}`;
}

/**
 * Render a `<figure class="gizmo">` embed block from
 * `public/gizmos/instances/<instance>/gizmo.json`.
 */
export function renderGizmoEmbed({
  instance,
  scenario,
  baseUrl = '/gizmos',
  caption,
} = {}) {
  if (!instance) {
    throw new Error('Gizmo embed requires an `instance` prop/attribute.');
  }

  const base = String(baseUrl).replace(/\/+$/, '');
  const rootDir = path.join(process.cwd(), 'public', 'gizmos');
  const manifestPath = path.join(rootDir, 'instances', instance, 'gizmo.json');
  if (!fs.existsSync(manifestPath)) {
    throw new Error(
      `Missing gizmo instance manifest at ${manifestPath}. Unpack a tar bundle into public/gizmos/ first.`
    );
  }

  const rawManifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  const scenarios = rawManifest.scenarios || {};
  const scenarioKeys = Object.keys(scenarios);
  const chosenId =
    scenario && scenarios[scenario]
      ? scenario
      : scenarioKeys.length > 0
        ? scenarioKeys[0]
        : null;
  const sc = chosenId ? scenarios[chosenId] : null;

  const resolved = sc
    ? {
        name: sc.name || rawManifest.name || instance,
        slug: rawManifest.slug || instance,
        engine: sc.engine || rawManifest.engine || rawManifest.slug || instance,
        wasm: sc.wasm || rawManifest.wasm || null,
        caption: caption ?? sc.caption ?? rawManifest.caption ?? '',
        config: sc.config ?? rawManifest.config ?? null,
        panel_columns: sc.panel_columns || rawManifest.panel_columns || null,
        views: sc.views || {},
        controls: sc.controls || [],
        actions: sc.actions || [],
      }
    : {
        name: rawManifest.name || instance,
        slug: rawManifest.slug || instance,
        engine: rawManifest.engine || rawManifest.slug || instance,
        wasm: rawManifest.wasm || null,
        caption: caption ?? rawManifest.caption ?? '',
        config: rawManifest.config || null,
        panel_columns: rawManifest.panel_columns || null,
        views: rawManifest.views || {},
        controls: rawManifest.controls || [],
        actions: rawManifest.actions || [],
      };

  const instPrefix = `${base}/instances/${instance}`;
  const engineName = resolved.engine;
  let wasmUrl = resolved.wasm ? joinUrl(base, resolved.wasm) : null;
  if (!wasmUrl) {
    const jsRel = findWasmJs(path.join(rootDir, 'engines', engineName));
    if (jsRel) {
      wasmUrl = `${base}/engines/${engineName}/${jsRel}`;
    }
  }

  const gid = `${resolved.slug}#${chosenId || instance}`;

  const viewsJson = {};
  for (const [vname, v] of Object.entries(resolved.views)) {
    const kind = v.kind || 'svg';
    if (kind === 'svg') {
      const obj = { kind: 'svg' };
      if (v.svg) obj.svg = joinUrl(instPrefix, v.svg);
      if (v.keyframes) obj.keyframes = joinUrl(instPrefix, v.keyframes);
      viewsJson[vname] = obj;
    } else if (kind === 'timeline') {
      viewsJson[vname] = { kind: 'timeline' };
    } else if (kind === 'gpu') {
      viewsJson[vname] = { kind: 'gpu' };
    }
  }

  const clientManifest = {};
  if (wasmUrl) clientManifest.wasm = wasmUrl;
  if (resolved.config) clientManifest.config = joinUrl(instPrefix, resolved.config);
  clientManifest.views = viewsJson;

  const panelsHtml = Object.entries(resolved.views)
    .map(([vname, v]) => {
      const kind = v.kind || 'svg';
      const ratio = v.aspect_ratio ? ` style="aspect-ratio: ${escapeHtml(v.aspect_ratio)};"` : '';
      if (kind === 'gpu') {
        return `    <div class="gizmo-stage"${ratio} data-gizmo="${escapeHtml(gid)}" data-view="${escapeHtml(vname)}"><canvas class="gizmo-canvas"></canvas><svg class="gizmo-overlay" aria-hidden="true"></svg></div>`;
      }
      const kindAttr = kind === 'timeline' ? ' data-view-kind="timeline"' : '';
      return `    <div class="gizmo-panel"${ratio} data-gizmo="${escapeHtml(gid)}" data-view="${escapeHtml(vname)}"${kindAttr}></div>`;
    })
    .join('\n');

  const panelsStyle = resolved.panel_columns
    ? ` style="grid-template-columns: ${escapeHtml(resolved.panel_columns)};"`
    : '';

  const controlsParts = [];
  for (const c of resolved.controls) {
    if (c.kind === 'checkbox') {
      const checked = Number(c.value) >= 0.5 ? ' checked' : '';
      controlsParts.push(
        `    <label><input type="checkbox" data-ui-value="${escapeHtml(c.name)}"${checked}> ${escapeHtml(c.label)}</label>`
      );
    } else {
      const unit = c.unit ? ` data-unit="${escapeHtml(c.unit)}"` : '';
      controlsParts.push(
        `    <label>${escapeHtml(c.label)} <input type="range" data-ui-value="${escapeHtml(c.name)}"${unit} min="${c.min}" max="${c.max}" step="${c.step}" value="${c.value}"></label>`
      );
    }
  }
  for (const a of resolved.actions) {
    controlsParts.push(
      `    <button type="button" data-action="${escapeHtml(a.name)}">${escapeHtml(a.label)}</button>`
    );
  }
  const controlsHtml =
    controlsParts.length > 0
      ? `  <div class="gizmo-controls" data-gizmo="${escapeHtml(gid)}">\n${controlsParts.join('\n')}\n  </div>\n`
      : '';

  const firstSvg = Object.values(resolved.views).find((v) => v.svg)?.svg;
  const noscriptHtml = firstSvg
    ? `  <noscript><p>Interactive figure requires JavaScript.</p><img src="${escapeHtml(joinUrl(instPrefix, firstSvg))}" alt="${escapeHtml(resolved.name)}"></noscript>\n`
    : '';

  const captionHtml = resolved.caption
    ? `  <figcaption>${escapeHtml(resolved.caption)}</figcaption>\n`
    : '';

  return `<script type="application/json" data-gizmo="${escapeHtml(gid)}">
${JSON.stringify(clientManifest, null, 2)}
</script>
<figure class="gizmo">
  <div class="gizmo-panels"${panelsStyle}>
${panelsHtml}
  </div>
  <div class="gizmo-metrics" data-gizmo="${escapeHtml(gid)}"></div>
${controlsHtml}${noscriptHtml}${captionHtml}</figure>`;
}

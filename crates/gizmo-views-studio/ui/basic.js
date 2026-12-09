// View editors for the built-in kinds that need little authoring: svg, timeline, gpu, and a
// fallback for custom kinds. The svg editor only manages assets; drawing is the host's job.

import { registerViewEditor } from '../../registry.js';
import { el, field, jsonPropsEditor } from '../../ui.js';
import { viewSource, detachSource, editorLabel } from '../../sources.js';

const panelStyle = 'background:#ffffff;border:1px solid var(--gizmo-border);min-height:260px;';

function panel(view, gid, extra = {}) {
  const p = document.createElement('div');
  p.className = 'gizmo-panel';
  p.style.cssText = panelStyle;
  p.dataset.gizmo = gid;
  p.dataset.view = view.slot;
  if (extra.kind) p.dataset.viewKind = extra.kind;
  if (view.props.aspect_ratio) p.style.aspectRatio = view.props.aspect_ratio;
  return p;
}

async function assetText(view, key) {
  if (view.assets[key]) return view.assets[key];
  const url = view.assets[`${key}Url`];
  if (!url) return null;
  const r = await fetch(url);
  return r.ok ? r.text() : null;
}

registerViewEditor('svg', {
  label: 'SVG + keyframes',
  ready: (view) => Boolean(view.assets.svg || view.assets.svgUrl),
  createPanel: (view, gid) => panel(view, gid),
  manifest: (view, urls) => {
    const m = { kind: 'svg', ...view.props, svg: urls.svg(view) };
    const kf = urls.keyframes(view);
    if (kf) m.keyframes = kf;
    return m;
  },
  /** `views/<slot>/view.svg` and `views/<slot>/keyframes.json` (empty keyframes if none). */
  async exportFiles(view) {
    const svg = await assetText(view, 'svg');
    if (!svg) return [];
    const kf = (await assetText(view, 'keyframes')) || '{ "base": {}, "keys": {} }\n';
    return [
      { name: 'view.svg', data: svg },
      { name: 'keyframes.json', data: kf },
    ];
  },
  render(container, ctx) {
    const { view } = ctx;
    const svgLen = view.assets.svg?.length;
    let kfInfo = 'none';
    if (view.assets.keyframes) {
      try {
        const kf = JSON.parse(view.assets.keyframes);
        kfInfo = `${Object.keys(kf.keys || {}).length} key sets`;
        if (Array.isArray(kf.annotations)) kfInfo += `, ${kf.annotations.length} annotations`;
      } catch {
        kfInfo = 'invalid JSON';
      }
    } else if (view.assets.keyframesUrl) {
      kfInfo = view.assets.keyframesUrl;
    }
    container.append(
      el('div', { class: 'studio-kv' }, [
        el('span', {}, 'SVG'),
        el('span', {}, svgLen ? `${(svgLen / 1024).toFixed(1)} kB` : view.assets.svgUrl || 'none — drop one'),
        el('span', {}, 'Keyframes'),
        el('span', {}, kfInfo),
      ])
    );
    const src = viewSource(ctx.inst, view.slot);
    if (src) {
      // Generated: the drawing comes from an instance editor's source; only the source changes it.
      const note = el('div', { class: 'studio-hint' }, `Generated from ${src.file} by ${src.editor}. Edit the source, or load a new one; the drawing is read-only here.`);
      editorLabel(src.editor).then((label) => {
        note.textContent = `Generated from ${src.file} by ${label}. Edit the source, or load a new one; the drawing is read-only here.`;
      });
      const input = el('input', { type: 'file', class: 'hidden', accept: '.src.svg' });
      input.addEventListener('change', () => ctx.importAssets(input.files, view));
      const load = el('button', { type: 'button' }, 'Load new source…');
      load.addEventListener('click', () => input.click());
      const detach = el('button', { type: 'button', title: 'Keep the drawing as plain files and drop the source' }, 'Detach source');
      detach.addEventListener('click', () => {
        detachSource(ctx.inst, src);
        ctx.commit();
      });
      container.append(note, el('div', { class: 'studio-btn-row' }, [load, detach, input]));
    } else {
      const input = el('input', { type: 'file', class: 'hidden', multiple: true, accept: '.svg,.json' });
      input.addEventListener('change', () => ctx.importAssets(input.files, view));
      const clear = el('button', { type: 'button' }, 'Clear assets');
      clear.addEventListener('click', () => {
        view.assets = {};
        ctx.commit();
      });
      const load = el('button', { type: 'button', title: 'A layered .src.svg becomes the source of this drawing' }, 'Load .svg / .src.svg / .keyframes.json…');
      load.addEventListener('click', () => input.click());
      container.append(el('div', { class: 'studio-btn-row' }, [load, clear, input]));
    }
    container.append(field('Aspect ratio', aspectInput(ctx)));
  },
});

function aspectInput(ctx) {
  const inp = el('input', { type: 'text', placeholder: 'auto, e.g. 16 / 10', value: ctx.view.props.aspect_ratio || '' });
  inp.addEventListener('change', () => {
    const v = inp.value.trim();
    if (v) ctx.view.props.aspect_ratio = v;
    else delete ctx.view.props.aspect_ratio;
    ctx.commit();
  });
  return inp;
}

registerViewEditor('timeline', {
  label: 'Timeline',
  createPanel: (view, gid) => panel(view, gid, { kind: 'timeline' }),
  manifest: (view) => ({ kind: 'timeline', ...view.props }),
  render(container, ctx) {
    container.append(field('Aspect ratio', aspectInput(ctx)));
  },
});

registerViewEditor('gpu', {
  label: 'WebGPU canvas',
  createPanel(view, gid) {
    const st = document.createElement('div');
    st.className = 'gizmo-stage';
    st.dataset.gizmo = gid;
    st.dataset.view = view.slot;
    if (view.props.aspect_ratio) st.style.aspectRatio = view.props.aspect_ratio;
    st.innerHTML = '<canvas class="gizmo-canvas"></canvas><svg class="gizmo-overlay" aria-hidden="true"></svg>';
    return st;
  },
  manifest: (view) => ({ kind: 'gpu', ...view.props }),
  render(container, ctx) {
    container.append(field('Aspect ratio', aspectInput(ctx)));
    container.append(jsonPropsEditor(ctx, 'View props (e.g. xLabel, yLabel)'));
  },
});

registerViewEditor('*', {
  label: 'Custom view',
  createPanel: (view, gid) => panel(view, gid, { kind: view.kind }),
  manifest: (view) => ({ kind: view.kind, ...view.props }),
  render(container, ctx) {
    container.append(jsonPropsEditor(ctx, 'View props'));
  },
});

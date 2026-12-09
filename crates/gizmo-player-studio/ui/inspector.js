// keyframe-inspector editor: which keyframe keys become sliders, with labels and units.
// Edits the instance config ({ labels, units, params, phase_speed }); initial values live in the
// generic "Initial values" section.

import { registerEngineEditor } from '../../registry.js';
import { el, field, parseConfig, writeConfig } from '../../ui.js';

// The demo instance Studio starts from the first time a session switches to this engine. Its
// files ship with this plugin (`demo/`).
const here = (f) => new URL(f, import.meta.url).href;
const INVERTER = { svgUrl: here('demo/cmos-inverter.svg'), keyframesUrl: here('demo/cmos-inverter.keyframes.json') };

/** Key names of the instance's keyframes (from the first svg view), or null if unknown. */
function keyframeKeys(inst) {
  const v = inst.views.find((x) => x.kind === 'svg' && x.assets.keyframes);
  if (!v) return null;
  try {
    const kf = JSON.parse(v.assets.keyframes);
    const keys = Array.isArray(kf.keys) ? kf.keys.map((k) => k.name) : Object.keys(kf.keys || {});
    return keys.filter((k) => !k.endsWith(':phase'));
  } catch {
    return null;
  }
}

registerEngineEditor('keyframe-inspector', {
  label: 'Sliders',
  demo: {
    slug: 'cmos-inverter',
    config: JSON.stringify({ units: { 'v(x)': 'V', 'i(Mp:d)': 'mA' } }, null, 2),
    views: { schema: { assets: INVERTER } },
  },
  render(container, ctx) {
    const cfg = parseConfig(ctx);
    if (!cfg) return;
    const keys = keyframeKeys(ctx.inst) || ctx.caps.params.map((p) => p.id);
    if (keys.length === 0) {
      container.append(el('div', { class: 'studio-hint' }, 'Load keyframes to list their keys.'));
      return;
    }
    cfg.labels = cfg.labels || {};
    cfg.units = cfg.units || {};
    const shown = new Set(Array.isArray(cfg.params) ? cfg.params : keys);

    const tidy = () => {
      for (const m of ['labels', 'units']) {
        for (const [k, v] of Object.entries(cfg[m])) if (!v) delete cfg[m][k];
        if (!Object.keys(cfg[m]).length) delete cfg[m];
      }
      const list = keys.filter((k) => shown.has(k));
      if (list.length === keys.length) delete cfg.params;
      else cfg.params = list;
      writeConfig(ctx, cfg);
      cfg.labels = cfg.labels || {};
      cfg.units = cfg.units || {};
    };

    const grid = el('div', { class: 'studio-key-grid' }, [
      el('span', { class: 'studio-hint' }, 'Show'),
      el('span', { class: 'studio-hint' }, 'Key'),
      el('span', { class: 'studio-hint' }, 'Label'),
      el('span', { class: 'studio-hint' }, 'Unit'),
    ]);
    for (const k of keys) {
      const show = el('input', { type: 'checkbox', checked: shown.has(k) });
      show.addEventListener('change', () => {
        if (show.checked) shown.add(k);
        else shown.delete(k);
        tidy();
      });
      const label = el('input', { type: 'text', placeholder: k, value: cfg.labels[k] || '' });
      label.addEventListener('change', () => {
        cfg.labels[k] = label.value.trim();
        tidy();
      });
      const unit = el('input', { type: 'text', class: 'unit', placeholder: '—', value: cfg.units[k] || '' });
      unit.addEventListener('change', () => {
        cfg.units[k] = unit.value.trim();
        tidy();
      });
      grid.append(show, el('code', { title: k }, k), label, unit);
    }
    const speed = el('input', { type: 'number', step: '0.1', min: '0', value: String(cfg.phase_speed ?? 2) });
    speed.addEventListener('change', () => {
      const v = parseFloat(speed.value);
      if (Number.isFinite(v) && v !== 2) cfg.phase_speed = v;
      else delete cfg.phase_speed;
      tidy();
    });
    container.append(grid, field('Phase-key speed (cycles/s, animated `:phase` keys)', speed));
  },
});

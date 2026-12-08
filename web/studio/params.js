// Generic "Initial values" editor, shown for every engine: one control per capability param.
// Values go to `inst.values` (exported as the manifest's `values`) and are applied to the live
// preview immediately, without remounting.

import { el } from './ui.js';
import { engineEditorFor } from './registry.js';

function fmt(v, step) {
  if (!Number.isFinite(v)) return '';
  const digits = step && step < 1 ? Math.min(4, Math.ceil(-Math.log10(step))) : 0;
  return v.toFixed(digits);
}

export function renderParamsEditor(container, ctx) {
  const { inst, caps } = ctx;
  const params = (caps?.params || []).filter((p) => p.kind !== 'step' && p.writable !== false);
  if (params.length === 0) {
    container.append(el('div', { class: 'studio-hint' }, 'This engine exposes no parameters.'));
    return false;
  }
  inst.values = inst.values || {};
  const live = ctx.live();
  const liveValue = (id) => {
    const v = live?.handle?.get_ui_value?.(id);
    return Number.isFinite(v) ? v : undefined;
  };
  const apply = (id, v) => {
    inst.values[id] = v;
    if (live?.handle) {
      live.handle.set_ui_value(id, v);
      live.refresh();
    }
  };

  // Engine editors may own a param's initial value (e.g. fsm: `state` is the config's `initial`).
  const owned = engineEditorFor(inst.engineId)?.initialValues || {};
  const grid = el('div', { class: 'studio-params' });
  for (const p of params) {
    const own = owned[p.id];
    if (own) {
      delete inst.values[p.id];
      const input = el('select', {}, (p.options || []).map((o, i) => el('option', { value: String(i) }, o)));
      input.value = String(own.get(ctx) ?? p.default ?? 0);
      input.addEventListener('change', () => own.set(ctx, Number(input.value)));
      grid.append(el('span', { class: 'studio-param-label pinned', title: own.title || p.id }, own.label || p.label), input, el('span'), el('span'));
      continue;
    }
    const pinned = p.id in inst.values;
    const cur = inst.values[p.id] ?? liveValue(p.id) ?? p.default ?? p.min ?? 0;
    const label = el('span', { class: 'studio-param-label' + (pinned ? ' pinned' : ''), title: p.id }, [
      p.label || p.id,
      p.unit ? ` (${p.unit})` : '',
    ]);
    let input;
    const out = el('span', { class: 'studio-param-val' });
    if (p.kind === 'bool') {
      input = el('input', { type: 'checkbox', checked: cur >= 0.5 });
      input.addEventListener('change', () => {
        apply(p.id, input.checked ? 1 : 0);
        label.classList.add('pinned');
      });
    } else if (p.kind === 'choice') {
      input = el(
        'select',
        {},
        (p.options || []).map((o, i) => el('option', { value: String(i) }, o))
      );
      input.value = String(Math.round(cur));
      input.addEventListener('change', () => {
        apply(p.id, Number(input.value));
        label.classList.add('pinned');
      });
    } else {
      input = el('input', { type: 'range', min: p.min, max: p.max, step: p.step ?? 'any', value: cur });
      out.textContent = fmt(cur, p.step);
      input.addEventListener('input', () => {
        const v = Number(input.value);
        out.textContent = fmt(v, p.step);
        apply(p.id, v);
        label.classList.add('pinned');
      });
    }
    const unpin = el('button', { type: 'button', title: 'Use the engine default', disabled: !pinned }, '↺');
    unpin.addEventListener('click', () => {
      delete inst.values[p.id];
      ctx.commit();
    });
    grid.append(label, input, out, unpin);
  }

  const capture = el('button', { type: 'button', title: 'Store every current preview value as initial value' }, 'Capture current');
  capture.addEventListener('click', () => {
    for (const p of params) {
      if (owned[p.id]) continue;
      const v = liveValue(p.id);
      if (v !== undefined) inst.values[p.id] = v;
    }
    ctx.commit();
  });
  const clear = el('button', { type: 'button', disabled: Object.keys(inst.values).length === 0 }, 'Reset all');
  clear.addEventListener('click', () => {
    inst.values = {};
    ctx.commit();
  });
  container.append(
    grid,
    el('div', { class: 'studio-btn-row' }, [capture, clear])
  );
  return true;
}

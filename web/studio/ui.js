// Small DOM helpers shared by Studio editors.

/** `el('button', { type: 'button', class: 'x' }, ['text', child])` */
export function el(tag, attrs = {}, children = []) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === undefined || v === null || v === false) continue;
    if (k === 'class') node.className = v;
    else if (k === 'value') node.value = v;
    else if (k === 'checked') node.checked = Boolean(v);
    else if (k === 'dataset') Object.assign(node.dataset, v);
    else if (k.startsWith('on') && typeof v === 'function') node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? '' : String(v));
  }
  for (const c of [].concat(children)) {
    if (c === null || c === undefined || c === false) continue;
    node.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return node;
}

export function field(label, input) {
  return el('label', { class: 'studio-field' }, [label, input]);
}

/** Textarea editing `ctx.view.props` as JSON; applies on blur when valid. */
export function jsonPropsEditor(ctx, label) {
  const ta = el('textarea', { class: 'studio-json-small', spellcheck: 'false' });
  ta.value = JSON.stringify(ctx.view.props || {}, null, 2);
  ta.addEventListener('change', () => {
    try {
      const v = JSON.parse(ta.value || '{}');
      if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('expected an object');
      ctx.view.props = v;
      ta.classList.remove('err');
      ctx.commit();
    } catch (err) {
      ta.classList.add('err');
      ctx.setStatus(`View props: ${err.message}`, true);
    }
  });
  return field(label, ta);
}

/** Parse the instance config, or null (with a status message) if invalid. */
export function parseConfig(ctx) {
  try {
    return JSON.parse(ctx.inst.configText || '{}');
  } catch (err) {
    ctx.setStatus(`Config JSON error: ${err.message}`, true);
    return null;
  }
}

export function writeConfig(ctx, cfg) {
  ctx.inst.configText = JSON.stringify(cfg, null, 2);
  ctx.commit({ config: true });
}

let studioWasmPromise = null;

/** The authoring WASM module (SVG layer compiler, trace conversion), loaded on first use. */
export function studioWasm() {
  if (!studioWasmPromise) {
    studioWasmPromise = (async () => {
      const mod = await import('../engines/studio/pkg/gizmo_studio_wasm.js');
      await mod.default();
      return mod;
    })();
  }
  return studioWasmPromise;
}

/**
 * Editable table of objects. `columns`: [{ key, label, type: 'text'|'num'|'select'|'bool',
 * options?: [[value, label]], step?, width? }]. Calls `onChange()` after any edit, row removal
 * or addition (`makeRow()` returns the new row; omit to disable adding).
 */
export function tableEditor(rows, columns, { onChange, makeRow, minRows = 0 } = {}) {
  const table = el('div', { class: 'studio-table' });
  table.style.gridTemplateColumns = columns.map((c) => c.width || '1fr').join(' ') + ' auto';
  for (const c of columns) table.append(el('span', { class: 'studio-th', title: c.title || '' }, c.label));
  table.append(el('span'));
  rows.forEach((row, i) => {
    for (const c of columns) {
      let input;
      const val = c.get ? c.get(row) : row[c.key];
      const set = (v) => (c.set ? c.set(row, v) : (row[c.key] = v));
      if (c.type === 'custom') {
        // `render(row, changed)` builds the cell; call `changed()` after updating the row.
        input = c.render(row, () => onChange?.());
      } else if (c.type === 'select') {
        input = el('select', {}, c.options.map(([v, l]) => el('option', { value: String(v) }, l)));
        input.value = String(val);
        input.addEventListener('change', () => {
          const opt = c.options.find(([v]) => String(v) === input.value);
          set(opt ? opt[0] : input.value);
          onChange?.();
        });
      } else if (c.type === 'bool') {
        input = el('input', { type: 'checkbox', checked: Boolean(val) });
        input.addEventListener('change', () => {
          set(input.checked);
          onChange?.();
        });
      } else {
        const num = c.type === 'num';
        input = el('input', { type: num ? 'number' : 'text', step: c.step || 'any', value: val ?? '' });
        input.addEventListener('change', () => {
          set(num ? parseFloat(input.value) || 0 : input.value);
          onChange?.();
        });
      }
      table.append(input);
    }
    const del = el('button', { type: 'button', title: 'Remove row', disabled: rows.length <= minRows }, '×');
    del.addEventListener('click', () => {
      rows.splice(i, 1);
      onChange?.();
    });
    table.append(del);
  });
  if (!makeRow) return table;
  const add = el('button', { type: 'button' }, '+ Row');
  add.addEventListener('click', () => {
    rows.push(makeRow());
    onChange?.();
  });
  return el('div', { class: 'studio-table-wrap' }, [table, el('div', { class: 'studio-btn-row' }, [add])]);
}

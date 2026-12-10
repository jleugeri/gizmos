// Forms from JSON Schema (what `schemars` makes of a block's Rust type): Studio's editor for any
// block without a better one, and for `gizmo/form@1` blocks.
//
//   const f = schemaForm(schema, value, { onChange(value) {} });
//   container.append(f.el);
//   f.setIssues(issues)        // issues with pointers relative to the block
//   f.setValue(value)          // a value changed elsewhere (rebuilds)

import { escapeToken, getAt, setAt } from './doc.js';

const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k != null) e.append(k);
  return e;
};

function resolver(root) {
  return function resolve(s) {
    for (let i = 0; s && typeof s === 'object' && s.$ref && i < 32; i++) {
      const m = /^#\/(\$defs|definitions)\/(.+)$/.exec(s.$ref);
      const target = m ? root[m[1]]?.[m[2].replace(/~1/g, '/').replace(/~0/g, '~')] : null;
      if (!target) return {};
      const { $ref, ...rest } = s;
      s = { ...target, ...rest };
    }
    return s === true || s == null ? {} : s;
  };
}

const typesOf = (s) => (Array.isArray(s.type) ? s.type : s.type ? [s.type] : []);
const nullable = (s) => typesOf(s).includes('null');
const withoutNull = (s) => {
  const t = typesOf(s).filter((x) => x !== 'null');
  return { ...s, type: t.length === 1 ? t[0] : t };
};
const jsonType = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : Number.isInteger(v) ? 'integer' : typeof v);
const fits = (s, v, resolve) => {
  s = resolve(s);
  if ('const' in s) return JSON.stringify(s.const) === JSON.stringify(v);
  if (s.enum) return s.enum.some((e) => JSON.stringify(e) === JSON.stringify(v));
  const t = typesOf(s);
  if (!t.length) {
    if (s.properties && jsonType(v) === 'object') return (s.required || []).every((k) => k in v);
    return true;
  }
  const vt = jsonType(v);
  if (!(t.includes(vt) || (vt === 'integer' && t.includes('number')))) return false;
  return vt !== 'object' || (s.required || []).every((k) => k in v);
};

/** A value of schema `s` to start with. */
function initial(s, resolve) {
  s = resolve(s);
  if ('default' in s) return structuredClone(s.default);
  if ('const' in s) return s.const;
  if (s.enum) return s.enum[0];
  const alts = s.oneOf || s.anyOf;
  if (alts) return initial(alts.find((a) => !nullable(resolve(a))) || alts[0], resolve);
  const t = typesOf(s).filter((x) => x !== 'null')[0];
  switch (t) {
    case 'object': {
      const o = {};
      for (const k of s.required || []) o[k] = initial(s.properties?.[k] ?? {}, resolve);
      return o;
    }
    case 'array': return [];
    case 'string': return '';
    case 'number': case 'integer': return s.minimum ?? 0;
    case 'boolean': return false;
    default: return nullable(s) ? null : {};
  }
}

// A field's label: the schema's title, else its key in words (`max_points`, `maxPoints` → “Max points”).
const words = (key) => {
  const w = String(key).replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/[_-]+/g, ' ').trim().toLowerCase();
  return w ? w[0].toUpperCase() + w.slice(1) : String(key);
};
const label = (s, key) => s.title || words(key);
const hint = (s) => (s.description ? h('div', { class: 'pf-hint' }, s.description) : null);
const isLongText = (key, v) => /svg|html|text|markup|source/i.test(key) || (typeof v === 'string' && (v.includes('\n') || v.length > 80));

export function schemaForm(schema, value, { onChange, readOnly = false } = {}) {
  const resolve = resolver(schema || {});
  const el = h('div', { class: 'pf-form' });
  let current = value === undefined ? initial(schema || {}, resolve) : value;
  let fields = new Map(); // pointer → element to mark

  const set = (ptr, v, rebuild = false) => {
    current = setAt(current, ptr, v);
    onChange?.(current);
    if (rebuild) render();
  };
  const mark = (ptr, e) => {
    fields.set(ptr, e);
    return e;
  };

  function scalar(s, v, ptr, key) {
    const t = typesOf(s)[0];
    if (s.enum || 'const' in s) {
      const opts = s.enum || [s.const];
      const sel = h('select', { disabled: readOnly, onchange: () => set(ptr, opts[sel.selectedIndex]) },
        opts.map((o) => h('option', {}, String(o))));
      sel.selectedIndex = Math.max(0, opts.findIndex((o) => JSON.stringify(o) === JSON.stringify(v)));
      return sel;
    }
    if (t === 'boolean') {
      return h('input', { type: 'checkbox', checked: Boolean(v), disabled: readOnly, onchange: (e) => set(ptr, e.target.checked) });
    }
    if (t === 'number' || t === 'integer') {
      const step = t === 'integer' ? 1 : s.multipleOf ?? 'any';
      const num = h('input', { type: 'number', value: v ?? '', min: s.minimum, max: s.maximum, step, disabled: readOnly });
      const parse = (x) => (t === 'integer' ? parseInt(x, 10) : parseFloat(x));
      const wrap = h('span', { class: 'pf-number' }, num);
      let range = null;
      if (s.minimum != null && s.maximum != null) {
        range = h('input', { type: 'range', min: s.minimum, max: s.maximum, step: t === 'integer' ? 1 : (s.maximum - s.minimum) / 200, value: v ?? s.minimum, disabled: readOnly });
        range.addEventListener('input', () => { num.value = range.value; set(ptr, parse(range.value)); });
        wrap.prepend(range);
      }
      num.addEventListener('change', () => {
        const x = parse(num.value);
        if (Number.isFinite(x)) { if (range) range.value = x; set(ptr, x); }
      });
      return wrap;
    }
    if (t === 'string') {
      if (isLongText(key, v)) {
        const ta = h('textarea', { spellcheck: 'false', rows: Math.min(16, Math.max(3, String(v ?? '').split('\n').length)), disabled: readOnly });
        ta.value = v ?? '';
        ta.addEventListener('change', () => set(ptr, ta.value));
        return ta;
      }
      return h('input', { type: 'text', value: v ?? '', disabled: readOnly, onchange: (e) => set(ptr, e.target.value) });
    }
    return rawJson(v, ptr);
  }

  function rawJson(v, ptr) {
    const ta = h('textarea', { class: 'pf-json', spellcheck: 'false', rows: 4, disabled: readOnly });
    ta.value = JSON.stringify(v ?? null, null, 2);
    ta.addEventListener('change', () => {
      try {
        set(ptr, JSON.parse(ta.value), true);
        ta.classList.remove('pf-bad');
      } catch {
        ta.classList.add('pf-bad');
      }
    });
    return ta;
  }

  function node(s, v, ptr, key) {
    s = resolve(s);
    const alts = s.oneOf || s.anyOf;
    if (alts) {
      const rs = alts.map(resolve);
      // Option<T>: `anyOf: [T, null]`.
      if (rs.length === 2 && rs.some((r) => typesOf(r).length === 1 && typesOf(r)[0] === 'null')) {
        const inner = rs.find((r) => !(typesOf(r).length === 1 && typesOf(r)[0] === 'null'));
        return optional(inner, v, ptr, key);
      }
      // Unit enums as consts.
      if (rs.every((r) => 'const' in r)) return scalar({ enum: rs.map((r) => r.const) }, v, ptr, key);
      let i = rs.findIndex((r) => fits(r, v, resolve));
      if (i < 0) i = 0;
      const sel = h('select', { disabled: readOnly }, rs.map((r, j) => h('option', {}, r.title || r.description?.split('\n')[0] || `option ${j + 1}`)));
      sel.selectedIndex = i;
      sel.addEventListener('change', () => set(ptr, initial(rs[sel.selectedIndex], resolve), true));
      return h('div', { class: 'pf-variant' }, sel, node(rs[i], v, ptr, key));
    }
    if (nullable(s) && typesOf(s).length > 1) return optional(withoutNull(s), v, ptr, key);
    const t = typesOf(s)[0] || (s.properties ? 'object' : null);
    if (t === 'object') return object(s, v ?? {}, ptr);
    if (t === 'array') return array(s, v ?? [], ptr);
    if (t) return scalar(s, v, ptr, key);
    return rawJson(v, ptr);
  }

  function optional(s, v, ptr, key) {
    const on = v != null;
    const box = h('input', { type: 'checkbox', checked: on, disabled: readOnly, title: 'Set a value' });
    box.addEventListener('change', () => set(ptr, box.checked ? initial(s, resolve) : null, true));
    return h('div', { class: 'pf-optional' }, box, on ? node(s, v, ptr, key) : h('span', { class: 'pf-hint' }, 'not set'));
  }

  function object(s, v, ptr) {
    const rows = [];
    const props = s.properties || {};
    for (const [k, ps] of Object.entries(props)) {
      const p = `${ptr}/${escapeToken(k)}`;
      const rps = resolve(ps);
      const present = k in v;
      const required = (s.required || []).includes(k);
      let control;
      if (!present && !required && !('default' in rps)) {
        control = h('button', { type: 'button', class: 'pf-add', disabled: readOnly, onclick: () => set(p, initial(rps, resolve), true) }, '+ set');
      } else {
        control = node(rps, present ? v[k] : initial(rps, resolve), p, k);
      }
      rows.push(mark(p, h('div', { class: 'pf-field' }, h('label', {}, label(rps, k)), control, hint(rps), h('div', { class: 'pf-issues' }))));
    }
    const extra = s.additionalProperties;
    if (extra && typeof extra === 'object') {
      const es = resolve(extra);
      for (const k of Object.keys(v).filter((k) => !(k in props))) {
        const p = `${ptr}/${escapeToken(k)}`;
        const del = h('button', { type: 'button', class: 'pf-del', disabled: readOnly, title: 'Remove', onclick: () => set(p, undefined, true) }, '×');
        rows.push(mark(p, h('div', { class: 'pf-field pf-entry' }, h('label', {}, k), node(es, v[k], p, k), del, h('div', { class: 'pf-issues' }))));
      }
      const name = h('input', { type: 'text', placeholder: 'name', disabled: readOnly });
      const add = h('button', { type: 'button', disabled: readOnly }, '+ add');
      add.addEventListener('click', () => {
        const k = name.value.trim();
        if (k && !(k in v)) set(`${ptr}/${escapeToken(k)}`, initial(es, resolve), true);
      });
      rows.push(h('div', { class: 'pf-add-row' }, name, add));
    }
    return h('div', { class: ptr ? 'pf-object' : 'pf-object pf-root' }, rows);
  }

  function array(s, v, ptr) {
    const is = resolve(s.items || {});
    const rows = v.map((item, i) => {
      const p = `${ptr}/${i}`;
      const del = h('button', { type: 'button', class: 'pf-del', disabled: readOnly, title: 'Remove', onclick: () => set(p, undefined, true) }, '×');
      return mark(p, h('div', { class: 'pf-item' }, h('span', { class: 'pf-index' }, String(i + 1)), node(is, item, p, String(i)), del, h('div', { class: 'pf-issues' })));
    });
    const add = h('button', { type: 'button', class: 'pf-add', disabled: readOnly, onclick: () => set(`${ptr}/-`, initial(is, resolve), true) }, '+ add');
    return h('div', { class: 'pf-array' }, rows, add);
  }

  let issues = [];
  function render() {
    fields = new Map();
    const root = mark('', h('div', {}, node(schema || {}, current, '', ''), h('div', { class: 'pf-issues' })));
    el.replaceChildren(root);
    showIssues();
  }

  function showIssues() {
    for (const e of fields.values()) {
      e.classList.remove('pf-has-error', 'pf-has-warning');
      e.querySelector(':scope > .pf-issues')?.replaceChildren();
    }
    for (const i of issues) {
      // The nearest field at or above the issue's pointer.
      let p = i.at;
      while (!fields.has(p) && p) p = p.slice(0, p.lastIndexOf('/'));
      const f = fields.get(p) || fields.get('');
      f.classList.add(i.severity === 'error' ? 'pf-has-error' : 'pf-has-warning');
      f.querySelector(':scope > .pf-issues')?.append(h('div', { class: `pf-issue pf-${i.severity}` }, (p !== i.at ? `${i.at.slice(p.length)}: ` : '') + i.message));
    }
  }

  render();
  return {
    el,
    value: () => current,
    setValue(v) {
      current = v;
      render();
    },
    setIssues(list) {
      issues = list || [];
      showIssues();
    },
  };
}

export { getAt };

/** A value of `schema` to start a block with (its defaults, required fields filled in). */
export function initialValue(schema) {
  return initial(schema || {}, resolver(schema || {}));
}

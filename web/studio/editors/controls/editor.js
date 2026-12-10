// Studio's editor for `gizmo/controls@1` blocks: which of the figure's controls its bar shows, in
// what order, under what labels. An in-page editor (docs/packages.md) with one sidebar view,
// shown with the Preview tab (`with: 'preview'`).
//
// The block refines the package's rules (`show`, `hide`, `labels`, `html`); the list here is the
// instance's actual controls (its interface), so nobody writes id patterns by hand. Edits write
// `show` (the ticked controls, in order) and `labels` (only those that differ); “Use the
// gizmo's defaults” unsets the block.

export const types = ['gizmo/controls@1'];

export const views = [{ id: 'controls', label: 'Controls', place: 'sidebar', with: 'preview' }];

let styled = false;
function style() {
  if (styled) return;
  styled = true;
  document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: new URL('./controls.css', import.meta.url).href }));
}

const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'class') e.className = v;
    else if (k === 'value') e.value = v;
    else if (k === 'checked') e.checked = !!v;
    else if (v != null && v !== false) e.setAttribute(k, v === true ? '' : v);
  }
  e.append(...kids.flat(Infinity).filter((k) => k != null && k !== false));
  return e;
};

const KIND = { input: 'slider', action: 'button', output: 'readout' };

/** Every control of the interface, in its order: `{ id, kind, label, auto }` (as the bar computes them). */
function allControls(iface) {
  return [
    ...(iface?.inputs || []).map((p) => ({ id: p.id, kind: 'input', what: p.kind === 'choice' ? 'choice' : p.kind === 'toggle' ? 'toggle' : 'slider', label: p.label, auto: p.auto_nav !== false })),
    ...(iface?.actions || []).map((a) => ({ id: a.id, kind: 'action', label: a.label, auto: true })),
    ...(iface?.outputs || []).map((r) => ({ id: r.id, kind: 'output', label: r.label, auto: true })),
  ];
}

/**
 * `value` is the block (unset: the package's rules alone); `at` its pointer (`/views/<slot>`);
 * `context()` gives the interface and the generated files (the bar as computed now).
 */
export function open({ value, onChange, context, at = '/views/nav' }) {
  style();
  const slot = decodeURIComponent(at.split('/').pop()).replace(/~1/g, '/').replace(/~0/g, '~');
  let block = value ?? null;
  let last = JSON.stringify(block);
  const mounted = new Set();

  const generatedBar = () => {
    const bytes = context?.()?.generated?.get?.(`views/${slot}/controls.json`);
    if (!bytes) return null;
    try {
      return JSON.parse(new TextDecoder().decode(bytes));
    } catch {
      return null;
    }
  };

  function write(rows) {
    const labels = {};
    for (const r of rows) if (r.custom && r.custom !== r.label) labels[r.id] = r.custom;
    const next = { show: rows.filter((r) => r.on).map((r) => r.id) };
    if (Object.keys(labels).length) next.labels = labels;
    if (block?.html) next.html = block.html;
    block = next;
    last = JSON.stringify(block);
    onChange(block);
  }

  function draw(el) {
    const iface = context?.()?.interface;
    const head = h('header', { class: 'ct-head' }, h('strong', {}, 'Controls'));
    if (!iface) {
      el.replaceChildren(h('div', { class: 'ct' }, head, h('div', { class: 'ct-dim' }, 'The controls appear once the gizmo has no errors.')));
      return;
    }
    const all = allControls(iface);
    const bar = generatedBar();
    const shownIds = (bar?.items || []).map((i) => i.id);
    const wanted = block?.show?.length ? block.show : null;
    // Rows: what the bar shows, in its order, then the rest in the interface's order.
    // Ids are what the rules match, so an id used twice (an input and a readout `state`) is one
    // row: the one the bar shows, else the first.
    const seen = new Set(shownIds);
    const rows = [
      ...(bar?.items || []).map((it) => all.find((c) => c.id === it.id && c.kind === it.kind)).filter(Boolean),
      ...all.filter((c) => !seen.has(c.id) && seen.add(c.id)),
    ].map((c) => {
      // Ticked by this instance, but the gizmo's own rules leave it out.
      const blocked = !!wanted && wanted.includes(c.id) && !shownIds.includes(c.id);
      return { ...c, on: shownIds.includes(c.id) || blocked, shown: shownIds.includes(c.id), custom: block?.labels?.[c.id] || '', blocked };
    });
    if (block) {
      head.append(h('button', { type: 'button', class: 'ct-reset', title: 'Forget this instance’s changes: the gizmo’s own choice of controls', onclick: () => {
        block = null;
        last = 'null';
        onChange(undefined);
      } }, 'Use defaults'));
    }

    const list = h('div', { class: 'ct-list' });
    let dragged = null;
    rows.forEach((r, i) => {
      const tick = h('input', { type: 'checkbox', checked: r.on, title: 'Show it in the bar' });
      tick.addEventListener('change', () => {
        r.on = tick.checked;
        write(rows);
      });
      const label = h('input', { type: 'text', value: r.custom, placeholder: r.label || r.id, title: `Label (default: ${r.label || r.id})` });
      label.addEventListener('change', () => {
        r.custom = label.value.trim();
        write(rows);
      });
      const row = h('div', { class: `ct-row${r.shown ? '' : ' ct-off'}`, draggable: 'true', title: `${r.what || KIND[r.kind]} \`${r.id}\`` },
        h('span', { class: 'ct-grip', title: 'Drag to reorder' }, '⋮⋮'),
        tick,
        h('span', { class: 'ct-kind' }, r.what || KIND[r.kind]),
        label,
        r.blocked ? h('span', { class: 'ct-note', title: 'The gizmo’s own rules hide this control' }, 'hidden by the gizmo') : null);
      row.addEventListener('dragstart', (e) => {
        dragged = i;
        e.dataTransfer.effectAllowed = 'move';
        row.classList.add('ct-dragging');
      });
      row.addEventListener('dragend', () => row.classList.remove('ct-dragging'));
      row.addEventListener('dragover', (e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = 'move';
      });
      row.addEventListener('drop', (e) => {
        e.preventDefault();
        if (dragged == null || dragged === i) return;
        const [moved] = rows.splice(dragged, 1);
        rows.splice(i, 0, moved);
        dragged = null;
        write(rows);
      });
      list.append(row);
    });

    const html = h('textarea', { spellcheck: 'false', rows: 5, placeholder: '<button data-action="…">…</button>' });
    html.value = block?.html || '';
    html.addEventListener('change', () => {
      const next = { ...(block || {}) };
      if (html.value.trim()) next.html = html.value;
      else delete next.html;
      block = Object.keys(next).length ? next : null;
      last = JSON.stringify(block);
      onChange(block ?? undefined);
    });
    el.replaceChildren(h('div', { class: 'ct' }, head, list,
      h('details', { class: 'ct-adv', open: !!block?.html },
        h('summary', {}, 'Custom HTML instead of the bar'),
        h('div', { class: 'ct-dim' }, 'Elements with data-ui-value, data-action or data-readout become the controls.'),
        html)));
  }

  return {
    mount(id, el) {
      mounted.add(el);
      draw(el);
      return () => {
        mounted.delete(el);
        el.replaceChildren();
      };
    },
    // The block or the bar changed (every update regenerates the bar): draw again, unless the
    // user is typing in it.
    update(next) {
      const text = JSON.stringify(next ?? null);
      if (text !== last) {
        last = text;
        block = next ?? null;
      }
      for (const el of mounted) if (!el.contains(document.activeElement)) draw(el);
    },
    close() {
      mounted.clear();
    },
  };
}

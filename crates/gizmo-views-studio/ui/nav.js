// Nav view editor: drag capability items (actions, params, readouts) into titled groups.
//
// The layout lives in gizmo.json as the nav view's `items` (what the host's nav viewer draws):
// ids, `{ id, label }`, `{ readout, label }` and groups `{ group, items }`. Without `items` (or
// hand-written `html`) the viewer builds the bar from the engine's capabilities.

import { registerViewEditor } from '../../registry.js';
import { el } from '../../ui.js';

/** Palette items offered by an engine's capabilities. */
export function paletteItems(caps) {
  const out = [];
  for (const a of caps.actions) out.push({ type: 'action', id: a.id, label: a.label || a.id });
  for (const p of caps.params) {
    if (p.kind === 'step') out.push({ type: 'readout', id: 'step', label: 'Step' });
    else out.push({ type: 'param', id: p.id, label: p.label || p.id, pkind: p.kind, options: p.options });
  }
  for (const r of caps.readouts) {
    if (!out.some((o) => o.type === 'readout' && o.id === r.id)) {
      out.push({ type: 'readout', id: r.id, label: r.label || r.id, rkind: r.kind });
    }
  }
  return out;
}

/** What gizmo-host's automatic bar shows, in its order: [type, id] pairs. */
function autoItems(caps) {
  const hasStep = caps.params.some((p) => p.kind === 'step');
  return [
    ...caps.actions.map((a) => ['action', a.id]),
    ...caps.params.filter((p) => p.kind !== 'step' && p.auto_nav !== false).map((p) => ['param', p.id]),
    ...(hasStep ? [['readout', 'step']] : []),
    ...caps.readouts.filter((r) => r.kind === 'number').map((r) => ['readout', r.id]),
    ...(hasStep || caps.readouts.some((r) => r.id === 'caption') ? [['readout', 'caption']] : []),
  ];
}

// Auto-layout item names that stand for readouts.
const LEGACY_ITEMS = { step_readout: 'step', time_readout: 'time' };

const sameItem = (a, b) => a.type === b.type && a.id === b.id;

const findItem = (palette, type, id) =>
  palette.find((p) => p.type === type && p.id === id) || (type === 'readout' && id === 'caption' ? { type, id, label: 'Caption' } : null);

/** One `items` entry → an editor item (type, id, label, …), resolved against the palette. */
function toEditorItem(raw, palette) {
  const it = typeof raw === 'string' ? { id: raw } : raw || {};
  let base;
  if (it.readout) base = findItem(palette, 'readout', it.readout) || { type: 'readout', id: it.readout, label: it.readout, stale: true };
  else {
    const id = LEGACY_ITEMS[it.id] || it.id;
    base =
      (LEGACY_ITEMS[it.id] && findItem(palette, 'readout', id)) ||
      findItem(palette, 'action', id) ||
      findItem(palette, 'param', id) ||
      findItem(palette, 'readout', id) || { type: 'action', id, label: id, stale: true };
  }
  return it.label != null ? { ...base, label: it.label } : { ...base };
}

/** gizmo.json `items` → editor groups `[{ title, items }]` (loose items form untitled groups). */
function itemsToGroups(items, palette) {
  const groups = [];
  let loose = null;
  for (const raw of items) {
    if (raw && typeof raw === 'object' && Array.isArray(raw.items)) {
      loose = null;
      groups.push({ title: raw.group || '', items: raw.items.map((r) => toEditorItem(r, palette)) });
    } else {
      if (!loose) groups.push((loose = { title: '', items: [] }));
      loose.items.push(toEditorItem(raw, palette));
    }
  }
  return groups;
}

/** Editor groups → gizmo.json `items`; labels are written only where they differ from the engine's. */
function groupsToItems(groups, palette) {
  const entry = (it) => {
    const own = findItem(palette, it.type, it.id)?.label ?? it.id;
    const custom = it.label != null && it.label !== own ? { label: it.label } : {};
    if (it.type === 'readout' && it.id !== 'caption') return { readout: it.id, ...custom };
    return Object.keys(custom).length ? { id: it.id, ...custom } : it.id;
  };
  if (groups.length === 1 && !groups[0].title) return groups[0].items.map(entry);
  return groups.map((g) => ({ ...(g.title ? { group: g.title } : {}), items: g.items.map(entry) }));
}

registerViewEditor('nav', {
  label: 'Navigation / controls',
  /** The items the engine (and its config) offers for control bars; Studio's checks use it. */
  paletteItems,
  placement: 'footer',
  createPanel(view, gid) {
    const nav = document.createElement('div');
    nav.dataset.gizmo = gid;
    nav.dataset.view = view.slot;
    nav.dataset.viewKind = 'nav';
    return nav;
  },
  render(container, ctx) {
    const { view, caps } = ctx;
    // Everything the engine offers, plus anything already placed (so an item never vanishes
    // from the palette just because the current config stopped offering it).
    const palette = paletteItems(caps);
    const layout = Array.isArray(view.props.items) && view.props.items.length ? itemsToGroups(view.props.items, palette) : null;
    for (const g of layout || []) {
      for (const it of g.items) {
        if (!palette.some((p) => sameItem(p, it))) palette.push({ ...it, label: it.id, stale: true });
      }
    }

    const save = (next) => {
      if (next) view.props.items = groupsToItems(next, palette);
      else delete view.props.items;
      delete view.props.html; // the editor's layout replaces hand-written markup
      ctx.commit();
    };

    if (!layout) {
      const auto = el('div', { class: 'studio-hint' }, view.props.html ? 'Hand-written HTML (gizmo.json “html”)' : 'Automatic');
      const custom = el('button', { type: 'button' }, 'Customize layout');
      custom.addEventListener('click', () => {
        // Start from exactly what the automatic bar shows now, so customizing changes nothing.
        const start = autoItems(caps).map(([type, id]) => findItem(palette, type, id)).filter(Boolean);
        save([{ title: '', items: start.map((p) => ({ ...p })) }]);
      });
      container.append(auto, custom);
      return;
    }

    // Drag payloads: { from: 'palette', item } | { from: 'layout', g, i }
    let drag = null;
    const dropInto = (g, index) => {
      if (!drag) return;
      const next = structuredClone(layout);
      let item;
      if (drag.from === 'layout') {
        item = next[drag.g].items.splice(drag.i, 1)[0];
        if (drag.g === g && drag.i < index) index -= 1;
      } else {
        item = { ...drag.item };
      }
      next[g].items.splice(index, 0, item);
      drag = null;
      save(next);
    };

    const pal = el('div', { class: 'studio-nav-palette', title: 'Drag into a group; drop here to remove' });
    for (const p of palette) {
      const used = layout.some((g) => g.items.some((it) => sameItem(it, p)));
      const chip = el(
        'span',
        {
          class: `studio-chip ${p.type}${used ? ' used' : ''}${p.stale ? ' stale' : ''}`,
          draggable: 'true',
          title: p.stale ? 'Not offered by the current engine/config: it will render empty' : used ? 'Already in the bar (drag again to duplicate)' : 'Drag into a group',
        },
        p.label
      );
      chip.addEventListener('dragstart', (ev) => {
        drag = { from: 'palette', item: p };
        ev.dataTransfer.setData('text/plain', p.id);
      });
      pal.append(chip);
    }
    pal.addEventListener('dragover', (ev) => drag?.from === 'layout' && ev.preventDefault());
    pal.addEventListener('drop', (ev) => {
      ev.preventDefault();
      if (drag?.from !== 'layout') return;
      const next = structuredClone(layout);
      next[drag.g].items.splice(drag.i, 1);
      drag = null;
      save(next);
    });

    const groups = el('div', { class: 'studio-nav-groups' });
    layout.forEach((g, gi) => {
      const title = el('input', { type: 'text', placeholder: 'Group title (optional)', value: g.title || '' });
      title.addEventListener('change', () => {
        const next = structuredClone(layout);
        next[gi].title = title.value.trim();
        save(next);
      });
      const del = el('button', { type: 'button', title: 'Remove group' }, '×');
      del.addEventListener('click', () => {
        const next = structuredClone(layout);
        next.splice(gi, 1);
        save(next.length ? next : null);
      });
      const row = el('div', { class: 'studio-nav-row' });
      g.items.forEach((it, ii) => {
        const chip = el('span', { class: `studio-chip ${it.type}`, draggable: 'true', title: 'Drag to move · double-click to rename' }, it.label ?? it.id);
        chip.dataset.index = String(ii);
        chip.addEventListener('dragstart', (ev) => {
          drag = { from: 'layout', g: gi, i: ii };
          ev.dataTransfer.setData('text/plain', it.id);
        });
        chip.addEventListener('dblclick', () => {
          const lbl = window.prompt('Label', it.label ?? it.id);
          if (lbl === null) return;
          const next = structuredClone(layout);
          next[gi].items[ii].label = lbl;
          save(next);
        });
        row.append(chip);
      });
      row.addEventListener('dragover', (ev) => {
        if (!drag) return;
        ev.preventDefault();
        row.classList.add('drag-over');
      });
      row.addEventListener('dragleave', () => row.classList.remove('drag-over'));
      row.addEventListener('drop', (ev) => {
        ev.preventDefault();
        row.classList.remove('drag-over');
        const chip = ev.target.closest?.('.studio-chip');
        let index = g.items.length;
        if (chip && row.contains(chip)) {
          const r = chip.getBoundingClientRect();
          index = Number(chip.dataset.index) + (ev.clientX > r.left + r.width / 2 ? 1 : 0);
        }
        dropInto(gi, index);
      });
      groups.append(el('div', { class: 'studio-nav-group' }, [el('div', { class: 'studio-nav-group-hdr' }, [title, del]), row]));
    });

    const addGroup = el('button', { type: 'button' }, '+ Group');
    addGroup.addEventListener('click', () => save([...structuredClone(layout), { title: '', items: [] }]));
    const reset = el('button', { type: 'button' }, 'Back to auto');
    reset.addEventListener('click', () => save(null));

    container.append(
      pal,
      groups,
      el('div', { class: 'studio-btn-row' }, [addGroup, reset])
    );
  },
});

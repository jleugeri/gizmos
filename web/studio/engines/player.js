// Engine editors for the player engines: trace-player (pause markers, trace import);
// the fsm editor lives in ./fsm.js. Edits the instance config JSON.

import { registerEngineEditor } from '../registry.js';
import { el, parseConfig, writeConfig, studioWasm } from '../ui.js';

// ---------------------------------------------------------------------------
// trace-player
// ---------------------------------------------------------------------------

registerEngineEditor('trace-player', {
  label: 'Pause markers',
  async importFile(file, ctx) {
    const name = file.name.toLowerCase();
    if (!(name.endsWith('.raw') || name.endsWith('.csv') || name.endsWith('.psf'))) return false;
    const studio = await studioWasm();
    const bytes = new Uint8Array(await file.arrayBuffer());
    const trace = JSON.parse(studio.convert_trace_wasm(file.name, bytes, JSON.stringify({ time_unit: 'ns' })));
    ctx.inst.configText = JSON.stringify({ speed: 1.0, mode: 'stop_at_markers', trace }, null, 2);
    return true;
  },
  render(container, ctx) {
    const cfg = parseConfig(ctx);
    if (!cfg?.trace) {
      container.append(el('div', { class: 'studio-hint' }, 'Drop a SPICE .raw / .csv / .psf to load a trace.'));
      return;
    }
    const markers = (cfg.trace.markers = cfg.trace.markers || []);
    const list = el('div', { class: 'studio-marker-list' });
    markers.forEach((m, idx) => {
      const lbl = el('input', { type: 'text', placeholder: 'Label', value: m.label || m.id || `M${idx + 1}` });
      const t = el('input', { type: 'number', step: '0.1', value: String(m.t ?? 0) });
      const del = el('button', { type: 'button' }, '×');
      const cap = el('input', { type: 'text', class: 'caption', placeholder: 'Pause-frame caption…', value: m.caption || '' });
      const commit = () => {
        m.label = lbl.value;
        m.t = parseFloat(t.value) || 0;
        m.caption = cap.value;
        writeConfig(ctx, cfg);
      };
      for (const inp of [lbl, t, cap]) inp.addEventListener('change', commit);
      del.addEventListener('click', () => {
        markers.splice(idx, 1);
        writeConfig(ctx, cfg);
      });
      list.append(el('div', { class: 'studio-marker-row' }, [lbl, t, del, cap]));
    });
    const add = el('button', { type: 'button' }, '+ Marker');
    add.addEventListener('click', () => {
      const n = markers.length + 1;
      const tr = cfg.trace;
      markers.push({ id: `m${n}`, label: `Stop ${n}`, t: ((tr.t_min ?? 0) + (tr.t_max ?? 0)) * 0.5, stop: true, caption: '' });
      writeConfig(ctx, cfg);
    });
    container.append(list, el('div', { class: 'studio-btn-row' }, [add]));
  },
});

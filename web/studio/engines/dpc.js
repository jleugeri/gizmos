// dpc-svg editor: the dendritic-plateau network (inputs, compartments, synapses), presets, and
// which interactions visitors get. Edits the instance config (a `*.network.json`).

import { registerEngineEditor } from '../registry.js';
import { el, field, parseConfig, writeConfig, tableEditor } from '../ui.js';

// Gallery networks and the neuron schematic each one is drawn for.
const PRESETS = [
  { id: 'dpc-sequence1', label: 'Sequence A → B (1 segment)', svg: 'dpc-sequence1-neuron' },
  { id: 'dpc-sequence2', label: 'Sequence A → B (2 segments)', svg: 'dpc-neuron' },
  { id: 'dpc-coincidence1', label: 'Coincidence (1 segment)', svg: 'dpc-coincidence1-neuron' },
  { id: 'dpc-coincidence2', label: 'Coincidence (2 segments)', svg: 'dpc-coincidence2-neuron' },
];

const FEATURES = [
  ['edit_input_spikes', 'Drag input spikes'],
  ['edit_input_lanes', 'Drag input lanes'],
  ['scrub', 'Scrub timeline'],
  ['zoom', 'Zoom timeline'],
];

function section(title, body) {
  return el('details', { class: 'studio-sub', open: true }, [el('summary', {}, title), body]);
}

registerEngineEditor('dpc-svg', {
  label: 'Network',
  async importFile(file, ctx) {
    if (!file.name.toLowerCase().endsWith('.network.json')) return false;
    ctx.inst.configText = await file.text();
    return true;
  },
  render(container, ctx) {
    const preset = el('select', {}, [
      el('option', { value: '' }, 'Load preset…'),
      ...PRESETS.map((p) => el('option', { value: p.id }, p.label)),
    ]);
    preset.addEventListener('change', async () => {
      const p = PRESETS.find((x) => x.id === preset.value);
      if (!p) return;
      const text = await fetch(`assets/${p.id}.network.json`).then((r) => (r.ok ? r.text() : null));
      if (!text) {
        ctx.setStatus(`Preset ${p.id} not found`, true);
        return;
      }
      ctx.inst.configText = text;
      const v = ctx.inst.views.find((x) => x.kind === 'svg');
      if (v) v.assets = { svgUrl: `assets/${p.svg}.svg`, keyframesUrl: `assets/${p.svg}.keyframes.json` };
      ctx.commit();
    });
    container.append(preset);

    const cfg = parseConfig(ctx);
    if (!cfg) return;
    if (!Array.isArray(cfg.inputs) || !Array.isArray(cfg.nodes)) {
      container.append(el('div', { class: 'studio-hint' }, 'Load a preset or drop a .network.json.'));
      return;
    }
    cfg.synapses = cfg.synapses || [];
    const save = () => writeConfig(ctx, cfg);

    const name = el('input', { type: 'text', value: cfg.name || '' });
    name.addEventListener('change', () => {
      cfg.name = name.value;
      save();
    });
    const dur = el('input', { type: 'number', step: '10', min: '1', value: String(cfg.sim_duration_ms ?? 500) });
    dur.addEventListener('change', () => {
      cfg.sim_duration_ms = Math.max(1, parseFloat(dur.value) || 500);
      save();
    });
    const lanes = el('input', { type: 'number', step: '1', min: '1', value: String(cfg.lane_count ?? 1) });
    lanes.addEventListener('change', () => {
      cfg.lane_count = Math.max(1, parseInt(lanes.value, 10) || 1);
      save();
    });
    container.append(
      el('div', { class: 'studio-row3' }, [field('Name', name), field('Duration (ms)', dur), field('Lanes', lanes)])
    );

    const laneOpts = Array.from({ length: cfg.lane_count || 1 }, (_, i) => [i, String(i)]);
    container.append(
      section(
        `Inputs (${cfg.inputs.length})`,
        tableEditor(
          cfg.inputs,
          [
            { key: 'label', label: 'Label', width: '1.2fr' },
            { key: 'first_ms', label: 'First', type: 'num', title: 'First spike (ms)' },
            { key: 'isi_ms', label: 'ISI', type: 'num', title: 'Inter-spike interval (ms, 0 = single spike)' },
            { key: 'duration_ms', label: 'Until', type: 'num', title: 'Stop repeating after (ms)' },
            { key: 'lane', label: 'Lane', type: 'select', options: laneOpts, width: '52px' },
          ],
          {
            onChange: save,
            makeRow: () => ({ label: `in${cfg.inputs.length + 1}`, first_ms: 50, isi_ms: 0, duration_ms: cfg.sim_duration_ms ?? 500, lane: 0 }),
          }
        )
      )
    );

    const nodeOpts = [[null, '—'], ...cfg.nodes.map((n, i) => [i, n.label || `#${i}`])];
    container.append(
      section(
        `Compartments (${cfg.nodes.length})`,
        tableEditor(
          cfg.nodes,
          [
            { key: 'label', label: 'Label', width: '1.6fr' },
            { key: 'syn_threshold', label: 'Syn θ', type: 'num', title: 'Synaptic threshold' },
            { key: 'branch_threshold', label: 'Br θ', type: 'num', title: 'Branch (child plateau) threshold' },
            { key: 'plateau_duration', label: 'Plateau', type: 'num', title: 'Plateau duration (ms)' },
            {
              key: 'parent',
              label: 'Parent',
              type: 'select',
              options: nodeOpts,
              width: '1.3fr',
              get: (n) => (n.parent ?? null),
              set: (n, v) => (n.parent = v === null || v === 'null' ? null : Number(v)),
            },
            { key: 'is_soma', label: 'Soma', type: 'bool', width: '34px' },
            { key: 'lane', label: 'Lane', type: 'select', options: laneOpts, width: '46px' },
          ],
          {
            onChange: save,
            minRows: 1,
            makeRow: () => ({
              label: `Seg ${cfg.nodes.length + 1}`,
              syn_threshold: 2,
              branch_threshold: 0,
              plateau_duration: 100,
              parent: cfg.nodes.findIndex((n) => n.is_soma),
              is_soma: false,
              lane: 0,
            }),
          }
        )
      )
    );

    const srcOpts = [
      ...cfg.inputs.map((inp, i) => [`input:${i}`, `in ${inp.label || i}`]),
      ...cfg.nodes.map((n, i) => [`node:${i}`, `node ${n.label || i}`]),
    ];
    const tgtOpts = cfg.nodes.map((n, i) => [i, n.label || `#${i}`]);
    container.append(
      section(
        `Synapses (${cfg.synapses.length})`,
        tableEditor(
          cfg.synapses,
          [
            {
              key: 'source',
              label: 'From',
              type: 'select',
              options: srcOpts,
              width: '1.3fr',
              get: (s) => `${s.source?.type}:${s.source?.index}`,
              set: (s, v) => {
                const [type, idx] = String(v).split(':');
                s.source = { type, index: Number(idx) };
              },
            },
            { key: 'target', label: 'To', type: 'select', options: tgtOpts, width: '1.1fr' },
            { key: 'weight', label: 'w', type: 'num', title: 'Weight (negative = inhibitory)' },
            { key: 'psp_duration', label: 'PSP', type: 'num', title: 'PSP duration (ms)' },
            { key: 'delay_ms', label: 'Delay', type: 'num' },
          ],
          {
            onChange: save,
            makeRow: () => ({ source: { type: 'input', index: 0 }, target: 0, weight: 1, psp_duration: 3, delay_ms: 0 }),
          }
        )
      )
    );

    cfg.features = cfg.features || {};
    const feats = el(
      'div',
      { class: 'studio-checks' },
      FEATURES.map(([key, label]) => {
        const cb = el('input', { type: 'checkbox', checked: cfg.features[key] !== false });
        cb.addEventListener('change', () => {
          if (cb.checked) delete cfg.features[key];
          else cfg.features[key] = false;
          if (!Object.keys(cfg.features).length) delete cfg.features;
          save();
        });
        return el('label', {}, [cb, ` ${label}`]);
      })
    );
    container.append(section('Visitor interactions', feats));
  },
});

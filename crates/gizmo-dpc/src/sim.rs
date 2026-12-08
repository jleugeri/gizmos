use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use serde::{Deserialize, Serialize};

/// Ordered finite timestamp in milliseconds for deterministic event-queue ordering.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OrdTime(f32);

impl Eq for OrdTime {}

impl PartialOrd for OrdTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrdTime {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn default_color() -> [f32; 3] {
    [0.5, 0.5, 0.5]
}

fn default_conductance() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "index", rename_all = "lowercase")]
pub enum SynSource {
    Input(usize),
    Node(usize),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputDef {
    pub label: String,
    #[serde(default = "default_color")]
    pub color: [f32; 3],
    #[serde(default)]
    pub first_ms: f32,
    #[serde(default)]
    pub isi_ms: f32,
    #[serde(default)]
    pub duration_ms: f32,
    pub lane: usize,
    #[serde(default)]
    pub schematic_x: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spikes: Option<Vec<f32>>,
}

impl InputDef {
    /// Resolve the explicit spike timestamps in `[0, t_max]` (either from `spikes` or by
    /// expanding `(first_ms, isi_ms, duration_ms)`).
    pub fn resolved_spikes(&self, t_max: f32) -> Vec<f32> {
        if let Some(ref spikes) = self.spikes {
            let mut out: Vec<f32> = spikes
                .iter()
                .copied()
                .filter(|t| t.is_finite() && *t >= 0.0 && *t <= t_max + 1e-4)
                .map(|t| t.clamp(0.0, t_max))
                .collect();
            out.sort_by(f32::total_cmp);
            return out;
        }
        let mut out = Vec::new();
        let end = self.duration_ms.min(t_max);
        if self.first_ms >= 0.0 && self.first_ms <= end {
            if self.isi_ms > 1e-3 {
                let mut t = self.first_ms;
                let mut guard = 0usize;
                while t <= end + 1e-4 && guard < 256 {
                    out.push(t.clamp(0.0, t_max));
                    t += self.isi_ms;
                    guard += 1;
                }
            } else {
                out.push(self.first_ms.clamp(0.0, t_max));
            }
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeDef {
    pub label: String,
    #[serde(default = "default_color")]
    pub color: [f32; 3],
    pub syn_threshold: f32,
    #[serde(default)]
    pub branch_threshold: f32,
    /// Inhibitory veto threshold (`0.0` disables inhibition).
    #[serde(default)]
    pub inh_threshold: f32,
    pub plateau_duration: f32,
    #[serde(default = "default_conductance")]
    pub conductance: f32,
    /// Downstream parent compartment gated by this segment's plateau potential.
    #[serde(default)]
    pub parent: Option<usize>,
    #[serde(default)]
    pub is_soma: bool,
    pub lane: usize,
    #[serde(default)]
    pub schematic_x: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SynapseDef {
    pub source: SynSource,
    pub target: usize,
    /// Positive = excitatory (`syn_input`), negative = inhibitory (`inh_input`).
    pub weight: f32,
    pub psp_duration: f32,
    #[serde(default)]
    pub delay_ms: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DpcNetwork {
    pub name: String,
    pub sim_duration_ms: f32,
    pub inputs: Vec<InputDef>,
    pub nodes: Vec<NodeDef>,
    pub synapses: Vec<SynapseDef>,
    pub lane_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PulseKind {
    /// Input spike + rectangular PSP window.
    InputPsp = 0,
    /// Dendritic plateau potential (sustained active state).
    Plateau = 1,
    /// Somatic output spike.
    SomaSpike = 2,
    /// Inhibitory veto pulse delivered onto a target node.
    Inhibition = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct PulseInterval {
    pub lane: usize,
    pub t_start: f32,
    pub t_end: f32,
    pub kind: PulseKind,
    pub color: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct SimResult {
    pub pulses: Vec<PulseInterval>,
    pub plateau_count: usize,
    pub soma_spike_count: usize,
    pub input_spike_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EventPayload {
    InputSpike {
        input_idx: usize,
    },
    SynDelta {
        target: usize,
        syn_milli: i32,
        inh_milli: i32,
    },
    NodeTimeout {
        node_idx: usize,
        epoch: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SimEvent {
    time: OrdTime,
    seq: u64,
    payload: EventPayload,
}

impl PartialOrd for SimEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SimEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        self.time
            .cmp(&other.time)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct NodeRuntime {
    syn_input: f32,
    branch_input: f32,
    inh_input: f32,
    active_since: Option<f32>,
    active_until: Option<f32>,
    timeout_gen: u32,
}

/// Run exact continuous-time event-driven DPC / TickTockTokens simulation over `[0, sim_duration_ms]`.
pub fn simulate(net: &DpcNetwork) -> SimResult {
    let t_max = net.sim_duration_ms.max(1.0);
    let mut queue: BinaryHeap<Reverse<SimEvent>> = BinaryHeap::new();
    let mut seq = 0u64;
    let mut push = |q: &mut BinaryHeap<Reverse<SimEvent>>, t: f32, payload: EventPayload| {
        if t <= t_max + 1e-4 {
            seq += 1;
            q.push(Reverse(SimEvent {
                time: OrdTime(t),
                seq,
                payload,
            }));
        }
    };

    // Seed input spike trains (explicit or periodic)
    for (idx, inp) in net.inputs.iter().enumerate() {
        for t in inp.resolved_spikes(t_max) {
            push(&mut queue, t, EventPayload::InputSpike { input_idx: idx });
        }
    }

    let mut nodes = vec![NodeRuntime::default(); net.nodes.len()];
    let mut res = SimResult::default();
    let mut dirty = vec![false; net.nodes.len()];

    while let Some(Reverse(first_ev)) = queue.peek().copied() {
        let now = first_ev.time.0;
        if now > t_max + 1e-4 {
            break;
        }
        dirty.fill(false);

        // Drain all events occurring at the same timestamp `now` (within 1e-4 ms)
        while let Some(Reverse(ev)) = queue.peek().copied() {
            if (ev.time.0 - now).abs() > 1e-4 {
                break;
            }
            queue.pop();
            match ev.payload {
                EventPayload::InputSpike { input_idx } => {
                    res.input_spike_count += 1;
                    let inp = &net.inputs[input_idx];
                    // Find representative PSP duration for input lane visualization
                    let psp_vis = net
                        .synapses
                        .iter()
                        .find(|s| s.source == SynSource::Input(input_idx))
                        .map(|s| s.psp_duration)
                        .unwrap_or(3.0);
                    res.pulses.push(PulseInterval {
                        lane: inp.lane,
                        t_start: now,
                        t_end: (now + psp_vis).min(t_max),
                        kind: PulseKind::InputPsp,
                        color: inp.color,
                    });

                    for syn in &net.synapses {
                        if syn.source == SynSource::Input(input_idx) {
                            let t_on = now + syn.delay_ms;
                            let t_off = t_on + syn.psp_duration;
                            let (syn_m, inh_m) = if syn.weight >= 0.0 {
                                ((syn.weight * 1000.0).round() as i32, 0)
                            } else {
                                (0, ((-syn.weight) * 1000.0).round() as i32)
                            };
                            if syn.delay_ms <= 1e-5 {
                                nodes[syn.target].syn_input += syn_m as f32 * 1e-3;
                                nodes[syn.target].inh_input += inh_m as f32 * 1e-3;
                                dirty[syn.target] = true;
                            } else {
                                push(
                                    &mut queue,
                                    t_on,
                                    EventPayload::SynDelta {
                                        target: syn.target,
                                        syn_milli: syn_m,
                                        inh_milli: inh_m,
                                    },
                                );
                            }
                            push(
                                &mut queue,
                                t_off,
                                EventPayload::SynDelta {
                                    target: syn.target,
                                    syn_milli: -syn_m,
                                    inh_milli: -inh_m,
                                },
                            );
                        }
                    }
                }
                EventPayload::SynDelta {
                    target,
                    syn_milli,
                    inh_milli,
                } => {
                    nodes[target].syn_input =
                        (nodes[target].syn_input + syn_milli as f32 * 1e-3).max(0.0);
                    nodes[target].inh_input =
                        (nodes[target].inh_input + inh_milli as f32 * 1e-3).max(0.0);
                    dirty[target] = true;
                }
                EventPayload::NodeTimeout { node_idx, epoch } => {
                    if nodes[node_idx].timeout_gen == epoch
                        && nodes[node_idx].active_until.is_some()
                    {
                        dirty[node_idx] = true;
                    }
                }
            }
        }

        // Delta-cycle resolution at timestamp `now` (instantaneous dendritic gating cascades)
        for _delta in 0..64 {
            let mut next_dirty = vec![false; net.nodes.len()];
            let mut any_changed = false;

            for nid in 0..net.nodes.len() {
                if !dirty[nid] {
                    continue;
                }
                let def = &net.nodes[nid];
                let st = &mut nodes[nid];

                let excited = st.syn_input + 1e-4 >= def.syn_threshold
                    && st.branch_input + 1e-4 >= def.branch_threshold
                    && (def.syn_threshold > 0.0 || def.branch_threshold > 0.0);
                let inhibited = def.inh_threshold > 0.0 && st.inh_input + 1e-4 >= def.inh_threshold;

                enum Transition {
                    None,
                    TurnOn,
                    Extend,
                    TurnOff,
                }

                let tr = match st.active_until {
                    None => {
                        if excited && !inhibited {
                            Transition::TurnOn
                        } else {
                            Transition::None
                        }
                    }
                    Some(t_end) => {
                        if inhibited {
                            Transition::TurnOff
                        } else if now + 1e-4 >= t_end {
                            if excited {
                                Transition::Extend
                            } else {
                                Transition::TurnOff
                            }
                        } else {
                            Transition::None
                        }
                    }
                };

                match tr {
                    Transition::TurnOn => {
                        any_changed = true;
                        st.active_since = Some(now);
                        let t_end = now + def.plateau_duration;
                        st.active_until = Some(t_end);
                        st.timeout_gen = st.timeout_gen.wrapping_add(1);
                        let epoch = st.timeout_gen;
                        push(
                            &mut queue,
                            t_end,
                            EventPayload::NodeTimeout {
                                node_idx: nid,
                                epoch,
                            },
                        );

                        if def.is_soma {
                            res.soma_spike_count += 1;
                        } else {
                            res.plateau_count += 1;
                        }

                        // Propagate dendritic gating to parent segment
                        if let Some(parent_id) = def.parent {
                            nodes[parent_id].branch_input += def.conductance;
                            next_dirty[parent_id] = true;
                        }

                        // Fire axonal synapses (e.g., TickTockTokens lateral inhibition or relays)
                        for syn in &net.synapses {
                            if syn.source == SynSource::Node(nid) {
                                let t_on = now + syn.delay_ms;
                                let t_off = t_on + syn.psp_duration;
                                let (syn_m, inh_m) = if syn.weight >= 0.0 {
                                    ((syn.weight * 1000.0).round() as i32, 0)
                                } else {
                                    (0, ((-syn.weight) * 1000.0).round() as i32)
                                };
                                if syn.weight < 0.0 {
                                    res.pulses.push(PulseInterval {
                                        lane: net.nodes[syn.target].lane,
                                        t_start: t_on,
                                        t_end: t_off.min(t_max),
                                        kind: PulseKind::Inhibition,
                                        color: [0.96, 0.25, 0.37],
                                    });
                                }
                                if syn.delay_ms <= 1e-5 {
                                    nodes[syn.target].syn_input += syn_m as f32 * 1e-3;
                                    nodes[syn.target].inh_input += inh_m as f32 * 1e-3;
                                    next_dirty[syn.target] = true;
                                } else {
                                    push(
                                        &mut queue,
                                        t_on,
                                        EventPayload::SynDelta {
                                            target: syn.target,
                                            syn_milli: syn_m,
                                            inh_milli: inh_m,
                                        },
                                    );
                                }
                                push(
                                    &mut queue,
                                    t_off,
                                    EventPayload::SynDelta {
                                        target: syn.target,
                                        syn_milli: -syn_m,
                                        inh_milli: -inh_m,
                                    },
                                );
                            }
                        }
                    }
                    Transition::Extend => {
                        any_changed = true;
                        let t_end = now + def.plateau_duration;
                        st.active_until = Some(t_end);
                        st.timeout_gen = st.timeout_gen.wrapping_add(1);
                        let epoch = st.timeout_gen;
                        push(
                            &mut queue,
                            t_end,
                            EventPayload::NodeTimeout {
                                node_idx: nid,
                                epoch,
                            },
                        );
                    }
                    Transition::TurnOff => {
                        any_changed = true;
                        if let Some(t0) = st.active_since.take() {
                            res.pulses.push(PulseInterval {
                                lane: def.lane,
                                t_start: t0,
                                t_end: now.min(t_max),
                                kind: if def.is_soma {
                                    PulseKind::SomaSpike
                                } else {
                                    PulseKind::Plateau
                                },
                                color: def.color,
                            });
                        }
                        st.active_until = None;
                        if let Some(parent_id) = def.parent {
                            nodes[parent_id].branch_input =
                                (nodes[parent_id].branch_input - def.conductance).max(0.0);
                            next_dirty[parent_id] = true;
                        }
                    }
                    Transition::None => {}
                }
            }

            if !any_changed {
                break;
            }
            dirty = next_dirty;
        }
    }

    // Close any plateaus still active at t_max
    for (nid, st) in nodes.iter().enumerate() {
        if let Some(t0) = st.active_since {
            let def = &net.nodes[nid];
            res.pulses.push(PulseInterval {
                lane: def.lane,
                t_start: t0,
                t_end: t_max,
                kind: if def.is_soma {
                    PulseKind::SomaSpike
                } else {
                    PulseKind::Plateau
                },
                color: def.color,
            });
        }
    }

    res
}

/// Built-in DPC/TTT tutorial network scenarios.
#[cfg(any(feature = "gpu", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpcPreset {
    Coincidence1 = 0,
    Coincidence2 = 1,
    Sequence1 = 2,
    Sequence2 = 3,
    TttCompetition = 4,
}

#[cfg(any(feature = "gpu", test))]
impl DpcPreset {
    #[cfg(feature = "gpu")]
    pub fn from_index(idx: u32) -> Self {
        match idx {
            0 => Self::Coincidence1,
            1 => Self::Coincidence2,
            2 => Self::Sequence1,
            3 => Self::Sequence2,
            _ => Self::TttCompetition,
        }
    }

    #[cfg(feature = "gpu")]
    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "coincidence1" | "coincidence-1" => Some(Self::Coincidence1),
            "coincidence2" | "coincidence-2" => Some(Self::Coincidence2),
            "sequence1" | "sequence-1" => Some(Self::Sequence1),
            "sequence2" | "sequence-2" => Some(Self::Sequence2),
            "ttt" | "competition" | "ttt-competition" | "wta" => Some(Self::TttCompetition),
            _ => None,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Coincidence1 => "Point Coincidence",
            Self::Coincidence2 => "Plateau Memory",
            Self::Sequence1 => "Sequence A → B",
            Self::Sequence2 => "Sequence A → B → C",
            Self::TttCompetition => "TTT Gating + Veto",
        }
    }
}

#[cfg(any(feature = "gpu", test))]
pub fn build_preset(
    preset: DpcPreset,
    plateau_ms: f32,
    psp_ms: f32,
    time_warp: f32,
    jitter_b_ms: f32,
    reversed: bool,
) -> DpcNetwork {
    let c_a1 = [0.56, 0.94, 0.64];
    let c_a2 = [0.18, 0.76, 0.49];
    let c_sega = [0.15, 0.64, 0.41];
    let c_b1 = [0.86, 0.54, 0.87];
    let c_b2 = [0.75, 0.38, 0.80];
    let c_segb = [0.53, 0.34, 0.84];
    let c_c1 = [0.96, 0.38, 0.32];
    let c_c2 = [0.88, 0.17, 0.20];
    let c_soma = [0.98, 0.68, 0.24];
    let c_soma2 = [0.23, 0.64, 0.96];

    let warp = time_warp.clamp(0.25, 2.5);
    let dur = 500.0;

    match preset {
        // Point neuron soma coincidence detector
        DpcPreset::Coincidence1 => DpcNetwork {
            name: preset.short_label().to_string(),
            sim_duration_ms: dur,
            inputs: vec![
                InputDef {
                    label: "a₁".into(),
                    color: c_a1,
                    first_ms: (39.0 + jitter_b_ms).clamp(0.0, dur),
                    isi_ms: 150.0,
                    duration_ms: dur,
                    lane: 0,
                    schematic_x: 0.22,
                    spikes: None,
                },
                InputDef {
                    label: "a₂".into(),
                    color: c_a2,
                    first_ms: 40.0,
                    isi_ms: 100.0,
                    duration_ms: dur,
                    lane: 1,
                    schematic_x: 0.22,
                    spikes: None,
                },
            ],
            nodes: vec![NodeDef {
                label: "Soma".into(),
                color: c_soma,
                syn_threshold: 2.0,
                branch_threshold: 0.0,
                inh_threshold: 0.0,
                plateau_duration: 5.0,
                conductance: 1.0,
                parent: None,
                is_soma: true,
                lane: 2,
                schematic_x: 0.72,
            }],
            synapses: vec![
                SynapseDef {
                    source: SynSource::Input(0),
                    target: 0,
                    weight: 1.0,
                    psp_duration: psp_ms,
                    delay_ms: 0.0,
                },
                SynapseDef {
                    source: SynSource::Input(1),
                    target: 0,
                    weight: 1.0,
                    psp_duration: psp_ms,
                    delay_ms: 0.0,
                },
            ],
            lane_count: 3,
        },

        // Apical plateau memory without somatic drive
        DpcPreset::Coincidence2 => DpcNetwork {
            name: preset.short_label().to_string(),
            sim_duration_ms: dur,
            inputs: vec![
                InputDef {
                    label: "a₁".into(),
                    color: c_a1,
                    first_ms: (39.0 + jitter_b_ms).clamp(0.0, dur),
                    isi_ms: 150.0,
                    duration_ms: dur,
                    lane: 0,
                    schematic_x: 0.22,
                    spikes: None,
                },
                InputDef {
                    label: "a₂".into(),
                    color: c_a2,
                    first_ms: 40.0,
                    isi_ms: 100.0,
                    duration_ms: dur,
                    lane: 1,
                    schematic_x: 0.22,
                    spikes: None,
                },
            ],
            nodes: vec![
                NodeDef {
                    label: "Seg A".into(),
                    color: c_sega,
                    syn_threshold: 2.0,
                    branch_threshold: 0.0,
                    inh_threshold: 0.0,
                    plateau_duration: plateau_ms,
                    conductance: 1.0,
                    parent: Some(1),
                    is_soma: false,
                    lane: 2,
                    schematic_x: 0.70,
                },
                NodeDef {
                    label: "Soma".into(),
                    color: c_soma,
                    syn_threshold: 2.0,
                    branch_threshold: 1.0,
                    inh_threshold: 0.0,
                    plateau_duration: 5.0,
                    conductance: 1.0,
                    parent: None,
                    is_soma: true,
                    lane: 3,
                    schematic_x: 0.70,
                },
            ],
            synapses: vec![
                SynapseDef {
                    source: SynSource::Input(0),
                    target: 0,
                    weight: 1.0,
                    psp_duration: psp_ms,
                    delay_ms: 0.0,
                },
                SynapseDef {
                    source: SynSource::Input(1),
                    target: 0,
                    weight: 1.0,
                    psp_duration: psp_ms,
                    delay_ms: 0.0,
                },
            ],
            lane_count: 4,
        },

        // 2-stage sequence detector (A -> B)
        DpcPreset::Sequence1 => {
            let t_a = if reversed { 40.0 + 60.0 * warp } else { 40.0 };
            let t_b = if reversed {
                40.0 + jitter_b_ms
            } else {
                40.0 + 60.0 * warp + jitter_b_ms
            };
            DpcNetwork {
                name: preset.short_label().to_string(),
                sim_duration_ms: dur,
                inputs: vec![
                    InputDef {
                        label: "a₁".into(),
                        color: c_a1,
                        first_ms: (t_a - 1.0).clamp(0.0, dur),
                        isi_ms: 150.0,
                        duration_ms: dur,
                        lane: 0,
                        schematic_x: 0.20,
                        spikes: None,
                    },
                    InputDef {
                        label: "a₂".into(),
                        color: c_a2,
                        first_ms: t_a.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 1,
                        schematic_x: 0.20,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₁".into(),
                        color: c_b1,
                        first_ms: (t_b - 1.0).clamp(0.0, dur),
                        isi_ms: 150.0,
                        duration_ms: dur,
                        lane: 3,
                        schematic_x: 0.20,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₂".into(),
                        color: c_b2,
                        first_ms: t_b.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 4,
                        schematic_x: 0.20,
                        spikes: None,
                    },
                ],
                nodes: vec![
                    NodeDef {
                        label: "Seg A".into(),
                        color: c_sega,
                        syn_threshold: 2.0,
                        branch_threshold: 0.0,
                        inh_threshold: 0.0,
                        plateau_duration: plateau_ms,
                        conductance: 1.0,
                        parent: Some(1),
                        is_soma: false,
                        lane: 2,
                        schematic_x: 0.70,
                    },
                    NodeDef {
                        label: "Soma".into(),
                        color: c_soma,
                        syn_threshold: 2.0,
                        branch_threshold: 1.0,
                        inh_threshold: 0.0,
                        plateau_duration: 5.0,
                        conductance: 1.0,
                        parent: None,
                        is_soma: true,
                        lane: 5,
                        schematic_x: 0.70,
                    },
                ],
                synapses: vec![
                    SynapseDef {
                        source: SynSource::Input(0),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(1),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(2),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(3),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                ],
                lane_count: 6,
            }
        }

        // 3-stage time-warp-invariant sequence detector (A -> B -> C)
        DpcPreset::Sequence2 => {
            let t0 = 40.0;
            let (t_a, t_b, t_c) = if reversed {
                (t0 + 110.0 * warp, t0 + 60.0 * warp + jitter_b_ms, t0)
            } else {
                (t0, t0 + 60.0 * warp + jitter_b_ms, t0 + 110.0 * warp)
            };
            DpcNetwork {
                name: preset.short_label().to_string(),
                sim_duration_ms: dur,
                inputs: vec![
                    InputDef {
                        label: "a₁".into(),
                        color: c_a1,
                        first_ms: (t_a - 1.0).clamp(0.0, dur),
                        isi_ms: 150.0,
                        duration_ms: dur,
                        lane: 0,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "a₂".into(),
                        color: c_a2,
                        first_ms: t_a.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 1,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₁".into(),
                        color: c_b1,
                        first_ms: (t_b - 1.0).clamp(0.0, dur),
                        isi_ms: 150.0,
                        duration_ms: dur,
                        lane: 3,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₂".into(),
                        color: c_b2,
                        first_ms: t_b.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 4,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "c₁".into(),
                        color: c_c1,
                        first_ms: (t_c - 1.0).clamp(0.0, dur),
                        isi_ms: 150.0,
                        duration_ms: dur,
                        lane: 6,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "c₂".into(),
                        color: c_c2,
                        first_ms: t_c.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 7,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                ],
                nodes: vec![
                    NodeDef {
                        label: "Seg A".into(),
                        color: c_sega,
                        syn_threshold: 2.0,
                        branch_threshold: 0.0,
                        inh_threshold: 0.0,
                        plateau_duration: plateau_ms,
                        conductance: 1.0,
                        parent: Some(1),
                        is_soma: false,
                        lane: 2,
                        schematic_x: 0.70,
                    },
                    NodeDef {
                        label: "Seg B".into(),
                        color: c_segb,
                        syn_threshold: 2.0,
                        branch_threshold: 1.0,
                        inh_threshold: 0.0,
                        plateau_duration: plateau_ms,
                        conductance: 1.0,
                        parent: Some(2),
                        is_soma: false,
                        lane: 5,
                        schematic_x: 0.70,
                    },
                    NodeDef {
                        label: "Soma".into(),
                        color: c_soma,
                        syn_threshold: 2.0,
                        branch_threshold: 1.0,
                        inh_threshold: 0.0,
                        plateau_duration: 5.0,
                        conductance: 1.0,
                        parent: None,
                        is_soma: true,
                        lane: 8,
                        schematic_x: 0.70,
                    },
                ],
                synapses: vec![
                    SynapseDef {
                        source: SynSource::Input(0),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(1),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(2),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(3),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(4),
                        target: 2,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(5),
                        target: 2,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                ],
                lane_count: 9,
            }
        }

        // TickTockTokens 2-neuron dendritic gating + lateral inhibition veto:
        // Neuron 1 detects (A -> B) and immediately sends a negative-weight veto pulse
        // that suppresses Neuron 2 (which otherwise fires on bare B alone).
        DpcPreset::TttCompetition => {
            let t_a: f32 = if reversed { 120.0 } else { 45.0 };
            let t_b = (45.0 + 55.0 * warp + jitter_b_ms).clamp(5.0, dur - 10.0);
            DpcNetwork {
                name: preset.short_label().to_string(),
                sim_duration_ms: dur,
                inputs: vec![
                    InputDef {
                        label: "a₁".into(),
                        color: c_a1,
                        first_ms: (t_a - 1.0).clamp(0.0, dur),
                        isi_ms: 200.0,
                        duration_ms: dur,
                        lane: 0,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "a₂".into(),
                        color: c_a2,
                        first_ms: t_a.clamp(0.0, dur),
                        isi_ms: 200.0,
                        duration_ms: dur,
                        lane: 1,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₁".into(),
                        color: c_b1,
                        first_ms: (t_b - 1.0).clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 3,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                    InputDef {
                        label: "b₂".into(),
                        color: c_b2,
                        first_ms: t_b.clamp(0.0, dur),
                        isi_ms: 100.0,
                        duration_ms: dur,
                        lane: 4,
                        schematic_x: 0.18,
                        spikes: None,
                    },
                ],
                nodes: vec![
                    NodeDef {
                        label: "Seg A".into(),
                        color: c_sega,
                        syn_threshold: 2.0,
                        branch_threshold: 0.0,
                        inh_threshold: 0.0,
                        plateau_duration: plateau_ms,
                        conductance: 1.0,
                        parent: Some(1),
                        is_soma: false,
                        lane: 2,
                        schematic_x: 0.62,
                    },
                    NodeDef {
                        label: "N1 (A→B)".into(),
                        color: c_soma,
                        syn_threshold: 2.0,
                        branch_threshold: 1.0,
                        inh_threshold: 0.0,
                        plateau_duration: 6.0,
                        conductance: 1.0,
                        parent: None,
                        is_soma: true,
                        lane: 5,
                        schematic_x: 0.62,
                    },
                    NodeDef {
                        label: "N2 (B only)".into(),
                        color: c_soma2,
                        syn_threshold: 2.0,
                        branch_threshold: 0.0,
                        inh_threshold: 1.0,
                        plateau_duration: 6.0,
                        conductance: 1.0,
                        parent: None,
                        is_soma: true,
                        lane: 6,
                        schematic_x: 0.78,
                    },
                ],
                synapses: vec![
                    SynapseDef {
                        source: SynSource::Input(0),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(1),
                        target: 0,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(2),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    SynapseDef {
                        source: SynSource::Input(3),
                        target: 1,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 0.0,
                    },
                    // B also drives N2 (with 1.5 ms axonal delay so N1's fast veto can beat it!)
                    SynapseDef {
                        source: SynSource::Input(2),
                        target: 2,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 1.5,
                    },
                    SynapseDef {
                        source: SynSource::Input(3),
                        target: 2,
                        weight: 1.0,
                        psp_duration: psp_ms,
                        delay_ms: 1.5,
                    },
                    // Signed negative TickTockTokens inhibitory synapse: N1 vetoes N2 for 20 ms
                    SynapseDef {
                        source: SynSource::Node(1),
                        target: 2,
                        weight: -1.0,
                        psp_duration: 20.0,
                        delay_ms: 0.0,
                    },
                ],
                lane_count: 7,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coincidence1_fires_only_on_coincident_volleys() {
        let net = build_preset(DpcPreset::Coincidence1, 100.0, 3.0, 1.0, 0.0, false);
        let res = simulate(&net);
        // Coincidences at 40 ms (39 & 40) and 340 ms (339 & 340)
        assert_eq!(res.soma_spike_count, 2);
    }

    #[test]
    fn coincidence2_triggers_plateaus_without_somatic_spikes() {
        let net = build_preset(DpcPreset::Coincidence2, 100.0, 3.0, 1.0, 0.0, false);
        let res = simulate(&net);
        assert_eq!(res.plateau_count, 2);
        assert_eq!(res.soma_spike_count, 0);
    }

    #[test]
    fn sequence1_requires_ordered_a_before_b() {
        let ok = simulate(&build_preset(
            DpcPreset::Sequence1,
            100.0,
            3.0,
            1.0,
            0.0,
            false,
        ));
        assert_eq!(ok.soma_spike_count, 2);

        // Shift B before A (reversed order) -> no somatic spike
        let rev = simulate(&build_preset(
            DpcPreset::Sequence1,
            100.0,
            3.0,
            1.0,
            0.0,
            true,
        ));
        assert_eq!(rev.soma_spike_count, 0);
    }

    #[test]
    fn sequence2_is_time_warp_invariant_and_order_selective() {
        let normal = simulate(&build_preset(
            DpcPreset::Sequence2,
            100.0,
            3.0,
            1.0,
            0.0,
            false,
        ));
        let fast = simulate(&build_preset(
            DpcPreset::Sequence2,
            100.0,
            3.0,
            0.5,
            0.0,
            false,
        ));
        let slow = simulate(&build_preset(
            DpcPreset::Sequence2,
            100.0,
            3.0,
            1.4,
            0.0,
            false,
        ));
        let rev = simulate(&build_preset(
            DpcPreset::Sequence2,
            100.0,
            3.0,
            1.0,
            0.0,
            true,
        ));

        assert_eq!(normal.soma_spike_count, 2);
        assert_eq!(fast.soma_spike_count, 2);
        assert_eq!(slow.soma_spike_count, 2);
        assert_eq!(rev.soma_spike_count, 0);
    }

    #[test]
    fn ttt_competition_vetoes_n2_when_a_precedes_b() {
        let res = simulate(&build_preset(
            DpcPreset::TttCompetition,
            100.0,
            3.0,
            1.0,
            0.0,
            false,
        ));
        let n1_spikes = res
            .pulses
            .iter()
            .filter(|p| p.kind == PulseKind::SomaSpike && p.lane == 5)
            .count();
        let n2_spikes = res
            .pulses
            .iter()
            .filter(|p| p.kind == PulseKind::SomaSpike && p.lane == 6)
            .count();
        // A fires at 45, 245, 445 ms -> N1 fires & vetoes N2 at 100, 300, 500 ms (3 spikes).
        // Without preceding A, N2 fires freely at 200, 400 ms (2 spikes).
        assert_eq!(n1_spikes, 3);
        assert_eq!(n2_spikes, 2);
        assert_eq!(res.soma_spike_count, 5);
    }
}

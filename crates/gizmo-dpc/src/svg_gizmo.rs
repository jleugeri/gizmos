use std::collections::BTreeMap;

use gizmo_core::{
    ActionSpec, BasicInput, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use gizmo_timeline::{
    AxisMode, DragPhase, MarkKind, PlaybackMode, Playhead, StopMarker, TimelineAction,
    TimelineAxis, TimelineLane, TimelineMark, TimelineScene, TimelineView, VLineSpan,
};
use serde::{Deserialize, Serialize};

use crate::sim::{DpcNetwork, PulseKind, SimResult, SynSource, simulate};

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct DpcFeatures {
    #[serde(default = "default_true")]
    pub edit_input_spikes: bool,
    #[serde(default = "default_true")]
    pub edit_input_lanes: bool,
    #[serde(default = "default_true")]
    pub scrub: bool,
    #[serde(default = "default_true")]
    pub zoom: bool,
    pub params: Option<Vec<String>>,
    pub actions: Option<Vec<String>>,
}

impl Default for DpcFeatures {
    fn default() -> Self {
        Self {
            edit_input_spikes: true,
            edit_input_lanes: true,
            scrub: true,
            zoom: true,
            params: None,
            actions: None,
        }
    }
}

#[derive(Deserialize)]
struct SvgNetworkConfig {
    #[serde(flatten)]
    network: DpcNetwork,
    #[serde(default)]
    lane_keys: Vec<String>,
    #[serde(default)]
    features: DpcFeatures,
}

#[derive(Serialize)]
struct NavPatch<'a> {
    playing: bool,
    t_now: f32,
    t_min: f32,
    t_max: f32,
    unit: &'a str,
    values: BTreeMap<&'a str, f32>,
    capabilities: GizmoCapabilities,
}

/// Pure-SVG DPC sequence detector driven by a JSON network config, [`KeyframeView`] for the
/// neuron schematic, and [`TimelineView`] + [`Playhead`] for the data-driven timeline.
pub struct DpcSvgGizmo {
    base_net: DpcNetwork,
    lane_keys: Vec<String>,
    features: DpcFeatures,

    plateau_ms: f32,
    psp_ms: f32,
    time_warp: f32,
    jitter_b: f32,
    play_speed: f32,
    reversed: bool,
    rolling: bool,
    user_spikes: Vec<Vec<f32>>,
    drag_orig_lane_spikes: Vec<f32>,
    drag_orig_spike_t: f32,

    net: DpcNetwork,
    sim_res: SimResult,

    playhead: Playhead,
    neuron: KeyframeView,
    timeline: TimelineView,
    last_nav_json: Option<String>,
}

impl Default for DpcSvgGizmo {
    fn default() -> Self {
        Self::new()
    }
}

impl DpcSvgGizmo {
    pub fn new() -> Self {
        let base_net = DpcNetwork {
            name: "DPC".into(),
            sim_duration_ms: 500.0,
            inputs: Vec::new(),
            nodes: Vec::new(),
            synapses: Vec::new(),
            lane_count: 1,
        };
        let mut ph = Playhead::new(0.0, 500.0, 90.0);
        ph.mode = PlaybackMode::Loop;
        Self {
            net: base_net.clone(),
            base_net,
            lane_keys: Vec::new(),
            features: DpcFeatures::default(),
            plateau_ms: 100.0,
            psp_ms: 3.0,
            time_warp: 1.0,
            jitter_b: 0.0,
            play_speed: 1.0,
            reversed: false,
            rolling: false,
            user_spikes: Vec::new(),
            drag_orig_lane_spikes: Vec::new(),
            drag_orig_spike_t: 0.0,
            sim_res: SimResult::default(),
            playhead: ph,
            neuron: KeyframeView::new(),
            timeline: TimelineView::new(),
            last_nav_json: None,
        }
    }

    fn target_node_of_input(net: &DpcNetwork, input_idx: usize) -> Option<usize> {
        net.synapses
            .iter()
            .find(|s| s.source == SynSource::Input(input_idx))
            .map(|s| s.target)
    }

    fn axis_mode(&self) -> AxisMode {
        let dur = self.net.sim_duration_ms.max(1.0);
        if self.rolling {
            AxisMode::Rolling {
                window: (dur * 0.5).clamp(80.0, dur),
                anchor_x: 0.5,
            }
        } else {
            AxisMode::Finite {
                t_min: 0.0,
                t_max: dur,
                zoomable: self.features.zoom,
                pannable: self.features.zoom,
            }
        }
    }

    fn recompute(&mut self) {
        let mut net = self.base_net.clone();
        let dur = net.sim_duration_ms.max(1.0);
        let warp = self.time_warp.clamp(0.25, 2.5);

        let n_nodes = net.nodes.len();
        let mut group_anchor = vec![f32::INFINITY; n_nodes];
        for (i, inp) in self.base_net.inputs.iter().enumerate() {
            if let Some(target) = Self::target_node_of_input(&self.base_net, i)
                && target < n_nodes
            {
                group_anchor[target] = group_anchor[target].min(inp.first_ms);
            }
        }
        let t0 = group_anchor
            .iter()
            .copied()
            .filter(|t| t.is_finite())
            .fold(f32::INFINITY, f32::min);
        let t0 = if t0.is_finite() { t0 } else { 40.0 };

        for (i, inp) in net.inputs.iter_mut().enumerate() {
            let target = Self::target_node_of_input(&self.base_net, i);
            let base_t = self.base_net.inputs[i].first_ms;
            let shifted = if let Some(tid) = target
                && tid < n_nodes
                && group_anchor[tid].is_finite()
            {
                let local_stagger = base_t - group_anchor[tid];
                let mapped_tid = if self.reversed {
                    n_nodes.saturating_sub(1).saturating_sub(tid)
                } else {
                    tid
                };
                let anchor = if group_anchor[mapped_tid].is_finite() {
                    group_anchor[mapped_tid]
                } else {
                    group_anchor[tid]
                };
                let jitter = if tid == 1 { self.jitter_b } else { 0.0 };
                t0 + (anchor - t0) * warp + local_stagger + jitter
            } else {
                base_t
            };
            let shift = shifted - base_t;
            let base_spikes = self
                .user_spikes
                .get(i)
                .cloned()
                .unwrap_or_else(|| inp.resolved_spikes(dur));
            inp.spikes = Some(
                base_spikes
                    .into_iter()
                    .map(|t| (t + shift).clamp(0.0, dur))
                    .collect(),
            );
        }

        for node in &mut net.nodes {
            if !node.is_soma {
                node.plateau_duration = self.plateau_ms;
            }
        }
        for syn in &mut net.synapses {
            syn.psp_duration = self.psp_ms;
        }

        self.sim_res = simulate(&net);
        self.net = net;
        self.playhead.set_range(0.0, dur);
        self.sync_markers();
        self.timeline.set_scene(self.build_timeline_scene());
    }

    fn sync_markers(&mut self) {
        let mut markers = Vec::new();
        let mut spike_idx = 0usize;
        for p in &self.sim_res.pulses {
            if p.kind == PulseKind::SomaSpike {
                spike_idx += 1;
                markers.push(StopMarker {
                    id: format!("spike_{spike_idx}"),
                    label: format!("Spike {spike_idx}"),
                    t: p.t_start,
                    stop: true,
                    color: Some([p.color[0], p.color[1], p.color[2], 1.0]),
                    caption: None,
                });
            }
        }
        self.playhead.set_markers(markers);
    }

    fn build_timeline_scene(&self) -> TimelineScene {
        let lane_count = self.net.lane_count.max(1);
        let mut lanes: Vec<TimelineLane> = (0..lane_count)
            .map(|lane| {
                let is_group_start = lane > 0
                    && self
                        .net
                        .inputs
                        .iter()
                        .any(|inp| inp.lane == lane && lane % 3 == 0);
                if let Some(inp) = self.net.inputs.iter().find(|inp| inp.lane == lane) {
                    TimelineLane {
                        id: format!("lane_{lane}"),
                        label: inp.label.clone(),
                        color: [inp.color[0], inp.color[1], inp.color[2], 1.0],
                        bg_tint: None,
                        y_range: None,
                        draggable: self.features.edit_input_lanes,
                        creatable: self.features.edit_input_spikes,
                        separator_before: is_group_start,
                        highlight_opacity: 0.16,
                    }
                } else if let Some(node) = self.net.nodes.iter().find(|nd| nd.lane == lane) {
                    TimelineLane {
                        id: format!("lane_{lane}"),
                        label: node.label.clone(),
                        color: [node.color[0], node.color[1], node.color[2], 1.0],
                        bg_tint: Some([node.color[0], node.color[1], node.color[2], 0.08]),
                        y_range: None,
                        draggable: false,
                        creatable: false,
                        separator_before: false,
                        highlight_opacity: 0.16,
                    }
                } else {
                    TimelineLane {
                        id: format!("lane_{lane}"),
                        label: format!("L{lane}"),
                        color: [0.4, 0.45, 0.55, 1.0],
                        bg_tint: None,
                        y_range: None,
                        draggable: false,
                        creatable: false,
                        separator_before: false,
                        highlight_opacity: 0.14,
                    }
                }
            })
            .collect();

        if lanes.is_empty() {
            lanes.push(TimelineLane {
                id: "lane_0".into(),
                label: "Soma".into(),
                color: [0.96, 0.62, 0.04, 1.0],
                bg_tint: None,
                y_range: None,
                draggable: false,
                creatable: false,
                separator_before: false,
                highlight_opacity: 0.16,
            });
        }

        let mut marks = Vec::new();
        let mut lane_spike_counts = vec![0usize; lane_count];
        for p in &self.sim_res.pulses {
            if p.lane >= lane_count {
                continue;
            }
            let fill = [p.color[0], p.color[1], p.color[2], 1.0];
            let stroke = [p.color[0] * 0.68, p.color[1] * 0.68, p.color[2] * 0.68, 1.0];
            match p.kind {
                PulseKind::InputPsp => {
                    let spike_id = self.lane_to_input_idx(p.lane).map(|inp_idx| {
                        let s_idx = lane_spike_counts[p.lane];
                        lane_spike_counts[p.lane] += 1;
                        format!("spike:{inp_idx}:{s_idx}")
                    });
                    marks.push(TimelineMark::new(MarkKind::Pulse {
                        lane: p.lane,
                        t_start: p.t_start,
                        t_end: p.t_end,
                        rx: 2.0,
                        height_frac: 0.58,
                        fill: [p.color[0], p.color[1], p.color[2], 0.28],
                        stroke: None,
                        stroke_width: 0.0,
                    }));
                    let mut vline = TimelineMark::new(MarkKind::VLine {
                        t: p.t_start,
                        span: VLineSpan::SingleLane { lane: p.lane },
                        color: stroke,
                        width: 2.2,
                        dash: None,
                        badge: None,
                    });
                    if let Some(id) = spike_id {
                        vline = vline
                            .with_id(id)
                            .draggable(self.features.edit_input_spikes)
                            .removable(self.features.edit_input_spikes);
                    }
                    marks.push(vline);
                }
                PulseKind::Plateau => {
                    marks.push(TimelineMark::new(MarkKind::Pulse {
                        lane: p.lane,
                        t_start: p.t_start,
                        t_end: p.t_end,
                        rx: 4.0,
                        height_frac: 0.64,
                        fill,
                        stroke: Some(stroke),
                        stroke_width: 1.2,
                    }));
                }
                PulseKind::SomaSpike => {
                    marks.push(TimelineMark::new(MarkKind::Pulse {
                        lane: p.lane,
                        t_start: p.t_start,
                        t_end: p.t_end,
                        rx: 2.0,
                        height_frac: 0.72,
                        fill,
                        stroke: Some(stroke),
                        stroke_width: 1.2,
                    }));
                }
                PulseKind::Inhibition => {}
            }
        }

        for m in self.playhead.markers() {
            marks.push(
                TimelineMark::new(MarkKind::VLine {
                    t: m.t,
                    span: VLineSpan::AllLanes,
                    color: [0.39, 0.45, 0.55, 0.32],
                    width: 1.2,
                    dash: Some("4 4".into()),
                    badge: None,
                })
                .with_id(format!("pause:{}", m.id)),
            );
        }

        let mut hints = Vec::new();
        if self.features.edit_input_spikes {
            hints.push("Drag/dbl-click/right-click input spikes");
        }
        if self.features.edit_input_lanes {
            hints.push("Drag input lane");
        }
        if self.features.scrub {
            hints.push("Drag plot to scrub");
        }
        if self.features.zoom {
            hints.push("Scroll to zoom");
        }
        let hint = if hints.is_empty() {
            None
        } else {
            Some(hints.join(" • "))
        };

        TimelineScene {
            lanes,
            marks,
            axis: TimelineAxis {
                unit: "ms".into(),
                label: "Time (ms)".into(),
                mode: self.axis_mode(),
            },
            playhead_draggable: self.features.scrub,
            hint,
            playhead_color: [0.863, 0.149, 0.149, 1.0],
        }
    }

    fn parse_spike_id(id: &str) -> Option<(usize, usize)> {
        let rest = id.strip_prefix("spike:")?;
        let (a, b) = rest.split_once(':')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    }

    fn param_allowed(&self, id: &str) -> bool {
        self.features
            .params
            .as_ref()
            .is_none_or(|list| list.iter().any(|p| p == id))
    }

    fn action_allowed(&self, id: &str) -> bool {
        self.features
            .actions
            .as_ref()
            .is_none_or(|list| list.iter().any(|a| a == id))
    }

    fn build_capabilities(&self) -> GizmoCapabilities {
        let has_markers = !self.playhead.markers().is_empty();
        let all_params = vec![
            ParamSpec {
                id: "plateau_ms".into(),
                label: "Plateau".into(),
                kind: ParamType::Float {
                    min: 15.0,
                    max: 220.0,
                    step: Some(5.0),
                    unit: "ms".into(),
                },
                default: self.plateau_ms,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "psp_ms".into(),
                label: "PSP".into(),
                kind: ParamType::Float {
                    min: 1.0,
                    max: 15.0,
                    step: Some(0.5),
                    unit: "ms".into(),
                },
                default: self.psp_ms,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "time_warp".into(),
                label: "Time warp".into(),
                kind: ParamType::Float {
                    min: 0.4,
                    max: 2.0,
                    step: Some(0.05),
                    unit: String::new(),
                },
                default: 1.0,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "jitter_b".into(),
                label: "Shift B".into(),
                kind: ParamType::Float {
                    min: -100.0,
                    max: 100.0,
                    step: Some(2.0),
                    unit: "ms".into(),
                },
                default: 0.0,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "play_speed".into(),
                label: "Speed".into(),
                kind: ParamType::Float {
                    min: 0.0,
                    max: 2.5,
                    step: Some(0.1),
                    unit: "×".into(),
                },
                default: 1.0,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "rolling".into(),
                label: "Rolling".into(),
                kind: ParamType::Bool,
                default: 0.0,
                writable: true,
                enabled: true,
                auto_nav: true,
            },
            ParamSpec {
                id: "stop_at_markers".into(),
                label: "Stop at spikes".into(),
                kind: ParamType::Bool,
                default: 0.0,
                writable: true,
                enabled: has_markers,
                auto_nav: true,
            },
        ];
        let all_actions = vec![
            ActionSpec {
                id: "pause".into(),
                label: "Pause".into(),
                enabled: true,
            },
            ActionSpec {
                id: "reset".into(),
                label: "Reset".into(),
                enabled: true,
            },
            ActionSpec {
                id: "prev_marker".into(),
                label: "Prev Spike".into(),
                enabled: has_markers,
            },
            ActionSpec {
                id: "next_marker".into(),
                label: "Next Spike".into(),
                enabled: has_markers,
            },
            ActionSpec {
                id: "reverse".into(),
                label: "Reverse Order".into(),
                enabled: true,
            },
        ];
        GizmoCapabilities {
            views: vec![ViewSpec::schema(), ViewSpec::activity(), ViewSpec::nav()],
            params: all_params
                .into_iter()
                .filter(|p| self.param_allowed(&p.id))
                .collect(),
            actions: all_actions
                .into_iter()
                .filter(|a| self.action_allowed(&a.id))
                .collect(),
            readouts: vec![ReadoutSpec::number("time", "Time", "ms")],
        }
    }

    fn poll_nav(&mut self, force: bool) -> Option<String> {
        let mut values = BTreeMap::new();
        for id in [
            "plateau_ms",
            "psp_ms",
            "time_warp",
            "jitter_b",
            "play_speed",
            "rolling",
            "stop_at_markers",
        ] {
            if self.param_allowed(id)
                && let Some(v) = self.get_ui_value(id)
            {
                values.insert(id, v);
            }
        }
        let json = serde_json::to_string(&NavPatch {
            playing: self.playhead.playing,
            t_now: self.playhead.t,
            t_min: self.playhead.t_min,
            t_max: self.playhead.t_max,
            unit: "ms",
            values,
            capabilities: self.build_capabilities(),
        })
        .ok()?;
        if !force && self.last_nav_json.as_deref() == Some(json.as_str()) {
            return None;
        }
        self.last_nav_json = Some(json.clone());
        Some(json)
    }

    fn lane_to_input_idx(&self, lane: usize) -> Option<usize> {
        self.net.inputs.iter().position(|inp| inp.lane == lane)
    }

    /// Compute [0, 1] activation per lane at `self.playhead.t` with brief visual decay after short spikes.
    fn lane_activations(&self) -> Vec<f32> {
        let lane_count = self.net.lane_count.max(1);
        let mut act = vec![0.0_f32; lane_count];
        let t = self.playhead.t;
        for p in &self.sim_res.pulses {
            if p.lane >= lane_count {
                continue;
            }
            let tail_ms = match p.kind {
                PulseKind::InputPsp => 18.0,
                PulseKind::Plateau => 12.0,
                PulseKind::SomaSpike => 32.0,
                PulseKind::Inhibition => 14.0,
            };
            if t >= p.t_start && t <= p.t_end {
                act[p.lane] = 1.0;
            } else if t > p.t_end && t <= p.t_end + tail_ms {
                let decay = 1.0 - (t - p.t_end) / tail_ms;
                act[p.lane] = act[p.lane].max(decay * decay);
            }
        }
        act
    }

    fn neuron_state(&self) -> State {
        let act = self.lane_activations();
        let mut st = State::new();
        for (lane, key_name) in self.lane_keys.iter().enumerate() {
            if !key_name.is_empty() && lane < act.len() {
                st.set(key_name.as_str(), act[lane]);
            }
        }
        st
    }
}

impl Gizmo for DpcSvgGizmo {
    fn load_config(&mut self, json: &str) -> Result<(), String> {
        let cfg: SvgNetworkConfig =
            serde_json::from_str(json).map_err(|e| format!("Invalid DPC network JSON: {e}"))?;
        let dur = cfg.network.sim_duration_ms.max(1.0);
        self.user_spikes = cfg
            .network
            .inputs
            .iter()
            .map(|inp| inp.resolved_spikes(dur))
            .collect();
        self.drag_orig_lane_spikes.clear();
        self.drag_orig_spike_t = 0.0;
        self.features = cfg.features;
        if let Some(d) = cfg
            .network
            .nodes
            .iter()
            .find(|n| !n.is_soma)
            .map(|n| n.plateau_duration)
        {
            self.plateau_ms = d;
        }
        if let Some(d) = cfg.network.synapses.first().map(|s| s.psp_duration) {
            self.psp_ms = d;
        }
        if !cfg.lane_keys.is_empty() {
            self.lane_keys = cfg.lane_keys;
        }
        self.base_net = cfg.network;
        self.last_nav_json = None;
        self.recompute();
        Ok(())
    }

    fn capabilities_json(&self) -> Option<String> {
        Some(self.build_capabilities().to_json())
    }

    fn step(&mut self, dt: f32) {
        self.playhead.step(dt);
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        if !self.param_allowed(name) {
            return;
        }
        if self.playhead.set_ui_value(name, value) {
            if name == "play_speed" {
                self.play_speed = value.clamp(0.0, 3.0);
                self.playhead.speed = 90.0 * self.play_speed;
            }
            return;
        }
        let mut changed = false;
        match name {
            "plateau_ms" => {
                self.plateau_ms = value.clamp(10.0, 260.0);
                changed = true;
            }
            "psp_ms" => {
                self.psp_ms = value.clamp(0.5, 25.0);
                changed = true;
            }
            "time_warp" => {
                self.time_warp = value.clamp(0.3, 2.5);
                changed = true;
            }
            "jitter_b" => {
                self.jitter_b = value.clamp(-120.0, 120.0);
                changed = true;
            }
            "rolling" => {
                let next = value >= 0.5;
                if next != self.rolling {
                    self.rolling = next;
                    self.timeline.set_axis_mode(self.axis_mode());
                }
            }
            _ => {}
        }
        if changed {
            self.recompute();
        }
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        match name {
            "plateau_ms" => Some(self.plateau_ms),
            "psp_ms" => Some(self.psp_ms),
            "time_warp" => Some(self.time_warp),
            "jitter_b" => Some(self.jitter_b),
            "play_speed" => Some(self.play_speed),
            "rolling" => Some(if self.rolling { 1.0 } else { 0.0 }),
            _ => self.playhead.get_ui_value(name),
        }
    }

    fn action(&mut self, name: &str) {
        if !self.action_allowed(name) {
            return;
        }
        match name {
            "reset" => {
                self.reversed = false;
                let dur = self.base_net.sim_duration_ms.max(1.0);
                self.user_spikes = self
                    .base_net
                    .inputs
                    .iter()
                    .map(|inp| inp.resolved_spikes(dur))
                    .collect();
                self.drag_orig_lane_spikes.clear();
                self.playhead.reset();
                self.timeline.reset_zoom();
                self.recompute();
            }
            "reverse" => {
                self.reversed = !self.reversed;
                self.recompute();
            }
            other => {
                self.playhead.handle_action(other);
            }
        }
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if matches!(view_id, "schema" | "neuron") {
            self.neuron.configure(config)
        } else {
            Ok(None)
        }
    }

    fn view_input(&mut self, view_id: &str, input_json: &str) {
        match view_id {
            "schema" | "neuron" => {
                if let Some(BasicInput::Pointer { pressed: true, .. }) =
                    BasicInput::parse(input_json)
                {
                    self.playhead.reset();
                }
            }
            "activity" | "timeline" => {
                let Some(act) = self.timeline.handle_input(input_json) else {
                    return;
                };
                let dur = self.base_net.sim_duration_ms.max(1.0);
                match act {
                    TimelineAction::Scrub { t, phase } => match phase {
                        DragPhase::Start => self.playhead.begin_scrub(t),
                        DragPhase::Move => self.playhead.scrub_to(t),
                        DragPhase::End => {
                            self.playhead.scrub_to(t);
                            self.playhead.end_scrub();
                        }
                    },
                    TimelineAction::DragLane {
                        lane, dt, phase, ..
                    } => {
                        if let Some(idx) = self.lane_to_input_idx(lane)
                            && idx < self.user_spikes.len()
                        {
                            match phase {
                                DragPhase::Start => {
                                    self.drag_orig_lane_spikes = self.user_spikes[idx].clone();
                                }
                                DragPhase::Move | DragPhase::End => {
                                    self.user_spikes[idx] = self
                                        .drag_orig_lane_spikes
                                        .iter()
                                        .map(|&s| (s + dt).clamp(0.0, dur))
                                        .collect();
                                    if phase == DragPhase::End {
                                        self.user_spikes[idx].sort_by(f32::total_cmp);
                                    }
                                    self.recompute();
                                }
                            }
                        }
                    }
                    TimelineAction::DragMark { id, dt, phase, .. } => {
                        if let Some((inp_idx, spike_idx)) = Self::parse_spike_id(&id)
                            && inp_idx < self.user_spikes.len()
                            && spike_idx < self.user_spikes[inp_idx].len()
                        {
                            match phase {
                                DragPhase::Start => {
                                    self.drag_orig_spike_t = self.user_spikes[inp_idx][spike_idx];
                                }
                                DragPhase::Move | DragPhase::End => {
                                    self.user_spikes[inp_idx][spike_idx] =
                                        (self.drag_orig_spike_t + dt).clamp(0.0, dur);
                                    if phase == DragPhase::End {
                                        self.user_spikes[inp_idx].sort_by(f32::total_cmp);
                                    }
                                    self.recompute();
                                }
                            }
                        }
                    }
                    TimelineAction::AddMark { lane, t } => {
                        if let Some(inp_idx) = self.lane_to_input_idx(lane)
                            && inp_idx < self.user_spikes.len()
                        {
                            self.user_spikes[inp_idx].push(t.clamp(0.0, dur));
                            self.user_spikes[inp_idx].sort_by(f32::total_cmp);
                            self.recompute();
                        }
                    }
                    TimelineAction::RemoveMark { id } => {
                        if let Some((inp_idx, spike_idx)) = Self::parse_spike_id(&id)
                            && inp_idx < self.user_spikes.len()
                            && spike_idx < self.user_spikes[inp_idx].len()
                        {
                            self.user_spikes[inp_idx].remove(spike_idx);
                            self.recompute();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        match view_id {
            "schema" | "neuron" => self.neuron.poll(&self.neuron_state(), force),
            "activity" | "timeline" => self.timeline.poll(self.playhead.t, force),
            "nav" => self.poll_nav(force),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use gizmo_keyframes::Keyframes;

    use super::*;

    #[test]
    fn loads_network_json_and_polls_neuron_and_timeline_views() {
        let mut g = DpcSvgGizmo::new();
        let net_json = include_str!("../../../web/assets/dpc-sequence2.network.json");
        g.load_config(net_json).unwrap();
        assert_eq!(g.sim_res.soma_spike_count, 2);
        assert_eq!(g.sim_res.plateau_count, 4);

        let kf_json = include_str!("../../../web/assets/dpc-neuron.keyframes.json");
        g.configure_view("neuron", kf_json).unwrap();

        // Advance into Seg A plateau (~50 ms) and check evaluated Frame
        g.step(0.55);
        let neuron_patch = g.poll_view("neuron", false).unwrap();
        assert!(neuron_patch.contains("\"seg-a-glow.opacity\":0.72"));

        let kf = Keyframes::from_json(kf_json).unwrap();
        let frame = kf.eval(&g.neuron_state());
        assert_eq!(frame.scalar("seg-a-glow.opacity"), Some(0.72));
        assert_eq!(frame.scalar("seg-b-glow.opacity"), Some(0.0));

        // Timeline view emits retained scene on first poll, then frame-only on step
        let tl1 = g.poll_view("timeline", false).unwrap();
        assert!(tl1.contains("\"scene\""));
        assert!(tl1.contains("\"frame\""));
        g.step(0.1);
        let tl2 = g.poll_view("timeline", false).unwrap();
        assert!(!tl2.contains("\"scene\""));
        assert!(tl2.contains("\"frame\""));
    }

    #[test]
    fn sequence_reverse_and_lane_drag_work_via_view_input() {
        let mut g = DpcSvgGizmo::new();
        let net_json = include_str!("../../../web/assets/dpc-sequence2.network.json");
        g.load_config(net_json).unwrap();
        assert_eq!(g.sim_res.soma_spike_count, 2);

        g.action("reverse");
        assert_eq!(g.sim_res.soma_spike_count, 0);
        g.action("reverse");
        assert_eq!(g.sim_res.soma_spike_count, 2);

        // Dragging input lane 0 far forward breaks coincidence and suppresses spikes
        g.view_input(
            "timeline",
            r#"{"type":"drag_lane","lane":0,"t":120.0,"dt":0.0,"phase":"start"}"#,
        );
        g.view_input(
            "timeline",
            r#"{"type":"drag_lane","lane":0,"t":180.0,"dt":60.0,"phase":"move"}"#,
        );
        assert_eq!(g.sim_res.soma_spike_count, 0);
    }

    #[test]
    fn rolling_mode_and_stop_at_markers_work() {
        let mut g = DpcSvgGizmo::new();
        g.load_config(include_str!(
            "../../../web/assets/dpc-sequence2.network.json"
        ))
        .unwrap();
        g.set_ui_value("stop_at_markers", 1.0);
        g.set_ui_value("rolling", 1.0);
        let tl: serde_json::Value =
            serde_json::from_str(&g.poll_view("timeline", false).unwrap()).unwrap();
        assert_eq!(tl["scene"]["axis"]["mode"]["mode"], "rolling");
        assert_eq!(tl["scene"]["axis"]["mode"]["anchor_x"], 0.5);

        // Step through simulation until first soma spike stops playhead
        for _ in 0..40 {
            g.step(0.1);
            if g.get_ui_value("playing") == Some(0.0) {
                break;
            }
        }
        assert_eq!(g.get_ui_value("playing"), Some(0.0));
    }

    #[test]
    fn all_four_blog_scenarios_load_and_poll() {
        let scenarios: [(&str, &str, usize, usize); 4] = [
            (
                include_str!("../../../web/assets/dpc-coincidence1.network.json"),
                include_str!("../../../web/assets/dpc-coincidence1-neuron.keyframes.json"),
                0,
                2,
            ),
            (
                include_str!("../../../web/assets/dpc-coincidence2.network.json"),
                include_str!("../../../web/assets/dpc-coincidence2-neuron.keyframes.json"),
                2,
                0,
            ),
            (
                include_str!("../../../web/assets/dpc-sequence1.network.json"),
                include_str!("../../../web/assets/dpc-sequence1-neuron.keyframes.json"),
                2,
                2,
            ),
            (
                include_str!("../../../web/assets/dpc-sequence2.network.json"),
                include_str!("../../../web/assets/dpc-neuron.keyframes.json"),
                4,
                2,
            ),
        ];

        for (net_json, neuron_kf_json, exp_plateaus, exp_spikes) in scenarios {
            let mut g = DpcSvgGizmo::new();
            g.load_config(net_json).unwrap();
            assert_eq!(g.sim_res.plateau_count, exp_plateaus);
            assert_eq!(g.sim_res.soma_spike_count, exp_spikes);
            g.configure_view("neuron", neuron_kf_json).unwrap();
            assert!(g.poll_view("neuron", false).is_some());
            assert!(g.poll_view("timeline", false).is_some());
        }
    }

    #[test]
    fn edits_individual_input_spikes_and_rejects_plateau_lanes() {
        let mut g = DpcSvgGizmo::new();
        g.load_config(include_str!(
            "../../../web/assets/dpc-coincidence1.network.json"
        ))
        .unwrap();
        assert_eq!(g.sim_res.soma_spike_count, 2);

        // Removing the first spike on input 0 leaves only the second coincident spike pair (at 340 ms -> wait: 39+150=189, 40+100=140, 40+300=340, 39+300=339)
        let before = g.user_spikes[0].len();
        g.view_input("activity", r#"{"type":"remove_mark","id":"spike:0:0"}"#);
        assert_eq!(g.user_spikes[0].len(), before - 1);
        assert_eq!(g.sim_res.soma_spike_count, 1);

        // Adding a spike at 40 ms restores coincidence
        g.view_input("activity", r#"{"type":"add_mark","lane":0,"t":40.0}"#);
        assert_eq!(g.user_spikes[0].len(), before);
        assert_eq!(g.sim_res.soma_spike_count, 2);

        // Dragging spike:0:0 far away breaks coincidence again
        g.view_input(
            "activity",
            r#"{"type":"drag_mark","id":"spike:0:0","t":40.0,"dt":0.0,"phase":"start"}"#,
        );
        g.view_input(
            "activity",
            r#"{"type":"drag_mark","id":"spike:0:0","t":80.0,"dt":40.0,"phase":"end"}"#,
        );
        assert_eq!(g.sim_res.soma_spike_count, 1);

        // Attempting to add or drag on soma/plateau lane 2 is rejected
        g.view_input("activity", r#"{"type":"add_mark","lane":2,"t":50.0}"#);
        assert!(
            g.timeline
                .handle_input(r#"{"type":"drag_lane","lane":2,"t":50.0,"dt":5.0,"phase":"move"}"#)
                .is_none()
        );
    }

    #[test]
    fn features_filter_capabilities_and_enforce_params_and_actions() {
        let mut cfg: serde_json::Value = serde_json::from_str(include_str!(
            "../../../web/assets/dpc-sequence2.network.json"
        ))
        .unwrap();
        cfg["features"] = serde_json::json!({
            "edit_input_spikes": true,
            "edit_input_lanes": true,
            "params": ["plateau_ms", "play_speed"],
            "actions": ["pause", "reset"]
        });

        let mut g = DpcSvgGizmo::new();
        g.load_config(&cfg.to_string()).unwrap();

        let caps: serde_json::Value =
            serde_json::from_str(&g.capabilities_json().unwrap()).unwrap();
        let view_ids: Vec<&str> = caps["views"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        assert_eq!(view_ids, ["schema", "activity", "nav"]);
        assert_eq!(caps["views"][0]["kinds"], serde_json::json!(["svg"]));
        assert_eq!(caps["params"].as_array().unwrap().len(), 2);
        assert_eq!(caps["actions"].as_array().unwrap().len(), 2);

        // Allowed param works, disallowed param is ignored
        g.set_ui_value("plateau_ms", 150.0);
        assert_eq!(g.get_ui_value("plateau_ms"), Some(150.0));
        g.set_ui_value("psp_ms", 12.0);
        assert_eq!(g.get_ui_value("psp_ms"), Some(3.0));

        // Disallowed action ("reverse") is ignored
        g.action("reverse");
        assert!(!g.reversed);

        // Semantic views ("schema", "activity", "nav") all poll cleanly
        g.configure_view(
            "schema",
            include_str!("../../../web/assets/dpc-neuron.keyframes.json"),
        )
        .unwrap();
        assert!(g.poll_view("schema", false).is_some());
        assert!(g.poll_view("activity", false).is_some());
        let nav: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav["values"]["plateau_ms"], 150.0);
    }
}

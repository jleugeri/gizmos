use std::fmt::Write as _;

use gizmo_core::{Gizmo, State, metrics_json};
use serde::Deserialize;

use crate::sim::{DpcNetwork, PulseKind, SimResult, SynSource, simulate};

const TIMELINE_W: f32 = 540.0;
const PLOT_X0: f32 = 58.0;
const PLOT_X1: f32 = 512.0;
const PLOT_Y0: f32 = 40.0;
const LANE_H: f32 = 33.0;
const AXIS_BOTTOM_H: f32 = 43.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum DragMode {
    None,
    Input {
        input_idx: usize,
        start_t: f32,
        orig_offset: f32,
    },
    Scrub,
}

#[derive(Deserialize)]
struct SvgNetworkConfig {
    #[serde(flatten)]
    network: DpcNetwork,
    #[serde(default)]
    lane_keys: Vec<String>,
}

/// Pure-SVG DPC sequence detector driven by a JSON network config and Rust-evaluated [`Keyframes`].
pub struct DpcSvgGizmo {
    base_net: DpcNetwork,
    lane_keys: Vec<String>,

    plateau_ms: f32,
    psp_ms: f32,
    time_warp: f32,
    jitter_b: f32,
    play_speed: f32,
    reversed: bool,
    input_offsets: Vec<f32>,

    net: DpcNetwork,
    sim_res: SimResult,
    cached_timeline_svg: String,

    playhead_t: f32,
    hover_lane: Option<usize>,
    drag_mode: DragMode,
    neuron_down: bool,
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
        Self {
            net: base_net.clone(),
            base_net,
            lane_keys: Vec::new(),
            plateau_ms: 100.0,
            psp_ms: 3.0,
            time_warp: 1.0,
            jitter_b: 0.0,
            play_speed: 1.0,
            reversed: false,
            input_offsets: Vec::new(),
            sim_res: SimResult::default(),
            cached_timeline_svg: String::new(),
            playhead_t: 0.0,
            hover_lane: None,
            drag_mode: DragMode::None,
            neuron_down: false,
        }
    }

    fn timeline_height(&self) -> f32 {
        PLOT_Y0 + self.net.lane_count.max(1) as f32 * LANE_H + AXIS_BOTTOM_H
    }

    fn target_node_of_input(net: &DpcNetwork, input_idx: usize) -> Option<usize> {
        net.synapses
            .iter()
            .find(|s| s.source == SynSource::Input(input_idx))
            .map(|s| s.target)
    }

    fn recompute(&mut self) {
        let mut net = self.base_net.clone();
        let dur = net.sim_duration_ms.max(1.0);
        let warp = self.time_warp.clamp(0.25, 2.5);

        // Determine per-node arrival anchor from base_net inputs so time_warp and reverse
        // preserve intra-group coincidence offsets (e.g. a1 at t0-1, a2 at t0).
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
            let drag = self.input_offsets.get(i).copied().unwrap_or(0.0);
            inp.first_ms = (shifted + drag).clamp(0.0, dur);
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
        self.cached_timeline_svg = self.render_timeline_pulses_svg();
    }

    fn lane_to_input_idx(&self, lane: usize) -> Option<usize> {
        self.net.inputs.iter().position(|inp| inp.lane == lane)
    }

    fn rgb_to_hex(rgb: [f32; 3], scale: f32) -> String {
        let ch = |v: f32| (v * scale).clamp(0.0, 1.0).mul_add(255.0, 0.5) as u8;
        format!("#{:02x}{:02x}{:02x}", ch(rgb[0]), ch(rgb[1]), ch(rgb[2]))
    }

    fn t_to_x(&self, t: f32) -> f32 {
        let dur = self.net.sim_duration_ms.max(1.0);
        PLOT_X0 + (t / dur).clamp(0.0, 1.0) * (PLOT_X1 - PLOT_X0)
    }

    fn render_timeline_pulses_svg(&self) -> String {
        let lane_count = self.net.lane_count.max(1);
        let mut s = String::with_capacity(self.sim_res.pulses.len() * 140);
        for p in &self.sim_res.pulses {
            if p.lane >= lane_count {
                continue;
            }
            let x0 = self.t_to_x(p.t_start);
            let x1 = self.t_to_x(p.t_end);
            let y_top = PLOT_Y0 + p.lane as f32 * LANE_H;
            let fill = Self::rgb_to_hex(p.color, 1.0);
            let stroke = Self::rgb_to_hex(p.color, 0.68);

            match p.kind {
                PulseKind::InputPsp => {
                    let w = (x1 - x0).max(2.5);
                    let _ = write!(
                        s,
                        r#"<rect x="{x0:.1}" y="{:.1}" width="{w:.1}" height="19" rx="2" fill="{fill}" fill-opacity="0.28"/>"#,
                        y_top + 7.0
                    );
                    let _ = write!(
                        s,
                        r#"<line x1="{x0:.1}" y1="{:.1}" x2="{x0:.1}" y2="{:.1}" stroke="{stroke}" stroke-width="2.2" stroke-linecap="round"/>"#,
                        y_top + 5.5,
                        y_top + 27.5
                    );
                }
                PulseKind::Plateau => {
                    let w = (x1 - x0).max(4.0);
                    let _ = write!(
                        s,
                        r#"<rect x="{x0:.1}" y="{:.1}" width="{w:.1}" height="21" rx="4" fill="{fill}" stroke="{stroke}" stroke-width="1.2"/>"#,
                        y_top + 6.0
                    );
                }
                PulseKind::SomaSpike => {
                    let w = (x1 - x0).max(4.5);
                    let _ = write!(
                        s,
                        r#"<rect x="{x0:.1}" y="{:.1}" width="{w:.1}" height="24" rx="2" fill="{fill}" stroke="{stroke}" stroke-width="1.2"/>"#,
                        y_top + 4.5
                    );
                }
                PulseKind::Inhibition => {}
            }
        }
        s
    }

    /// Compute [0, 1] activation per lane at `self.playhead_t` with brief visual decay after short spikes.
    fn lane_activations(&self) -> Vec<f32> {
        let lane_count = self.net.lane_count.max(1);
        let mut act = vec![0.0_f32; lane_count];
        let t = self.playhead_t;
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
}

impl Gizmo for DpcSvgGizmo {
    fn load_config(&mut self, json: &str) -> Result<(), String> {
        let cfg: SvgNetworkConfig =
            serde_json::from_str(json).map_err(|e| format!("Invalid DPC network JSON: {e}"))?;
        self.input_offsets = vec![0.0; cfg.network.inputs.len()];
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
        self.recompute();
        Ok(())
    }

    fn step(&mut self, dt: f32) {
        if self.drag_mode == DragMode::None && dt > 0.0 {
            let dur = self.net.sim_duration_ms.max(1.0);
            let speed_ms_per_s = 90.0 * self.play_speed;
            self.playhead_t = (self.playhead_t + dt * speed_ms_per_s) % dur;
        }
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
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
            "play_speed" => {
                self.play_speed = value.clamp(0.0, 3.0);
            }
            _ => {}
        }
        if changed {
            self.recompute();
        }
    }

    fn action(&mut self, name: &str) {
        match name {
            "reset" => {
                self.reversed = false;
                self.input_offsets.fill(0.0);
                self.playhead_t = 0.0;
                self.recompute();
            }
            "reverse" => {
                self.reversed = !self.reversed;
                self.recompute();
            }
            _ => {}
        }
    }

    fn view_pointer(&mut self, view_id: &str, norm_x: f32, norm_y: f32, pressed: bool) {
        if view_id == "neuron" {
            if pressed && !self.neuron_down {
                self.playhead_t = 0.0;
            }
            self.neuron_down = pressed;
            return;
        }

        if view_id != "timeline" {
            return;
        }

        if norm_x < 0.0 || norm_y < 0.0 {
            self.hover_lane = None;
            if !pressed {
                self.drag_mode = DragMode::None;
            }
            return;
        }

        let dur = self.net.sim_duration_ms.max(1.0);
        let lane_count = self.net.lane_count.max(1);
        let svg_x = norm_x * TIMELINE_W;
        let svg_y = (1.0 - norm_y) * self.timeline_height();
        let t = ((svg_x - PLOT_X0) / (PLOT_X1 - PLOT_X0) * dur).clamp(0.0, dur);

        let lane_opt = if (PLOT_X0..=PLOT_X1).contains(&svg_x)
            && svg_y >= PLOT_Y0
            && svg_y < PLOT_Y0 + lane_count as f32 * LANE_H
        {
            Some((((svg_y - PLOT_Y0) / LANE_H).floor() as usize).min(lane_count - 1))
        } else {
            None
        };

        self.hover_lane = lane_opt;

        if !pressed {
            self.drag_mode = DragMode::None;
            return;
        }

        match self.drag_mode {
            DragMode::None => {
                if let Some(lane) = lane_opt {
                    if let Some(input_idx) = self.lane_to_input_idx(lane) {
                        self.drag_mode = DragMode::Input {
                            input_idx,
                            start_t: t,
                            orig_offset: self.input_offsets.get(input_idx).copied().unwrap_or(0.0),
                        };
                    } else {
                        self.drag_mode = DragMode::Scrub;
                        self.playhead_t = t;
                    }
                } else if (PLOT_X0..=PLOT_X1).contains(&svg_x) && svg_y >= PLOT_Y0 {
                    self.drag_mode = DragMode::Scrub;
                    self.playhead_t = t;
                }
            }
            DragMode::Input {
                input_idx,
                start_t,
                orig_offset,
            } => {
                let delta = t - start_t;
                if let Some(slot) = self.input_offsets.get_mut(input_idx) {
                    *slot = (orig_offset + delta).clamp(-200.0, 200.0);
                }
                self.recompute();
            }
            DragMode::Scrub => {
                self.playhead_t = t;
            }
        }
    }

    fn state(&self, view_id: &str) -> Option<State> {
        match view_id {
            "neuron" => {
                let act = self.lane_activations();
                let mut st = State::new();
                for (lane, key_name) in self.lane_keys.iter().enumerate() {
                    if !key_name.is_empty() && lane < act.len() {
                        st.set(key_name.as_str(), act[lane]);
                    }
                }
                Some(st)
            }
            "timeline" => {
                let mut st = State::new();
                st.set("playhead", self.playhead_t);
                let active_hl = match self.drag_mode {
                    DragMode::Input { input_idx, .. } => {
                        self.net.inputs.get(input_idx).map(|inp| inp.lane)
                    }
                    _ => self.hover_lane,
                };
                if let Some(lane) = active_hl {
                    st.set(format!("hl_{lane}"), 1.0);
                }
                Some(st)
            }
            _ => None,
        }
    }

    fn view_overlay_svg(&self, view_id: &str, _width: f32, _height: f32) -> Option<String> {
        if view_id == "timeline" {
            Some(self.cached_timeline_svg.clone())
        } else {
            None
        }
    }

    fn metrics(&self) -> Option<String> {
        let scenario = if self.reversed {
            format!("{} (rev)", self.net.name)
        } else {
            self.net.name.clone()
        };
        let plateaus = self.sim_res.plateau_count.to_string();
        let spikes = self.sim_res.soma_spike_count.to_string();
        let t_now = format!("{:.0} ms", self.playhead_t);
        Some(metrics_json(&[
            ("Scenario", &scenario),
            ("Plateaus", &plateaus),
            ("Output Spikes", &spikes),
            ("Playhead", &t_now),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use gizmo_core::Keyframes;

    use super::*;

    #[test]
    fn loads_network_json_and_evaluates_neuron_keyframes() {
        let mut g = DpcSvgGizmo::new();
        let net_json = include_str!("../../../web/assets/dpc-sequence2.network.json");
        g.load_config(net_json).unwrap();
        assert_eq!(g.sim_res.soma_spike_count, 2);
        assert_eq!(g.sim_res.plateau_count, 4);

        let kf_json = include_str!("../../../web/assets/dpc-neuron.keyframes.json");
        let kf = Keyframes::from_json(kf_json).unwrap();

        // Advance into Seg A plateau (~50 ms) and check evaluated Frame
        g.step(0.55);
        let st = g.state("neuron").unwrap();
        let frame = kf.eval(&st);
        assert_eq!(frame.scalar("seg-a-glow.opacity"), Some(0.72));
        assert_eq!(frame.scalar("seg-b-glow.opacity"), Some(0.0));
    }

    #[test]
    fn sequence_reverse_suppresses_soma_spikes() {
        let mut g = DpcSvgGizmo::new();
        let net_json = include_str!("../../../web/assets/dpc-sequence2.network.json");
        g.load_config(net_json).unwrap();
        assert_eq!(g.sim_res.soma_spike_count, 2);
        g.action("reverse");
        assert_eq!(g.sim_res.soma_spike_count, 0);
    }

    #[test]
    fn all_four_blog_scenarios_load_and_evaluate() {
        let scenarios: [(&str, &str, &str, usize, usize); 4] = [
            (
                include_str!("../../../web/assets/dpc-coincidence1.network.json"),
                include_str!("../../../web/assets/dpc-coincidence1-neuron.keyframes.json"),
                include_str!("../../../web/assets/dpc-coincidence1-timeline.keyframes.json"),
                0,
                2,
            ),
            (
                include_str!("../../../web/assets/dpc-coincidence2.network.json"),
                include_str!("../../../web/assets/dpc-coincidence2-neuron.keyframes.json"),
                include_str!("../../../web/assets/dpc-coincidence2-timeline.keyframes.json"),
                2,
                0,
            ),
            (
                include_str!("../../../web/assets/dpc-sequence1.network.json"),
                include_str!("../../../web/assets/dpc-sequence1-neuron.keyframes.json"),
                include_str!("../../../web/assets/dpc-sequence1-timeline.keyframes.json"),
                2,
                2,
            ),
            (
                include_str!("../../../web/assets/dpc-sequence2.network.json"),
                include_str!("../../../web/assets/dpc-neuron.keyframes.json"),
                include_str!("../../../web/assets/dpc-timeline.keyframes.json"),
                4,
                2,
            ),
        ];

        for (net_json, neuron_kf_json, tl_kf_json, exp_plateaus, exp_spikes) in scenarios {
            let mut g = DpcSvgGizmo::new();
            g.load_config(net_json).unwrap();
            assert_eq!(g.sim_res.plateau_count, exp_plateaus);
            assert_eq!(g.sim_res.soma_spike_count, exp_spikes);
            let nkf = Keyframes::from_json(neuron_kf_json).unwrap();
            let tkf = Keyframes::from_json(tl_kf_json).unwrap();
            let _ = nkf.eval(&g.state("neuron").unwrap());
            let _ = tkf.eval(&g.state("timeline").unwrap());
        }
    }
}

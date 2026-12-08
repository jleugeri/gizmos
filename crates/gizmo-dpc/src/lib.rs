mod sim;
mod svg_gizmo;

pub use svg_gizmo::DpcSvgGizmo;

#[cfg(feature = "gpu")]
pub use gpu_impl::DpcGizmo;

#[cfg(feature = "gpu")]
mod gpu_impl {
    use std::fmt::Write as _;

    use crate::sim::{
        DpcNetwork, DpcPreset, PulseKind, SimResult, SynSource, build_preset, simulate,
    };
    use bytemuck::{Pod, Zeroable};
    use gizmo_core::{
        ActionSpec, BasicInput, FullscreenPass, Gizmo, GizmoCapabilities, GpuContext, GpuOverlay,
        ParamSpec, ViewSpec,
    };

    const FRAG_WGSL: &str = include_str!("shader.wgsl");

    const SPLIT_X: f32 = 0.27;
    const PAD_TOP: f32 = 0.095;
    const PAD_BOTTOM: f32 = 0.115;
    const PAD_RIGHT: f32 = 0.048;
    const MAX_PULSES: usize = 1024;
    const MAX_LANES: usize = 16;

    #[repr(C)]
    #[derive(Clone, Copy, Pod, Zeroable)]
    struct DpcUniforms {
        t_range: [f32; 2],
        playhead_t: f32,
        split_x: f32,
        pad_top: f32,
        pad_bottom: f32,
        pad_right: f32,
        aspect: f32,
        lane_count: u32,
        pulse_count: u32,
        hover_lane: i32,
        _pad: u32,
    }

    const _: () = assert!(std::mem::size_of::<DpcUniforms>().is_multiple_of(16));

    #[repr(C)]
    #[derive(Clone, Copy, Default, Pod, Zeroable)]
    struct GpuPulse {
        t_start: f32,
        t_end: f32,
        lane: f32,
        kind: f32,
        color: [f32; 4],
    }

    const _: () = assert!(std::mem::size_of::<GpuPulse>() == 32);

    #[repr(C)]
    #[derive(Clone, Copy, Default, Pod, Zeroable)]
    struct GpuLane {
        color: [f32; 4],
        node_pos: [f32; 2],
        active_now: f32,
        lane_kind: f32,
    }

    const _: () = assert!(std::mem::size_of::<GpuLane>() == 32);

    pub struct DpcGizmo {
        pass: FullscreenPass<DpcUniforms>,
        pulse_buf: wgpu::Buffer,
        lane_buf: wgpu::Buffer,
        data_bg: wgpu::BindGroup,
        uniforms: DpcUniforms,

        preset: DpcPreset,
        plateau_ms: f32,
        psp_ms: f32,
        time_warp: f32,
        jitter_b_ms: f32,
        reversed: bool,
        /// Per-input drag offsets in ms (lets users drag individual input spike trains directly).
        input_offsets: Vec<f32>,

        net: DpcNetwork,
        sim_result: SimResult,
        gpu_pulses: Vec<GpuPulse>,
        gpu_lanes: Vec<GpuLane>,
        pulses_dirty: bool,

        t_min: f32,
        t_max: f32,
        playhead_t: f32,
        play_speed: f32,
        hover_lane: i32,
        drag_input: Option<(usize, f32, f32)>, // (input_idx, start_t_ms, start_offset_ms)
        scrubbing_playhead: bool,
        overlay: GpuOverlay,
    }

    impl DpcGizmo {
        fn lane_center_uv_y(lane: usize, lane_count: usize) -> f32 {
            let plot_h = 1.0 - PAD_TOP - PAD_BOTTOM;
            let y_top = 1.0 - PAD_TOP;
            let n = lane_count.max(1) as f32;
            y_top - ((lane as f32 + 0.5) / n) * plot_h
        }

        fn rebuild_sim(&mut self) {
            let mut net = build_preset(
                self.preset,
                self.plateau_ms,
                self.psp_ms,
                self.time_warp,
                self.jitter_b_ms,
                self.reversed,
            );
            if self.input_offsets.len() != net.inputs.len() {
                self.input_offsets.resize(net.inputs.len(), 0.0);
            }
            for (inp, &off) in net.inputs.iter_mut().zip(self.input_offsets.iter()) {
                inp.first_ms = (inp.first_ms + off).clamp(0.0, net.sim_duration_ms);
            }
            let result = simulate(&net);

            self.gpu_pulses.clear();
            for p in result.pulses.iter().take(MAX_PULSES) {
                self.gpu_pulses.push(GpuPulse {
                    t_start: p.t_start,
                    t_end: p.t_end,
                    lane: p.lane as f32,
                    kind: p.kind as u32 as f32,
                    color: [p.color[0], p.color[1], p.color[2], 1.0],
                });
            }

            self.net = net;
            self.sim_result = result;
            self.uniforms.lane_count = self.net.lane_count.min(MAX_LANES) as u32;
            self.uniforms.pulse_count = self.gpu_pulses.len() as u32;
            self.pulses_dirty = true;
            self.refresh_lane_states();
        }

        /// Evaluate live activation / gating / inhibition state of every compartment at `playhead_t`.
        fn refresh_lane_states(&mut self) {
            let n = self.net.lane_count.min(MAX_LANES);
            self.gpu_lanes.resize(MAX_LANES, GpuLane::default());
            for slot in self.gpu_lanes.iter_mut().take(n) {
                *slot = GpuLane::default();
            }

            let t = self.playhead_t;
            let mut lane_active = vec![false; n];
            let mut lane_inhibited = vec![false; n];
            for p in &self.sim_result.pulses {
                if p.lane < n && t >= p.t_start && t <= p.t_end {
                    match p.kind {
                        PulseKind::Inhibition => lane_inhibited[p.lane] = true,
                        _ => lane_active[p.lane] = true,
                    }
                }
            }

            for inp in &self.net.inputs {
                if inp.lane < n {
                    self.gpu_lanes[inp.lane] = GpuLane {
                        color: [inp.color[0], inp.color[1], inp.color[2], 1.0],
                        node_pos: [inp.schematic_x, Self::lane_center_uv_y(inp.lane, n)],
                        active_now: if lane_active[inp.lane] { 1.0 } else { 0.0 },
                        lane_kind: 0.0,
                    };
                }
            }

            // Determine which nodes are currently gated/primed by an active upstream child segment
            let mut node_primed = vec![false; self.net.nodes.len()];
            for node in &self.net.nodes {
                if let Some(parent_id) = node.parent
                    && node.lane < n
                    && lane_active[node.lane]
                {
                    node_primed[parent_id] = true;
                }
            }

            for (idx, node) in self.net.nodes.iter().enumerate() {
                if node.lane < n {
                    let state_val = if lane_inhibited[node.lane] {
                        -1.0
                    } else if lane_active[node.lane] {
                        1.0
                    } else if node_primed[idx] {
                        0.5
                    } else {
                        0.0
                    };
                    self.gpu_lanes[node.lane] = GpuLane {
                        color: [node.color[0], node.color[1], node.color[2], 1.0],
                        node_pos: [node.schematic_x, Self::lane_center_uv_y(node.lane, n)],
                        active_now: state_val,
                        lane_kind: if node.is_soma { 2.0 } else { 1.0 },
                    };
                }
            }
        }

        fn uv_x_to_time_ms(&self, norm_x: f32) -> f32 {
            let tl = SPLIT_X + 0.014;
            let tr = 1.0 - PAD_RIGHT;
            let frac = ((norm_x - tl) / (tr - tl).max(1e-4)).clamp(0.0, 1.0);
            self.t_min + frac * (self.t_max - self.t_min)
        }

        fn uv_y_to_lane(&self, norm_y: f32) -> Option<usize> {
            let y_top = 1.0 - PAD_TOP;
            let y_bot = PAD_BOTTOM;
            if norm_y < y_bot || norm_y > y_top {
                return None;
            }
            let frac = (y_top - norm_y) / (y_top - y_bot).max(1e-4);
            let idx = (frac * self.net.lane_count as f32).floor() as isize;
            if idx >= 0 && (idx as usize) < self.net.lane_count {
                Some(idx as usize)
            } else {
                None
            }
        }

        fn input_at_lane(&self, lane: usize) -> Option<usize> {
            self.net.inputs.iter().position(|inp| inp.lane == lane)
        }
    }

    /// Lightweight zero-dependency JSON field helpers for `load_config`.
    fn extract_json_str<'a>(json: &'a str, key: &str) -> Option<&'a str> {
        let needle = format!("\"{key}\"");
        let pos = json.find(&needle)?;
        let rest = &json[pos + needle.len()..];
        let colon = rest.find(':')?;
        let val = rest[colon + 1..].trim_start();
        let val = val.strip_prefix('"')?;
        let end = val.find('"')?;
        Some(&val[..end])
    }

    fn extract_json_f32(json: &str, key: &str) -> Option<f32> {
        let needle = format!("\"{key}\"");
        let pos = json.find(&needle)?;
        let rest = &json[pos + needle.len()..];
        let colon = rest.find(':')?;
        let val = rest[colon + 1..].trim_start();
        let end = val
            .find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+' | 'e' | 'E'))
            .unwrap_or(val.len());
        val[..end].parse::<f32>().ok()
    }

    impl DpcGizmo {
        pub fn new(gpu: &GpuContext) -> Self {
            let device = gpu.device();
            let aspect = gpu.width as f32 / gpu.height.max(1) as f32;

            let pulse_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("dpc-pulses"),
                size: (MAX_PULSES * std::mem::size_of::<GpuPulse>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let lane_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("dpc-lanes"),
                size: (MAX_LANES * std::mem::size_of::<GpuLane>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let data_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("dpc-data-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            });

            let data_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dpc-data-bg"),
                layout: &data_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: pulse_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: lane_buf.as_entire_binding(),
                    },
                ],
            });

            let uniforms = DpcUniforms {
                t_range: [0.0, 500.0],
                playhead_t: 0.0,
                split_x: SPLIT_X,
                pad_top: PAD_TOP,
                pad_bottom: PAD_BOTTOM,
                pad_right: PAD_RIGHT,
                aspect,
                lane_count: 1,
                pulse_count: 0,
                hover_lane: -1,
                _pad: 0,
            };

            let pass = FullscreenPass::with_extra_layout(
                gpu,
                "dpc",
                FRAG_WGSL,
                &uniforms,
                Some(&data_bgl),
            );

            let placeholder_net = build_preset(DpcPreset::Sequence2, 100.0, 3.0, 1.0, 0.0, false);
            let mut this = Self {
                pass,
                pulse_buf,
                lane_buf,
                data_bg,
                uniforms,
                preset: DpcPreset::Sequence2,
                plateau_ms: 100.0,
                psp_ms: 3.0,
                time_warp: 1.0,
                jitter_b_ms: 0.0,
                reversed: false,
                input_offsets: Vec::new(),
                net: placeholder_net,
                sim_result: SimResult::default(),
                gpu_pulses: Vec::with_capacity(256),
                gpu_lanes: vec![GpuLane::default(); MAX_LANES],
                pulses_dirty: true,
                t_min: 0.0,
                t_max: 500.0,
                playhead_t: 110.0,
                play_speed: 65.0, // ms of sim time per real second
                hover_lane: -1,
                drag_input: None,
                scrubbing_playhead: false,
                overlay: GpuOverlay::new(),
            };
            this.rebuild_sim();
            this
        }
    }

    impl DpcGizmo {
        fn handle_pointer(&mut self, norm_x: f32, norm_y: f32, pressed: bool) {
            let lane_opt = self.uv_y_to_lane(norm_y);
            self.hover_lane = if norm_x >= SPLIT_X {
                lane_opt.map(|l| l as i32).unwrap_or(-1)
            } else {
                -1
            };

            if !pressed {
                self.drag_input = None;
                self.scrubbing_playhead = false;
                return;
            }

            // Clicking inside left schematic restarts the playhead sweep from 0 ms
            if norm_x < SPLIT_X && self.drag_input.is_none() && !self.scrubbing_playhead {
                self.playhead_t = self.t_min;
                self.refresh_lane_states();
                return;
            }

            let t_ms = self.uv_x_to_time_ms(norm_x);

            if let Some((inp_idx, start_t, start_off)) = self.drag_input {
                let delta = t_ms - start_t;
                if inp_idx < self.input_offsets.len() {
                    self.input_offsets[inp_idx] = (start_off + delta).clamp(-200.0, 350.0);
                    self.rebuild_sim();
                }
                return;
            }

            if self.scrubbing_playhead {
                self.playhead_t = t_ms.clamp(self.t_min, self.t_max);
                self.refresh_lane_states();
                return;
            }

            // Start a new drag: on an input lane -> shift that input's spike train;
            // on a compartment lane or axis -> scrub the live playhead cursor!
            if let Some(lane) = lane_opt
                && let Some(inp_idx) = self.input_at_lane(lane)
            {
                let start_off = self.input_offsets.get(inp_idx).copied().unwrap_or(0.0);
                self.drag_input = Some((inp_idx, t_ms, start_off));
                return;
            }
            self.scrubbing_playhead = true;
            self.playhead_t = t_ms.clamp(self.t_min, self.t_max);
            self.refresh_lane_states();
        }

        fn handle_wheel(&mut self, norm_x: f32, _norm_y: f32, delta_y: f32) {
            if norm_x < SPLIT_X {
                return;
            }
            let anchor = self.uv_x_to_time_ms(norm_x);
            let factor = (1.0 + delta_y.clamp(-120.0, 120.0) * 0.0018).clamp(0.75, 1.35);
            let span = (self.t_max - self.t_min) * factor;
            let clamped_span = span.clamp(40.0, self.net.sim_duration_ms);
            let frac =
                ((anchor - self.t_min) / (self.t_max - self.t_min).max(1e-4)).clamp(0.0, 1.0);
            let mut new_min = anchor - frac * clamped_span;
            let mut new_max = new_min + clamped_span;
            if new_min < 0.0 {
                new_max -= new_min;
                new_min = 0.0;
            }
            if new_max > self.net.sim_duration_ms {
                new_min = (new_min - (new_max - self.net.sim_duration_ms)).max(0.0);
                new_max = self.net.sim_duration_ms;
            }
            self.t_min = new_min;
            self.t_max = new_max;
        }

        fn build_overlay_svg(&self, width: f32, height: f32) -> Option<String> {
            if width < 80.0 || height < 60.0 {
                return None;
            }
            let mut s = String::with_capacity(4096);
            let n = self.net.lane_count.max(1);
            let left_w = SPLIT_X * width;
            let tl_x0 = (SPLIT_X + 0.014) * width;
            let tl_x1 = (1.0 - PAD_RIGHT) * width;
            let tl_w = (tl_x1 - tl_x0).max(1.0);
            let y_top_px = PAD_TOP * height;
            let y_bot_px = (1.0 - PAD_BOTTOM) * height;
            let lane_y_px = |lane: usize| -> f32 {
                let uv_y = Self::lane_center_uv_y(lane, n);
                (1.0 - uv_y) * height
            };

            // 1. Left schematic header & wiring arrows (drawn behind labels)
            let _ = write!(
                s,
                r##"<text x="{:.1}" y="{:.1}" fill="#94a3b8" font-size="10.5" font-weight="600" letter-spacing="0.04em">ARBOR / CIRCUIT</text>"##,
                10.0, 14.5
            );
            let _ = write!(
                s,
                r##"<text x="{:.1}" y="{:.1}" fill="#94a3b8" font-size="10.5" font-weight="600" letter-spacing="0.04em">EVENT TIMELINE · DRAG INPUTS</text>"##,
                tl_x0, 14.5
            );

            // Dendritic gating edges (segment -> parent)
            for node in &self.net.nodes {
                if let Some(pid) = node.parent {
                    let pnode = &self.net.nodes[pid];
                    let x1 = node.schematic_x * left_w;
                    let y1 = lane_y_px(node.lane);
                    let x2 = pnode.schematic_x * left_w;
                    let y2 = lane_y_px(pnode.lane);
                    let active = self
                        .gpu_lanes
                        .get(node.lane)
                        .map(|l| l.active_now > 0.75)
                        .unwrap_or(false);
                    let stroke = if active { "#fbbf24" } else { "#475569" };
                    let sw = if active { 2.4 } else { 1.6 };
                    let _ = write!(
                        s,
                        r##"<line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="{stroke}" stroke-width="{sw}" stroke-dasharray="4 3"/>"##
                    );
                }
            }

            // Synaptic connections (input/node -> target node)
            for syn in &self.net.synapses {
                let (x1, y1) = match syn.source {
                    SynSource::Input(i) => {
                        let inp = &self.net.inputs[i];
                        (inp.schematic_x * left_w + 18.0, lane_y_px(inp.lane))
                    }
                    SynSource::Node(ni) => {
                        let src = &self.net.nodes[ni];
                        (src.schematic_x * left_w, lane_y_px(src.lane))
                    }
                };
                let tgt = &self.net.nodes[syn.target];
                let x2 = tgt.schematic_x * left_w - 22.0;
                let y2 = lane_y_px(tgt.lane);
                if syn.weight < 0.0 {
                    // Signed negative TickTockTokens inhibitory connection
                    let mx = (x1 + x2) * 0.5 + 16.0;
                    let my = (y1 + y2) * 0.5;
                    let _ = write!(
                        s,
                        r##"<path d="M{x1:.1},{y1:.1} Q{mx:.1},{my:.1} {x2:.1},{y2:.1}" fill="none" stroke="#f43f5e" stroke-width="1.6" stroke-dasharray="3 2"/>"##
                    );
                    let _ = write!(
                        s,
                        r##"<circle cx="{x2:.1}" cy="{y2:.1}" r="3.2" fill="#f43f5e"/>"##
                    );
                } else {
                    let _ = write!(
                        s,
                        r##"<line x1="{x1:.1}" y1="{y1:.1}" x2="{x2:.1}" y2="{y2:.1}" stroke="rgba(148,163,184,0.5)" stroke-width="1.2"/>"##
                    );
                }
            }

            // 2. Time gridlines + X-axis ticks on right timeline
            let span = (self.t_max - self.t_min).max(1.0);
            let raw_step = span / (tl_w / 85.0).max(3.0);
            let mag = 10.0f32.powf(raw_step.log10().floor());
            let norm = raw_step / mag;
            let step = (if norm <= 1.5 {
                1.0
            } else if norm <= 3.0 {
                2.0
            } else if norm <= 7.0 {
                5.0
            } else {
                10.0
            }) * mag;

            let first_tick = (self.t_min / step).ceil() * step;
            let mut tick = first_tick;
            let mut guard = 0;
            while tick <= self.t_max + step * 1e-4 && guard < 24 {
                let frac = (tick - self.t_min) / span;
                let px = tl_x0 + frac * tl_w;
                let _ = write!(
                    s,
                    r##"<line x1="{px:.1}" y1="{y_top_px:.1}" x2="{px:.1}" y2="{y_bot_px:.1}" class="gizmo-grid-line"/>"##
                );
                let _ = write!(
                    s,
                    r##"<text x="{px:.1}" y="{:.1}" text-anchor="middle" class="gizmo-tick-label">{:.0} ms</text>"##,
                    y_bot_px + 15.0,
                    tick
                );
                tick += step;
                guard += 1;
            }

            // 3. Compartment & input labels (both inside schematic nodes & along timeline left edge)
            for inp in &self.net.inputs {
                let y = lane_y_px(inp.lane);
                let sx = inp.schematic_x * left_w;
                let _ = write!(
                    s,
                    r##"<text x="{sx:.1}" y="{:.1}" text-anchor="middle" fill="#f8fafc" font-size="11" font-weight="600">{}</text>"##,
                    y + 4.0,
                    inp.label
                );
                let _ = write!(
                    s,
                    r##"<text x="{:.1}" y="{:.1}" text-anchor="start" class="gizmo-tick-label">{}</text>"##,
                    tl_x0 + 5.0,
                    y + 3.5,
                    inp.label
                );
            }

            for node in &self.net.nodes {
                let y = lane_y_px(node.lane);
                let sx = node.schematic_x * left_w;
                let _ = write!(
                    s,
                    r##"<text x="{sx:.1}" y="{:.1}" text-anchor="middle" fill="#f8fafc" font-size="10.5" font-weight="600">{}</text>"##,
                    y + 3.8,
                    node.label
                );
                let _ = write!(
                    s,
                    r##"<text x="{:.1}" y="{:.1}" text-anchor="start" class="gizmo-tick-label" font-weight="600">{}</text>"##,
                    tl_x0 + 5.0,
                    y + 3.5,
                    node.label
                );
            }

            // 4. Live playhead timestamp badge on the timeline top border (below header text)
            if self.playhead_t >= self.t_min && self.playhead_t <= self.t_max {
                let px = tl_x0 + ((self.playhead_t - self.t_min) / span) * tl_w;
                let badge_x = px.clamp(tl_x0 + 28.0, tl_x1 - 28.0);
                let badge_y = (y_top_px - 15.0).max(19.0);
                let _ = write!(
                    s,
                    r##"<rect x="{:.1}" y="{badge_y:.1}" width="54" height="15" rx="3" fill="rgba(37,99,235,0.88)"/><text x="{badge_x:.1}" y="{:.1}" text-anchor="middle" fill="#f8fafc" font-size="10" font-weight="600">{:.0} ms</text>"##,
                    badge_x - 27.0,
                    badge_y + 11.0,
                    self.playhead_t
                );
            }

            Some(s)
        }
    }

    impl DpcGizmo {
        /// Static capabilities (views, params, actions), available without a GPU context.
        pub fn capabilities() -> GizmoCapabilities {
            GizmoCapabilities {
                views: vec![ViewSpec::new("main", "Explorer", &["gpu"])],
                params: vec![
                    ParamSpec::choice(
                        "preset",
                        "Scenario",
                        &[
                            "Coincidence 1 (Point Neuron)",
                            "Coincidence 2 (Plateau Memory)",
                            "Sequence 1 (A → B)",
                            "Sequence 2 (A → B → C)",
                            "TTT Gating + Lateral Veto",
                        ],
                        3,
                    ),
                    ParamSpec::float("plateau_ms", "Plateau", 15.0, 220.0, 5.0, "ms", 100.0),
                    ParamSpec::float("psp_ms", "PSP", 1.0, 15.0, 0.5, "ms", 3.0),
                    ParamSpec::float("time_warp", "Time warp", 0.4, 2.0, 0.05, "", 1.0),
                    ParamSpec::float("jitter_b", "Shift B", -100.0, 100.0, 2.0, "ms", 0.0),
                ],
                actions: vec![
                    ActionSpec::new("reverse", "Reverse Order"),
                    ActionSpec::new("reset", "Reset"),
                ],
                readouts: Vec::new(),
            }
        }
    }

    impl Gizmo for DpcGizmo {
        fn capabilities_json(&self) -> Option<String> {
            Some(Self::capabilities().to_json())
        }

        fn set_ui_value(&mut self, name: &str, value: f32) {
            let mut changed = false;
            match name {
                "preset" => {
                    let next = DpcPreset::from_index(value.round().max(0.0) as u32);
                    if next != self.preset {
                        self.preset = next;
                        self.input_offsets.clear();
                        self.reversed = false;
                        self.t_min = 0.0;
                        self.t_max = 500.0;
                        changed = true;
                    }
                }
                "plateau_ms" => {
                    self.plateau_ms = value.clamp(5.0, 300.0);
                    changed = true;
                }
                "psp_ms" => {
                    self.psp_ms = value.clamp(0.5, 30.0);
                    changed = true;
                }
                "time_warp" => {
                    self.time_warp = value.clamp(0.25, 2.5);
                    changed = true;
                }
                "jitter_b" => {
                    self.jitter_b_ms = value.clamp(-140.0, 140.0);
                    changed = true;
                }
                "play_speed" => {
                    self.play_speed = value.clamp(0.0, 300.0);
                }
                "reversed" => {
                    self.reversed = value >= 0.5;
                    changed = true;
                }
                _ => {}
            }
            if changed {
                self.rebuild_sim();
            }
        }

        fn load_config(&mut self, json: &str) -> Result<(), String> {
            if let Some(p) = extract_json_str(json, "preset").and_then(DpcPreset::from_name) {
                self.preset = p;
                self.input_offsets.clear();
            }
            if let Some(v) = extract_json_f32(json, "plateau_ms")
                .or_else(|| extract_json_f32(json, "PlateauDuration"))
            {
                self.plateau_ms = v.clamp(5.0, 300.0);
            }
            if let Some(v) =
                extract_json_f32(json, "psp_ms").or_else(|| extract_json_f32(json, "PSPDuration"))
            {
                self.psp_ms = v.clamp(0.5, 30.0);
            }
            if let Some(v) = extract_json_f32(json, "time_warp") {
                self.time_warp = v.clamp(0.25, 2.5);
            }
            if let Some(v) = extract_json_f32(json, "jitter_b") {
                self.jitter_b_ms = v.clamp(-140.0, 140.0);
            }
            if let Some(v) = extract_json_f32(json, "SimulationDuration") {
                self.t_min = 0.0;
                self.t_max = v.clamp(50.0, 2000.0);
            }
            self.rebuild_sim();
            Ok(())
        }

        fn action(&mut self, name: &str) {
            match name {
                "reset" => {
                    self.input_offsets.clear();
                    self.reversed = false;
                    self.t_min = 0.0;
                    self.t_max = self.net.sim_duration_ms;
                    self.playhead_t = 0.0;
                    self.rebuild_sim();
                }
                "reverse" => {
                    self.reversed = !self.reversed;
                    self.rebuild_sim();
                }
                _ => {}
            }
        }

        fn view_input(&mut self, _view_id: &str, input_json: &str) {
            match BasicInput::parse(input_json) {
                Some(BasicInput::Pointer { nx, ny, pressed }) => {
                    self.handle_pointer(nx, ny, pressed)
                }
                Some(BasicInput::Wheel { nx, ny, delta_y }) => self.handle_wheel(nx, ny, delta_y),
                Some(BasicInput::Resize { width, height }) => {
                    self.overlay.set_viewport(width, height)
                }
                None => {}
            }
        }

        fn poll_view(&mut self, _view_id: &str, force: bool) -> Option<String> {
            let (w, h) = self.overlay.viewport();
            let svg = self.build_overlay_svg(w, h);
            self.overlay.poll(None, svg, force)
        }

        fn resize_view_gpu(&mut self, _view_id: &str, _gpu: &GpuContext, width: u32, height: u32) {
            self.uniforms.aspect = width as f32 / height.max(1) as f32;
        }

        fn step(&mut self, dt: f32) {
            if dt > 0.0 && !self.scrubbing_playhead && self.drag_input.is_none() {
                self.playhead_t += dt * self.play_speed;
                if self.playhead_t > self.t_max || self.playhead_t < self.t_min {
                    self.playhead_t = self.t_min;
                }
            }
            self.refresh_lane_states();
        }

        fn render_view_gpu(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {
            if self.pulses_dirty {
                if !self.gpu_pulses.is_empty() {
                    gpu.queue().write_buffer(
                        &self.pulse_buf,
                        0,
                        bytemuck::cast_slice(&self.gpu_pulses),
                    );
                }
                self.pulses_dirty = false;
            }
            gpu.queue()
                .write_buffer(&self.lane_buf, 0, bytemuck::cast_slice(&self.gpu_lanes));

            self.uniforms.t_range = [self.t_min, self.t_max];
            self.uniforms.playhead_t = self.playhead_t;
            self.uniforms.hover_lane = self.hover_lane;
            self.pass.write_uniforms(gpu, &self.uniforms);

            let mut encoder =
                gpu.device()
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("dpc-encoder"),
                    });
            self.pass
                .draw_with_bind_group(&mut encoder, view, Some(&self.data_bg));
            gpu.queue().submit(std::iter::once(encoder.finish()));
        }
    }
}

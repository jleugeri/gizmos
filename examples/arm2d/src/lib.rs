mod physics;

use std::collections::VecDeque;

use gizmo_core::{
    ActionSpec, BasicInput, Gizmo, GizmoCapabilities, GpuContext, GpuOverlay, ParamSpec,
    ViewBounds, ViewSpec, create_storage_buffer,
};
use gizmo_keyframes::{KeyframeView, State};
use gizmo_plot::{InstancedPlotPass, PlotMode, PlotPoint};
use physics::Arm2dSim;

const HISTORY_CAP: usize = 420; // > 6.0 s at fixed 60 Hz sampling (display-rate independent)
const WINDOW_SECS: f32 = 6.0;
const SAMPLE_INTERVAL_S: f32 = 1.0 / 60.0;
// 4 curves (sp1, sp2, q1, q2) * HISTORY_CAP segments * 2 endpoints per segment
const MAX_POINTS: usize = 4 * HISTORY_CAP * 2;

#[derive(Clone, Copy)]
struct Sample {
    t: f32,
    q1_deg: f32,
    q2_deg: f32,
    sp1_deg: f32,
    sp2_deg: f32,
}

pub struct Arm2dGizmo {
    sim: Arm2dSim,
    history: VecDeque<Sample>,
    last_sample_t: f32,
    plot_pass: InstancedPlotPass,
    seg_buf: wgpu::Buffer,
    seg_bg: wgpu::BindGroup,
    cpu_points: Vec<PlotPoint>,
    bounds: ViewBounds,
    arm_view: KeyframeView,
    plot_overlay: GpuOverlay,
}

impl Arm2dGizmo {
    fn current_sample(&self) -> Sample {
        Sample {
            t: self.sim.time_s,
            q1_deg: self.sim.q1.to_degrees(),
            q2_deg: self.sim.q2.to_degrees(),
            sp1_deg: self.sim.pid1.setpoint_rad.to_degrees(),
            sp2_deg: self.sim.pid2.setpoint_rad.to_degrees(),
        }
    }

    fn push_sample(&mut self, force: bool) {
        if !force && self.sim.time_s - self.last_sample_t < SAMPLE_INTERVAL_S {
            return;
        }
        self.last_sample_t = self.sim.time_s;
        let cutoff = self.sim.time_s - WINDOW_SECS - 0.15;
        while self.history.len() > 2 && self.history.front().is_some_and(|s| s.t < cutoff) {
            self.history.pop_front();
        }
        while self.history.len() >= HISTORY_CAP {
            self.history.pop_front();
        }
        self.history.push_back(self.current_sample());
    }

    fn rebuild_segments(&mut self) -> u32 {
        self.cpu_points.clear();
        if self.history.is_empty() {
            return 0;
        }
        let t_now = self.sim.time_s;
        let live = self.current_sample();
        let append_live = self
            .history
            .back()
            .is_some_and(|last| live.t - last.t > 1e-4);

        // Draw setpoint reference lines first (thinner), then live joint trajectories on top
        let mut push_curve = |extract: fn(&Sample) -> f32, color_val: f32, width_mul: f32| {
            let n = self.history.len();
            for i in 1..n {
                let a = self.history[i - 1];
                let b = self.history[i];
                let xa = a.t - t_now;
                let xb = b.t - t_now;
                if xb < -WINDOW_SECS - 0.2 {
                    continue;
                }
                self.cpu_points.push(PlotPoint {
                    x: xa,
                    y: extract(&a),
                    value: color_val,
                    size: width_mul,
                });
                self.cpu_points.push(PlotPoint {
                    x: xb,
                    y: extract(&b),
                    value: color_val,
                    size: width_mul,
                });
            }
            if append_live && let Some(&last) = self.history.back() {
                self.cpu_points.push(PlotPoint {
                    x: last.t - t_now,
                    y: extract(&last),
                    value: color_val,
                    size: width_mul,
                });
                self.cpu_points.push(PlotPoint {
                    x: 0.0,
                    y: extract(&live),
                    value: color_val,
                    size: width_mul,
                });
            }
        };

        // Colormap values tuned to visually distinguish Joint 1 (cyan) vs Joint 2 (amber/violet)
        push_curve(|s| s.sp1_deg, 0.20, 0.55);
        push_curve(|s| s.sp2_deg, 0.85, 0.55);
        push_curve(|s| s.q1_deg, 0.30, 1.35);
        push_curve(|s| s.q2_deg, 0.72, 1.35);

        (self.cpu_points.len() / 2) as u32
    }
}

impl Arm2dGizmo {
    pub fn new(gpu: &GpuContext) -> Self {
        let initial = vec![PlotPoint::default(); MAX_POINTS];
        let seg_buf =
            create_storage_buffer(gpu, "arm2d-segments", &initial, wgpu::BufferUsages::empty());
        let plot_pass = InstancedPlotPass::new(gpu, "arm2d-plot", PlotMode::Segments);
        let seg_bg = plot_pass.create_points_bind_group(gpu, "arm2d-seg-bg", &seg_buf);

        let mut this = Self {
            sim: Arm2dSim::new(),
            history: VecDeque::with_capacity(HISTORY_CAP + 4),
            last_sample_t: -1.0,
            plot_pass,
            seg_buf,
            seg_bg,
            cpu_points: Vec::with_capacity(MAX_POINTS),
            bounds: ViewBounds::new(-WINDOW_SECS, 0.0, -180.0, 180.0),
            arm_view: KeyframeView::new(),
            plot_overlay: GpuOverlay::new(),
        };
        this.push_sample(true);
        this
    }
}

impl Arm2dGizmo {
    /// Static capabilities (views, params, actions), available without a GPU context.
    pub fn capabilities() -> GizmoCapabilities {
        GizmoCapabilities {
            views: vec![
                ViewSpec::new("arm", "Arm", &["svg"]),
                ViewSpec::new("plot", "Plot", &["gpu"]),
            ],
            params: vec![
                ParamSpec::float("sp1", "Setpoint 1", -170.0, 170.0, 1.0, "°", 35.0),
                ParamSpec::float("kp1", "Kp1", 0.0, 80.0, 1.0, "", 28.0),
                ParamSpec::float("ki1", "Ki1", 0.0, 30.0, 0.5, "", 12.0),
                ParamSpec::float("kd1", "Kd1", 0.0, 20.0, 0.5, "", 7.0),
                ParamSpec::float("sp2", "Setpoint 2", -160.0, 160.0, 1.0, "°", 45.0),
                ParamSpec::float("kp2", "Kp2", 0.0, 60.0, 1.0, "", 18.0),
                ParamSpec::float("ki2", "Ki2", 0.0, 25.0, 0.5, "", 8.0),
                ParamSpec::float("kd2", "Kd2", 0.0, 15.0, 0.5, "", 4.5),
                ParamSpec::boolean("gravity", "Gravity", true),
            ],
            actions: vec![
                ActionSpec::new("disturb", "Disturb"),
                ActionSpec::new("reset", "Reset"),
            ],
            readouts: Vec::new(),
        }
    }
}

impl Gizmo for Arm2dGizmo {
    fn capabilities_json(&self) -> Option<String> {
        Some(Self::capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        match name {
            "sp1" => self.sim.pid1.setpoint_rad = value.clamp(-180.0, 180.0).to_radians(),
            "kp1" => self.sim.pid1.kp = value.clamp(0.0, 120.0),
            "ki1" => self.sim.pid1.ki = value.clamp(0.0, 60.0),
            "kd1" => self.sim.pid1.kd = value.clamp(0.0, 30.0),
            "sp2" => self.sim.pid2.setpoint_rad = value.clamp(-180.0, 180.0).to_radians(),
            "kp2" => self.sim.pid2.kp = value.clamp(0.0, 120.0),
            "ki2" => self.sim.pid2.ki = value.clamp(0.0, 60.0),
            "kd2" => self.sim.pid2.kd = value.clamp(0.0, 30.0),
            "gravity" => self.sim.gravity_enabled = value >= 0.5,
            _ => {}
        }
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        match name {
            "sp1" => Some(
                self.sim
                    .pid1
                    .setpoint_rad
                    .to_degrees()
                    .clamp(-170.0, 170.0)
                    .round(),
            ),
            "sp2" => Some(
                self.sim
                    .pid2
                    .setpoint_rad
                    .to_degrees()
                    .clamp(-160.0, 160.0)
                    .round(),
            ),
            _ => None,
        }
    }

    fn action(&mut self, name: &str) {
        match name {
            "reset" => {
                self.sim.reset_pose();
                self.history.clear();
                self.last_sample_t = -1.0;
                self.push_sample(true);
            }
            "disturb" => {
                self.sim.apply_disturbance();
            }
            _ => {}
        }
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if view_id == "arm" {
            self.arm_view.configure(config)
        } else {
            Ok(None)
        }
    }

    fn view_input(&mut self, view_id: &str, input_json: &str) {
        if view_id == "arm"
            && let Some(BasicInput::Pointer {
                nx,
                ny,
                pressed: true,
            }) = BasicInput::parse(input_json)
        {
            // Map normalized panel coordinates [0,1]^2 (y=0 bottom, y=1 top) into arm workspace
            // SVG viewBox is 400x400 centered at (200,200) with 100 px = 1.0 m.
            let x_m = (nx - 0.5) * 4.0;
            let y_m = (ny - 0.5) * 4.0;
            let (q1, q2) = self.sim.solve_ik(x_m, y_m);
            self.sim.pid1.setpoint_rad = q1;
            self.sim.pid2.setpoint_rad = q2;
        }
    }

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        match view_id {
            "arm" => {
                let effort1 =
                    (self.sim.pid1.last_torque.abs() / self.sim.params.tau_max).clamp(0.0, 1.0);
                let effort2 =
                    (self.sim.pid2.last_torque.abs() / self.sim.params.tau_max).clamp(0.0, 1.0);
                let mut st = State::new();
                st.set("shoulder", self.sim.q1.to_degrees())
                    .set("elbow", self.sim.q2.to_degrees())
                    .set("target_shoulder", self.sim.pid1.setpoint_rad.to_degrees())
                    .set("target_elbow", self.sim.pid2.setpoint_rad.to_degrees())
                    .between("effort1", "idle", "peak", effort1)
                    .between("effort2", "idle", "peak", effort2);
                self.arm_view.poll(&st, force)
            }
            "plot" | "main" => self.plot_overlay.poll(Some(self.bounds), None, force),
            _ => None,
        }
    }

    fn step(&mut self, dt: f32) {
        if dt > 0.0 {
            self.sim.step(dt);
            self.push_sample(false);
        }
    }

    fn render_view_gpu(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {
        let seg_count = self.rebuild_segments();
        if !self.cpu_points.is_empty() {
            gpu.queue()
                .write_buffer(&self.seg_buf, 0, bytemuck::cast_slice(&self.cpu_points));
        }

        self.plot_pass.update_uniforms(gpu, self.bounds, 1.8, 0.92);

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("arm2d-encoder"),
            });

        let bg = wgpu::Color {
            r: 0.043,
            g: 0.063,
            b: 0.106,
            a: 1.0,
        };
        self.plot_pass
            .draw(&mut encoder, view, &self.seg_bg, seg_count, Some(bg));
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }
}

// The gizmo package (docs/packages.md): its views, a demo instance, and the engine, which runs on
// a WebGPU canvas.

/// `arm2d`: Robot arm.
pub fn package() -> gizmo_package::Package {
    use gizmo_components::{NavBar, SvgView, gpu};
    gizmo_package::Package::new("arm2d", "Robot arm", env!("CARGO_PKG_VERSION"))
        .component(
            SvgView::new("arm")
                .label("Arm")
                .prop("aspect_ratio", "1 / 1"),
        )
        .view(
            gpu("plot")
                .prop("aspect_ratio", "4 / 3")
                .prop("xLabel", "t")
                .prop("xUnit", "s")
                .prop("yLabel", "θ (deg)"),
        )
        .component(NavBar::new("nav"))
        .with_example("demo", "Example", demo())
        .gpu_engine(
            |_| Ok(Arm2dGizmo::capabilities()),
            |_, gpu| Ok(Box::new(Arm2dGizmo::new(gpu))),
        )
}

/// The instance `gizmo new` starts from.
fn demo() -> serde_json::Value {
    #[allow(unused_mut)]
    let mut doc = serde_json::json!({
        "caption": "A two-segment robot arm under PID control. Left: the arm (SVG, Rust-evaluated keyframes); right: a live WebGPU plot of θ₁/θ₂ against their setpoints. Click or drag inside the arm workspace to move the target via inverse kinematics, or zero Kᵢ to watch gravity sag.",
        "layout": {
            "columns": "1fr 1fr"
        }
    });
    doc["views"]["arm"] = serde_json::json!({
        "svg": include_str!("../assets/arm.svg"),
        "keyframes": serde_json::from_str::<serde_json::Value>(include_str!("../assets/arm.keyframes.json"))
            .expect("keyframes JSON"),
    });
    doc
}

/// This crate's packages: the one above.
pub fn packages() -> gizmo_package::Packages {
    let mut ps = gizmo_package::Packages::new();
    ps.add(package());
    ps
}

gizmo_package::export!(packages);

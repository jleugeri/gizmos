use bytemuck::{Pod, Zeroable};
use gizmo_core::{
    ActionSpec, BasicInput, ComputePass, Gizmo, GizmoCapabilities, GpuContext, GpuOverlay,
    ParamSpec, ViewBounds, ViewSpec, create_storage_buffer, create_uniform_buffer, workgroups_for,
};
use gizmo_plot::{InstancedPlotPass, PlotMode, PlotPoint};

const SIM_WGSL: &str = include_str!("sim.wgsl");
const PARTICLE_COUNT: u32 = 50_000;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SimUniforms {
    count: u32,
    system: u32,
    dt: f32,
    time: f32,
    param_a: f32,
    param_b: f32,
    _pad: [f32; 2],
}

const _: () = assert!(std::mem::size_of::<SimUniforms>().is_multiple_of(16));

pub struct ScatterGizmo {
    sim_pass: ComputePass,
    sim_uniform_buf: wgpu::Buffer,
    sim_bg: wgpu::BindGroup,
    state_buf: wgpu::Buffer,
    plot_pass: InstancedPlotPass,
    plot_points_bg: wgpu::BindGroup,
    uniforms: SimUniforms,
    bounds: ViewBounds,
    base_bounds: ViewBounds,
    speed: f32,
    point_size: f32,
    alpha: f32,
    drag_last: Option<(f32, f32)>,
    pending_reseed: bool,
    overlay: GpuOverlay,
}

/// Deterministic fast hash in `[0, 1]` for reproducible particle seeding without pulling in `rand`.
fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x as f32) / (u32::MAX as f32)
}

impl ScatterGizmo {
    fn default_bounds_for(system: u32) -> ViewBounds {
        match system {
            0 => ViewBounds::new(-28.0, 28.0, 0.0, 54.0), // Lorenz (x, z)
            1 => ViewBounds::new(-2.4, 2.4, -2.0, 2.0),   // Duffing (x, dx/dt)
            _ => ViewBounds::new(-4.5, 4.5, -6.5, 6.5),   // Van der Pol (x, dx/dt)
        }
    }

    fn seed_states(system: u32) -> Vec<[f32; 4]> {
        let mut out = Vec::with_capacity(PARTICLE_COUNT as usize);
        for i in 0..PARTICLE_COUNT {
            let r1 = hash01(i.wrapping_mul(3).wrapping_add(1)) * 2.0 - 1.0;
            let r2 = hash01(i.wrapping_mul(3).wrapping_add(2)) * 2.0 - 1.0;
            let r3 = hash01(i.wrapping_mul(3).wrapping_add(3)) * 2.0 - 1.0;
            let s = match system {
                0 => [r1 * 18.0, r2 * 22.0, 25.0 + r3 * 18.0, 0.0],
                1 => [r1 * 1.9, r2 * 1.5, 0.0, 0.0],
                _ => [r1 * 3.4, r2 * 4.5, 0.0, 0.0],
            };
            out.push(s);
        }
        out
    }

    fn seed_points(states: &[[f32; 4]], system: u32) -> Vec<PlotPoint> {
        states
            .iter()
            .map(|s| match system {
                0 => PlotPoint {
                    x: s[0],
                    y: s[2],
                    value: 0.5,
                    size: 1.0,
                },
                _ => PlotPoint {
                    x: s[0],
                    y: s[1],
                    value: 0.5,
                    size: 1.0,
                },
            })
            .collect()
    }
}

impl ScatterGizmo {
    pub fn new(gpu: &GpuContext) -> Self {
        let system = 0u32;
        let base_bounds = Self::default_bounds_for(system);
        let initial_states = Self::seed_states(system);
        let initial_points = Self::seed_points(&initial_states, system);

        let state_buf = create_storage_buffer(
            gpu,
            "scatter-states",
            &initial_states,
            wgpu::BufferUsages::empty(),
        );
        let plot_buf = create_storage_buffer(
            gpu,
            "scatter-plot-points",
            &initial_points,
            wgpu::BufferUsages::empty(),
        );

        let uniforms = SimUniforms {
            count: PARTICLE_COUNT,
            system,
            dt: 0.016,
            time: 0.0,
            param_a: 28.0,
            param_b: 10.0,
            _pad: [0.0; 2],
        };
        let sim_uniform_buf = create_uniform_buffer(gpu, "scatter-sim-uniforms", &uniforms);

        let device = gpu.device();
        let sim_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scatter-sim-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let sim_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scatter-sim-bg"),
            layout: &sim_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: sim_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: state_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: plot_buf.as_entire_binding(),
                },
            ],
        });

        let sim_pass = ComputePass::new(gpu, "scatter-sim", SIM_WGSL, "cs_main", &[Some(&sim_bgl)]);
        let plot_pass = InstancedPlotPass::new(gpu, "scatter-plot", PlotMode::Scatter);
        let plot_points_bg =
            plot_pass.create_points_bind_group(gpu, "scatter-points-bg", &plot_buf);

        Self {
            sim_pass,
            sim_uniform_buf,
            sim_bg,
            state_buf,
            plot_pass,
            plot_points_bg,
            uniforms,
            bounds: base_bounds,
            base_bounds,
            speed: 1.0,
            point_size: 1.5,
            alpha: 0.42,
            drag_last: None,
            pending_reseed: false,
            overlay: GpuOverlay::new(),
        }
    }
}

impl ScatterGizmo {
    /// Static capabilities (views, params, actions), available without a GPU context.
    pub fn capabilities() -> GizmoCapabilities {
        GizmoCapabilities {
            views: vec![ViewSpec::new("main", "Phase space", &["gpu"])],
            params: vec![
                ParamSpec::choice(
                    "system",
                    "System",
                    &[
                        "Lorenz Attractor",
                        "Driven Duffing Phase Space",
                        "Van der Pol Limit Cycle",
                    ],
                    0,
                ),
                ParamSpec::float("param_a", "Control ρ / γ / μ", 4.0, 45.0, 0.5, "", 28.0),
                ParamSpec::float("speed", "Speed", 0.0, 2.5, 0.05, "", 1.0),
                ParamSpec::float("point_size", "Point px", 0.75, 4.0, 0.25, "", 1.5),
            ],
            actions: vec![ActionSpec::new("reset", "Reset")],
            readouts: Vec::new(),
        }
    }
}

impl Gizmo for ScatterGizmo {
    fn capabilities_json(&self) -> Option<String> {
        Some(Self::capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        match name {
            "system" => {
                let sys = (value.round().clamp(0.0, 2.0)) as u32;
                if sys != self.uniforms.system {
                    self.uniforms.system = sys;
                    self.base_bounds = Self::default_bounds_for(sys);
                    self.bounds = self.base_bounds;
                    self.uniforms.time = 0.0;
                    self.pending_reseed = true;
                }
            }
            "param_a" => self.uniforms.param_a = value.clamp(0.0, 60.0),
            "param_b" => self.uniforms.param_b = value.clamp(1.0, 30.0),
            "speed" => self.speed = value.clamp(0.0, 3.0),
            "point_size" => self.point_size = value.clamp(0.75, 5.0),
            "alpha" => self.alpha = value.clamp(0.05, 1.0),
            _ => {}
        }
    }

    fn action(&mut self, name: &str) {
        if name == "reset" {
            self.bounds = self.base_bounds;
            self.uniforms.time = 0.0;
            self.pending_reseed = true;
        }
    }

    fn view_input(&mut self, _view_id: &str, input_json: &str) {
        match BasicInput::parse(input_json) {
            Some(BasicInput::Pointer { nx, ny, pressed }) => {
                if pressed {
                    if let Some((lx, ly)) = self.drag_last {
                        self.bounds.pan_norm(nx - lx, ny - ly);
                    }
                    self.drag_last = Some((nx, ny));
                } else {
                    self.drag_last = None;
                }
            }
            Some(BasicInput::Wheel { nx, ny, delta_y }) => {
                let factor = (1.0 + delta_y.clamp(-120.0, 120.0) * 0.0018).clamp(0.75, 1.35);
                let ratio = self.base_bounds.height() / (self.bounds.height() * factor);
                if (0.2..=40.0).contains(&ratio) {
                    self.bounds.zoom_at(nx, ny, factor);
                }
            }
            _ => {}
        }
    }

    fn poll_view(&mut self, _view_id: &str, force: bool) -> Option<String> {
        self.overlay.poll(Some(self.bounds), None, force)
    }

    fn step_gpu(&mut self, gpu: &GpuContext, dt: f32) {
        if self.pending_reseed {
            let states = Self::seed_states(self.uniforms.system);
            gpu.queue()
                .write_buffer(&self.state_buf, 0, bytemuck::cast_slice(&states));
            self.pending_reseed = false;
        }

        let sim_dt = dt * self.speed;
        self.uniforms.dt = sim_dt;
        self.uniforms.time += sim_dt;
        gpu.queue()
            .write_buffer(&self.sim_uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scatter-sim-encoder"),
            });
        let wg = [workgroups_for(PARTICLE_COUNT, 256), 1, 1];
        self.sim_pass
            .dispatch(&mut encoder, "scatter-sim-pass", &[&self.sim_bg], wg);
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }

    fn render_view_gpu(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {
        self.plot_pass
            .update_uniforms(gpu, self.bounds, self.point_size, self.alpha);

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scatter-render-encoder"),
            });
        let bg = wgpu::Color {
            r: 0.04,
            g: 0.06,
            b: 0.10,
            a: 1.0,
        };
        self.plot_pass.draw(
            &mut encoder,
            view,
            &self.plot_points_bg,
            PARTICLE_COUNT,
            Some(bg),
        );
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }
}

// The gizmo package (docs/packages.md): its views, a demo instance, and the engine, which runs on
// a WebGPU canvas.

/// `scatter`: Phase-space scatter.
pub fn package() -> gizmo_package::Package {
    use gizmo_components::{NavBar, gpu};
    gizmo_package::Package::new("scatter", "Phase-space scatter", env!("CARGO_PKG_VERSION"))
        .view(
            gpu("main")
                .prop("aspect_ratio", "16 / 10")
                .prop("xLabel", "x")
                .prop("yLabel", "z / ẋ")
                .prop("zoom", true),
        )
        .component(NavBar::new("nav"))
        .with_example("demo", "Example", demo())
        .gpu_engine(
            |_| Ok(ScatterGizmo::capabilities()),
            |_, gpu| Ok(Box::new(ScatterGizmo::new(gpu))),
        )
}

/// The instance `gizmo new` starts from.
fn demo() -> serde_json::Value {
    #[allow(unused_mut)]
    let mut doc = serde_json::json!({
        "caption": "50,000 trajectories of a dynamical system integrated via RK2 in WGSL and drawn straight from GPU storage buffers with anti-aliased SDF instancing. Drag to pan, scroll to zoom."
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

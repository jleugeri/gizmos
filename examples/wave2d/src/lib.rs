use bytemuck::{Pod, Zeroable};
use gizmo_core::{
    ActionSpec, BasicInput, ComputePass, DoubleBuffer, FullscreenPass, Gizmo, GizmoCapabilities,
    GpuContext, GpuOverlay, ParamSpec, ViewBounds, ViewSpec, create_uniform_buffer, workgroups_for,
};

const STEP_WGSL: &str = include_str!("step.wgsl");
const RENDER_WGSL: &str = include_str!("render.wgsl");

const GRID_W: u32 = 256;
const GRID_H: u32 = 160;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StepUniforms {
    grid: [u32; 2],
    c_sq_dt_sq: f32,
    damping: f32,
    pointer: [f32; 2],
    pointer_strength: f32,
    brush_radius: f32,
    absorbing: u32,
    _pad: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<StepUniforms>().is_multiple_of(16));

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RenderUniforms {
    grid: [u32; 2],
    gain: f32,
    _pad: f32,
}

const _: () = assert!(std::mem::size_of::<RenderUniforms>().is_multiple_of(16));

pub struct Wave2dGizmo {
    field: DoubleBuffer<[f32; 2]>,
    step_pass: ComputePass,
    step_uniform_buf: wgpu::Buffer,
    step_bind_groups: [wgpu::BindGroup; 2],
    render_pass: FullscreenPass<RenderUniforms>,
    render_bind_groups: [wgpu::BindGroup; 2],
    step_uniforms: StepUniforms,
    render_uniforms: RenderUniforms,
    speed: f32,
    damping: f32,
    pointer_down: bool,
    pending_reset: bool,
    pending_pulse: bool,
    overlay: GpuOverlay,
}

impl Wave2dGizmo {
    fn initial_field() -> Vec<[f32; 2]> {
        let mut data = vec![[0.0f32; 2]; (GRID_W * GRID_H) as usize];
        // Seed two off-center Gaussian droplets so interference patterns appear immediately.
        let drops = [(0.36f32, 0.52f32, 1.4f32), (0.64f32, 0.48f32, -1.4f32)];
        let r2_inv = 1.0 / (7.5f32 * 7.5f32);
        for y in 0..GRID_H {
            for x in 0..GRID_W {
                let mut v = 0.0f32;
                for &(cx, cy, amp) in &drops {
                    let dx = x as f32 - cx * (GRID_W - 1) as f32;
                    let dy = y as f32 - cy * (GRID_H - 1) as f32;
                    let d2 = (dx * dx + dy * dy) * r2_inv;
                    if d2 < 9.0 {
                        v += amp * (-d2).exp();
                    }
                }
                let idx = (y * GRID_W + x) as usize;
                data[idx] = [v, v];
            }
        }
        data
    }
}

impl Wave2dGizmo {
    pub fn new(gpu: &GpuContext) -> Self {
        let initial = Self::initial_field();
        let field = DoubleBuffer::new(gpu, "wave2d-field", &initial);

        let speed = 1.0f32;
        let damping = 0.012f32;
        let step_uniforms = StepUniforms {
            grid: [GRID_W, GRID_H],
            c_sq_dt_sq: (0.45 * speed * speed).min(0.45),
            damping,
            pointer: [0.5, 0.5],
            pointer_strength: 0.0,
            brush_radius: 5.5,
            absorbing: 1,
            _pad: [0; 3],
        };
        let step_uniform_buf = create_uniform_buffer(gpu, "wave2d-step-uniforms", &step_uniforms);

        let device = gpu.device();
        let step_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave2d-step-bgl"),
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
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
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

        let make_step_bg = |label: &str, src: &wgpu::Buffer, dst: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &step_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: step_uniform_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: src.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: dst.as_entire_binding(),
                    },
                ],
            })
        };

        let step_bind_groups = [
            make_step_bg("wave2d-step-ab", field.buffer_a(), field.buffer_b()),
            make_step_bg("wave2d-step-ba", field.buffer_b(), field.buffer_a()),
        ];

        let step_pass =
            ComputePass::new(gpu, "wave2d-step", STEP_WGSL, "cs_main", &[Some(&step_bgl)]);

        let render_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave2d-render-field-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let make_render_bg = |label: &str, buf: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &render_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            })
        };

        let render_bind_groups = [
            make_render_bg("wave2d-render-a", field.buffer_a()),
            make_render_bg("wave2d-render-b", field.buffer_b()),
        ];

        let render_uniforms = RenderUniforms {
            grid: [GRID_W, GRID_H],
            gain: 1.8,
            _pad: 0.0,
        };
        let render_pass = FullscreenPass::with_extra_layout(
            gpu,
            "wave2d-render",
            RENDER_WGSL,
            &render_uniforms,
            Some(&render_bgl),
        );

        Self {
            field,
            step_pass,
            step_uniform_buf,
            step_bind_groups,
            render_pass,
            render_bind_groups,
            step_uniforms,
            render_uniforms,
            speed,
            damping,
            pointer_down: false,
            pending_reset: false,
            pending_pulse: false,
            overlay: GpuOverlay::new(),
        }
    }
}

impl Wave2dGizmo {
    /// Static capabilities (views, params, actions), available without a GPU context.
    pub fn capabilities() -> GizmoCapabilities {
        GizmoCapabilities {
            views: vec![ViewSpec::new("main", "Field", &["gpu"])],
            params: vec![
                ParamSpec::float("c", "Wave speed c", 0.2, 1.5, 0.05, "", 1.0),
                ParamSpec::float("damping", "Damping", 0.0, 0.15, 0.005, "", 0.012),
                ParamSpec::float("brush", "Brush", 2.0, 16.0, 0.5, "", 5.5),
                ParamSpec::boolean("absorbing", "Absorbing border", true),
            ],
            actions: vec![
                ActionSpec::new("pulse", "Drop Pulse"),
                ActionSpec::new("reset", "Clear"),
            ],
            readouts: Vec::new(),
        }
    }
}

impl Gizmo for Wave2dGizmo {
    fn capabilities_json(&self) -> Option<String> {
        Some(Self::capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        match name {
            "c" => {
                self.speed = value.clamp(0.15, 1.5);
                // Scale safely within CFL limit of 9-point stencil
                self.step_uniforms.c_sq_dt_sq = (0.20 * self.speed * self.speed).min(0.45);
            }
            "damping" => {
                self.damping = value.clamp(0.0, 0.25);
                self.step_uniforms.damping = self.damping;
            }
            "brush" => {
                self.step_uniforms.brush_radius = value.clamp(2.0, 20.0);
            }
            "absorbing" => {
                self.step_uniforms.absorbing = if value >= 0.5 { 1 } else { 0 };
            }
            "gain" => {
                self.render_uniforms.gain = value.clamp(0.4, 5.0);
            }
            _ => {}
        }
    }

    fn action(&mut self, name: &str) {
        match name {
            "reset" => self.pending_reset = true,
            "pulse" => self.pending_pulse = true,
            _ => {}
        }
    }

    fn view_input(&mut self, _view_id: &str, input_json: &str) {
        if let Some(BasicInput::Pointer { nx, ny, pressed }) = BasicInput::parse(input_json) {
            self.step_uniforms.pointer = [nx, ny];
            self.pointer_down = pressed;
        }
    }

    fn poll_view(&mut self, _view_id: &str, force: bool) -> Option<String> {
        self.overlay.poll(
            Some(ViewBounds::new(0.0, GRID_W as f32, 0.0, GRID_H as f32)),
            None,
            force,
        )
    }

    fn step_gpu(&mut self, gpu: &GpuContext, dt: f32) {
        if self.pending_reset {
            let empty = vec![[0.0f32; 2]; (GRID_W * GRID_H) as usize];
            self.field.upload_all(gpu, &empty);
            self.pending_reset = false;
        }
        if self.pending_pulse {
            let seeded = Self::initial_field();
            self.field.upload_all(gpu, &seeded);
            self.pending_pulse = false;
        }

        if dt > 0.0 {
            self.step_uniforms.pointer_strength = if self.pointer_down { 0.45 } else { 0.0 };
            gpu.queue().write_buffer(
                &self.step_uniform_buf,
                0,
                bytemuck::bytes_of(&self.step_uniforms),
            );

            let mut encoder =
                gpu.device()
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("wave2d-step-encoder"),
                    });
            let wg = [workgroups_for(GRID_W, 16), workgroups_for(GRID_H, 16), 1];
            for _ in 0..2 {
                let bg = &self.step_bind_groups[self.field.index()];
                self.step_pass
                    .dispatch(&mut encoder, "wave2d-step-pass", &[bg], wg);
                self.field.swap();
            }
            gpu.queue().submit(std::iter::once(encoder.finish()));
        }
    }

    fn render_view_gpu(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {
        self.render_pass.write_uniforms(gpu, &self.render_uniforms);
        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wave2d-render-encoder"),
            });
        let render_bg = &self.render_bind_groups[self.field.index()];
        self.render_pass
            .draw_with_bind_group(&mut encoder, view, Some(render_bg));
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }
}

// The gizmo package (docs/packages.md): its views, a demo instance, and the engine, which runs on
// a WebGPU canvas.

/// `wave2d`: 2D wave.
pub fn package() -> gizmo_package::Package {
    use gizmo_components::{NavBar, gpu};
    gizmo_package::Package::new("wave2d", "2D wave", env!("CARGO_PKG_VERSION"))
        .view(
            gpu("main")
                .prop("aspect_ratio", "16 / 10")
                .prop("xLabel", "x")
                .prop("yLabel", "y"),
        )
        .component(NavBar::new("nav"))
        .with_example("demo", "Example", demo())
        .gpu_engine(
            |_| Ok(Wave2dGizmo::capabilities()),
            |_, gpu| Ok(Box::new(Wave2dGizmo::new(gpu))),
        )
}

/// The instance `gizmo new` starts from.
fn demo() -> serde_json::Value {
    #[allow(unused_mut)]
    let mut doc = serde_json::json!({
        "caption": "A damped 2D wave equation on a 256×160 ping-pong WebGPU compute grid (9-point isotropic Laplacian). Click or drag to inject Gaussian disturbances."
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

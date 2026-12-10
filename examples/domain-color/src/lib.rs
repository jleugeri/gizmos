use bytemuck::{Pod, Zeroable};
use gizmo_core::{
    ActionSpec, BasicInput, FullscreenPass, Gizmo, GizmoCapabilities, GpuContext, GpuOverlay,
    ParamSpec, ViewBounds, ViewSpec,
};

const FRAG_WGSL: &str = include_str!("shader.wgsl");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DomainUniforms {
    bounds: [f32; 4], // x_min, x_max, y_min, y_max
    pole: [f32; 2],
    time: f32,
    orbit_speed: f32,
    contours: f32,
    preset: f32,
    _pad: [f32; 2],
}

const _: () = assert!(std::mem::size_of::<DomainUniforms>().is_multiple_of(16));

pub struct DomainColorGizmo {
    pass: FullscreenPass<DomainUniforms>,
    uniforms: DomainUniforms,
    bounds: ViewBounds,
    aspect: f32,
    overlay: GpuOverlay,
}

impl DomainColorGizmo {
    pub fn new(gpu: &GpuContext) -> Self {
        let aspect = gpu.width as f32 / gpu.height.max(1) as f32;
        let bounds = Self::default_bounds(aspect);
        let uniforms = DomainUniforms {
            bounds: [bounds.x_min, bounds.x_max, bounds.y_min, bounds.y_max],
            pole: [1.15, 0.65],
            time: 0.0,
            orbit_speed: 0.45,
            contours: 1.0,
            preset: 0.0,
            _pad: [0.0; 2],
        };
        let pass = FullscreenPass::new(gpu, "domain-color", FRAG_WGSL, &uniforms);
        Self {
            pass,
            uniforms,
            bounds,
            aspect,
            overlay: GpuOverlay::new(),
        }
    }

    fn default_bounds(aspect: f32) -> ViewBounds {
        let half_y = 2.2;
        let half_x = half_y * aspect.max(0.25);
        ViewBounds::new(-half_x, half_x, -half_y, half_y)
    }

    fn sync_bounds_uniform(&mut self) {
        self.uniforms.bounds = [
            self.bounds.x_min,
            self.bounds.x_max,
            self.bounds.y_min,
            self.bounds.y_max,
        ];
    }
}

impl DomainColorGizmo {
    /// Static capabilities (views, params, actions), available without a GPU context.
    pub fn capabilities() -> GizmoCapabilities {
        GizmoCapabilities {
            views: vec![ViewSpec::new("main", "Plot", &["gpu"])],
            params: vec![
                ParamSpec::choice(
                    "preset",
                    "Function",
                    &[
                        "Rational (zeros & poles)",
                        "Essential exp(0.7 / (z − p₁))",
                        "sin(2(z − p₁)) / (z² + 1)",
                    ],
                    0,
                ),
                ParamSpec::float("contours", "Contours", 0.0, 1.6, 0.05, "", 1.0),
                ParamSpec::float("orbit_speed", "Orbit", 0.0, 2.5, 0.05, "", 0.45),
            ],
            actions: vec![ActionSpec::new("reset", "Reset")],
            readouts: Vec::new(),
        }
    }
}

impl Gizmo for DomainColorGizmo {
    fn capabilities_json(&self) -> Option<String> {
        Some(Self::capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        match name {
            "contours" => self.uniforms.contours = value.clamp(0.0, 2.0),
            "orbit_speed" => self.uniforms.orbit_speed = value.clamp(0.0, 4.0),
            "preset" => self.uniforms.preset = value.round().clamp(0.0, 2.0),
            "pole_re" => self.uniforms.pole[0] = value.clamp(-5.0, 5.0),
            "pole_im" => self.uniforms.pole[1] = value.clamp(-5.0, 5.0),
            _ => {}
        }
    }

    fn action(&mut self, name: &str) {
        if name == "reset" {
            self.bounds = Self::default_bounds(self.aspect);
            self.uniforms.pole = [1.15, 0.65];
            self.uniforms.time = 0.0;
            self.sync_bounds_uniform();
        }
    }

    fn view_input(&mut self, _view_id: &str, input_json: &str) {
        match BasicInput::parse(input_json) {
            Some(BasicInput::Pointer { nx, ny, pressed }) => {
                if pressed {
                    let (wx, wy) = self.bounds.norm_to_world(nx, ny);
                    self.uniforms.pole = [wx, wy];
                }
            }
            Some(BasicInput::Wheel { nx, ny, delta_y }) => {
                let factor = (1.0 + delta_y.clamp(-120.0, 120.0) * 0.0018).clamp(0.75, 1.35);
                let new_h = self.bounds.height() * factor;
                if (0.15..=40.0).contains(&new_h) {
                    self.bounds.zoom_at(nx, ny, factor);
                    self.sync_bounds_uniform();
                }
            }
            Some(BasicInput::Resize { width, height }) => {
                self.overlay.set_viewport(width, height);
            }
            None => {}
        }
    }

    fn poll_view(&mut self, _view_id: &str, force: bool) -> Option<String> {
        self.overlay.poll(Some(self.bounds), None, force)
    }

    fn resize_view_gpu(&mut self, _view_id: &str, _gpu: &GpuContext, width: u32, height: u32) {
        let new_aspect = width as f32 / height.max(1) as f32;
        if (new_aspect - self.aspect).abs() > 1e-4 {
            let cx = 0.5 * (self.bounds.x_min + self.bounds.x_max);
            let half_h = 0.5 * self.bounds.height();
            let half_w = half_h * new_aspect;
            self.bounds.x_min = cx - half_w;
            self.bounds.x_max = cx + half_w;
            self.aspect = new_aspect;
            self.sync_bounds_uniform();
        }
    }

    fn step(&mut self, dt: f32) {
        self.uniforms.time += dt;
    }

    fn render_view_gpu(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {
        self.pass.write_uniforms(gpu, &self.uniforms);
        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("domain-color-encoder"),
            });
        self.pass.draw(&mut encoder, view);
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }
}

// The gizmo package (docs/packages.md): its views, a demo instance, and the engine, which runs on
// a WebGPU canvas.

/// `domain-color`: Domain coloring.
pub fn package() -> gizmo_package::Package {
    use gizmo_components::{NavBar, gpu};
    gizmo_package::Package::new("domain-color", "Domain coloring", env!("CARGO_PKG_VERSION"))
        .view(
            gpu("main")
                .prop("aspect_ratio", "16 / 10")
                .prop("xLabel", "Re(z)")
                .prop("yLabel", "Im(z)")
                .prop("zoom", true),
        )
        .component(NavBar::new("nav"))
        .with_example("demo", "Example", demo())
        .gpu_engine(
            |_| Ok(DomainColorGizmo::capabilities()),
            |_, gpu| Ok(Box::new(DomainColorGizmo::new(gpu))),
        )
}

/// The instance `gizmo new` starts from.
fn demo() -> serde_json::Value {
    #[allow(unused_mut)]
    let mut doc = serde_json::json!({
        "caption": "Complex domain coloring: hue encodes arg f(z), brightness log|f(z)|. Drag to move pole p₁ (white ring); scroll to zoom around the cursor."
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

use bytemuck::{Pod, Zeroable};

use gizmo_core::{GpuContext, ViewBounds, create_uniform_buffer};

/// 16-byte GPU point record consumed directly by [`InstancedPlotPass`] from a
/// `storage<read>` buffer (zero CPU readback).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct PlotPoint {
    pub x: f32,
    pub y: f32,
    /// Normalized scalar in `[0, 1]` mapped through the built-in colormap.
    pub value: f32,
    /// Relative radius multiplier (typically `1.0`).
    pub size: f32,
}

const _: () = assert!(std::mem::size_of::<PlotPoint>() == 16);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PlotUniforms {
    bounds: [f32; 4],   // x_min, x_max, y_min, y_max
    viewport: [f32; 2], // width_px, height_px
    radius_px: f32,
    alpha: f32,
}

const _: () = assert!(std::mem::size_of::<PlotUniforms>().is_multiple_of(16));

const SCATTER_WGSL: &str = r#"
struct PlotUniforms {
    bounds: vec4<f32>,
    viewport: vec2<f32>,
    radius_px: f32,
    alpha: f32,
}

struct PlotPoint {
    x: f32,
    y: f32,
    value: f32,
    size: f32,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) value: f32,
    @location(2) radius_px: f32,
}

@group(0) @binding(0) var<uniform> u: PlotUniforms;
@group(1) @binding(0) var<storage, read> points: array<PlotPoint>;

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> VsOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );

    let pt = points[iid];
    let nx = (pt.x - u.bounds.x) / max(u.bounds.y - u.bounds.x, 1e-6);
    let ny = (pt.y - u.bounds.z) / max(u.bounds.w - u.bounds.z, 1e-6);
    let ndc = vec2<f32>(nx * 2.0 - 1.0, ny * 2.0 - 1.0);

    let r_px = max(u.radius_px * max(pt.size, 0.1), 0.75);
    let pad_px = r_px + 1.25; // extra margin for smooth SDF anti-aliasing
    let corner = corners[vid];
    let offset_ndc = corner * (pad_px * 2.0 / max(u.viewport, vec2<f32>(1.0)));

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc + offset_ndc, 0.0, 1.0);
    out.local = corner * pad_px;
    out.value = clamp(pt.value, 0.0, 1.0);
    out.radius_px = r_px;
    return out;
}

// Perceptually smooth turbo/plasma-inspired gradient
fn colormap(t: f32) -> vec3<f32> {
    let a = vec3<f32>(0.52, 0.45, 0.58);
    let b = vec3<f32>(0.46, 0.42, 0.36);
    let c = vec3<f32>(0.85, 0.90, 0.65);
    let d = vec3<f32>(0.62, 0.80, 0.15);
    return clamp(a + b * cos(6.2831853 * (c * t + d)), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dist = length(in.local) - in.radius_px;
    let coverage = 1.0 - smoothstep(-0.75, 0.75, dist);
    if (coverage <= 0.002) {
        discard;
    }
    let col = colormap(in.value);
    return vec4<f32>(col, coverage * u.alpha);
}
"#;

const SEGMENTS_WGSL: &str = r#"
struct PlotUniforms {
    bounds: vec4<f32>,
    viewport: vec2<f32>,
    radius_px: f32,
    alpha: f32,
}

struct PlotPoint {
    x: f32,
    y: f32,
    value: f32,
    size: f32,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) half_len: f32,
    @location(2) value: f32,
    @location(3) radius_px: f32,
}

@group(0) @binding(0) var<uniform> u: PlotUniforms;
@group(1) @binding(0) var<storage, read> points: array<PlotPoint>;

fn to_px(pt: PlotPoint) -> vec2<f32> {
    let nx = (pt.x - u.bounds.x) / max(u.bounds.y - u.bounds.x, 1e-6);
    let ny = (pt.y - u.bounds.z) / max(u.bounds.w - u.bounds.z, 1e-6);
    return vec2<f32>(nx, ny) * u.viewport;
}

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> VsOut {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let p0 = points[iid * 2u];
    let p1 = points[iid * 2u + 1u];
    let a = to_px(p0);
    let b = to_px(p1);
    let mid = 0.5 * (a + b);
    let delta = b - a;
    let len = length(delta);
    let half_len = 0.5 * len;
    let dir = select(vec2<f32>(1.0, 0.0), delta / max(len, 1e-5), len > 1e-4);
    let perp = vec2<f32>(-dir.y, dir.x);

    let r_px = max(u.radius_px * max(0.5 * (p0.size + p1.size), 0.1), 0.75);
    let pad = r_px + 1.25;
    let c = corners[vid];
    let lx = c.x * (half_len + pad);
    let ly = c.y * pad;
    let px = mid + dir * lx + perp * ly;
    let ndc = (px / max(u.viewport, vec2<f32>(1.0))) * 2.0 - vec2<f32>(1.0);

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local = vec2<f32>(lx, ly);
    out.half_len = half_len;
    out.value = clamp(mix(p0.value, p1.value, c.x * 0.5 + 0.5), 0.0, 1.0);
    out.radius_px = r_px;
    return out;
}

fn colormap(t: f32) -> vec3<f32> {
    let a = vec3<f32>(0.52, 0.45, 0.58);
    let b = vec3<f32>(0.46, 0.42, 0.36);
    let c = vec3<f32>(0.85, 0.90, 0.65);
    let d = vec3<f32>(0.62, 0.80, 0.15);
    return clamp(a + b * cos(6.2831853 * (c * t + d)), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let qx = abs(in.local.x) - in.half_len;
    let dist = length(vec2<f32>(max(qx, 0.0), in.local.y)) - in.radius_px;
    let coverage = 1.0 - smoothstep(-0.75, 0.75, dist);
    if (coverage <= 0.002) {
        discard;
    }
    return vec4<f32>(colormap(in.value), coverage * u.alpha);
}
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotMode {
    /// One anti-aliased SDF circle per [`PlotPoint`].
    Scatter,
    /// One anti-aliased SDF capsule segment per pair of [`PlotPoint`]s (`[2*i, 2*i+1]`).
    Segments,
}

/// Instanced GPU scatter/segment renderer reading [`PlotPoint`]s directly from a
/// `storage<read>` buffer without CPU readback.
pub struct InstancedPlotPass {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    uniform_bg: wgpu::BindGroup,
    points_bgl: wgpu::BindGroupLayout,
    mode: PlotMode,
}

impl InstancedPlotPass {
    pub fn new(gpu: &GpuContext, label: &str, mode: PlotMode) -> Self {
        let device = gpu.device();
        let wgsl = match mode {
            PlotMode::Scatter => SCATTER_WGSL,
            PlotMode::Segments => SEGMENTS_WGSL,
        };
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });

        let initial = PlotUniforms {
            bounds: [-1.0, 1.0, -1.0, 1.0],
            viewport: [gpu.width.max(1) as f32, gpu.height.max(1) as f32],
            radius_px: 2.0,
            alpha: 0.75,
        };
        let uniform_buf = create_uniform_buffer(gpu, &format!("{label}-uniforms"), &initial);

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(&format!("{label}-uniform-bgl")),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&format!("{label}-uniform-bg")),
            layout: &uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let points_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(&format!("{label}-points-bgl")),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{label}-layout")),
            bind_group_layouts: &[Some(&uniform_bgl), Some(&points_bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&format!("{label}-pipeline")),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: gpu.format(),
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            uniform_buf,
            uniform_bg,
            points_bgl,
            mode,
        }
    }

    pub fn create_points_bind_group(
        &self,
        gpu: &GpuContext,
        label: &str,
        buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.points_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        })
    }

    pub fn update_uniforms(
        &self,
        gpu: &GpuContext,
        bounds: ViewBounds,
        radius_px: f32,
        alpha: f32,
    ) {
        let u = PlotUniforms {
            bounds: [bounds.x_min, bounds.x_max, bounds.y_min, bounds.y_max],
            viewport: [gpu.width.max(1) as f32, gpu.height.max(1) as f32],
            radius_px,
            alpha,
        };
        gpu.queue()
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&u));
    }

    /// Render `instance_count` scatter points (or line segments when `PlotMode::Segments`).
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        points_bg: &wgpu::BindGroup,
        instance_count: u32,
        clear_color: Option<wgpu::Color>,
    ) {
        let load = match clear_color {
            Some(c) => wgpu::LoadOp::Clear(c),
            None => wgpu::LoadOp::Load,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(match self.mode {
                PlotMode::Scatter => "instanced-scatter-pass",
                PlotMode::Segments => "instanced-segments-pass",
            }),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_bg, &[]);
        pass.set_bind_group(1, points_bg, &[]);
        pass.draw(0..6, 0..instance_count);
    }
}

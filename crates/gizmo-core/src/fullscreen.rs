use std::marker::PhantomData;

use bytemuck::{Pod, Zeroable};

use crate::GpuContext;

/// Vertex-less fullscreen triangle preamble prepended to fragment shaders.
/// Produces `in.uv` in `[0, 1] x [0, 1]` with `(0, 0)` at bottom-left and `(1, 1)` at top-right.
pub const FULLSCREEN_VERTEX_WGSL: &str = r#"
struct FullscreenVsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> FullscreenVsOut {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    var out: FullscreenVsOut;
    out.clip_pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}
"#;

/// Reusable vertex-less fullscreen fragment shader pass with a 16-byte-aligned
/// uniform buffer at `@group(0) @binding(0)` and optional `@group(1)` bindings.
pub struct FullscreenPass<U: Pod + Zeroable> {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    _marker: PhantomData<U>,
}

impl<U: Pod + Zeroable> FullscreenPass<U> {
    pub fn new(gpu: &GpuContext, label: &str, fragment_wgsl: &str, initial_uniforms: &U) -> Self {
        Self::with_extra_layout(gpu, label, fragment_wgsl, initial_uniforms, None)
    }

    pub fn with_extra_layout(
        gpu: &GpuContext,
        label: &str,
        fragment_wgsl: &str,
        initial_uniforms: &U,
        extra_layout: Option<&wgpu::BindGroupLayout>,
    ) -> Self {
        assert!(
            std::mem::size_of::<U>().is_multiple_of(16),
            "FullscreenPass uniform struct must be a multiple of 16 bytes for WGSL alignment (got {} bytes)",
            std::mem::size_of::<U>()
        );

        let device = gpu.device();
        let full_source = format!("{FULLSCREEN_VERTEX_WGSL}\n{fragment_wgsl}");

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(full_source.into()),
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("{label}-uniforms")),
            size: std::mem::size_of::<U>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue()
            .write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(initial_uniforms));

        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(&format!("{label}-uniform-bgl")),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&format!("{label}-uniform-bg")),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let mut layouts: Vec<Option<&wgpu::BindGroupLayout>> = vec![Some(&uniform_layout)];
        if let Some(extra) = extra_layout {
            layouts.push(Some(extra));
        }

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{label}-pipeline-layout")),
            bind_group_layouts: &layouts,
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&format!("{label}-pipeline")),
            layout: Some(&pipeline_layout),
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
                    blend: Some(wgpu::BlendState::REPLACE),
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
            uniform_buffer,
            uniform_bind_group,
            _marker: PhantomData,
        }
    }

    pub fn write_uniforms(&self, gpu: &GpuContext, uniforms: &U) {
        gpu.queue()
            .write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(uniforms));
    }

    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        self.draw_with_bind_group(encoder, view, None);
    }

    pub fn draw_with_bind_group(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        extra_bind_group: Option<&wgpu::BindGroup>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fullscreen-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_bind_group, &[]);
        if let Some(bg) = extra_bind_group {
            pass.set_bind_group(1, bg, &[]);
        }
        pass.draw(0..3, 0..1);
    }
}

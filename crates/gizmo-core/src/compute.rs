use std::marker::PhantomData;

use bytemuck::{Pod, Zeroable};

use crate::GpuContext;

/// Double-buffered GPU storage buffer pair for zero-readback iterative compute simulations.
pub struct PingPongStorage<T: Pod + Zeroable> {
    buffers: [wgpu::Buffer; 2],
    len: usize,
    front: usize,
    _marker: PhantomData<T>,
}

impl<T: Pod + Zeroable> PingPongStorage<T> {
    pub fn new(gpu: &GpuContext, label: &str, initial: &[T]) -> Self {
        let size = (std::mem::size_of_val(initial) as u64).max(4);
        let usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;

        let make_buf = |suffix: &str| {
            let buf = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("{label}-{suffix}")),
                size,
                usage,
                mapped_at_creation: false,
            });
            if !initial.is_empty() {
                gpu.queue()
                    .write_buffer(&buf, 0, bytemuck::cast_slice(initial));
            }
            buf
        };

        Self {
            buffers: [make_buf("a"), make_buf("b")],
            len: initial.len(),
            front: 0,
            _marker: PhantomData,
        }
    }

    pub fn zeroed(gpu: &GpuContext, label: &str, len: usize) -> Self {
        let data = vec![T::zeroed(); len];
        Self::new(gpu, label, &data)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Index (`0` or `1`) of the current front/read buffer.
    pub fn index(&self) -> usize {
        self.front
    }

    /// Current front buffer (read by compute step and rendered by graphics pass).
    pub fn read_buffer(&self) -> &wgpu::Buffer {
        &self.buffers[self.front]
    }

    /// Current back buffer (written by compute step).
    pub fn write_buffer(&self) -> &wgpu::Buffer {
        &self.buffers[1 - self.front]
    }

    pub fn buffer_a(&self) -> &wgpu::Buffer {
        &self.buffers[0]
    }

    pub fn buffer_b(&self) -> &wgpu::Buffer {
        &self.buffers[1]
    }

    /// Swap front and back buffers after a compute step completes.
    pub fn swap(&mut self) {
        self.front = 1 - self.front;
    }

    /// Overwrite both buffers with `data` (useful for deterministic resets).
    pub fn upload_all(&mut self, gpu: &GpuContext, data: &[T]) {
        debug_assert_eq!(data.len(), self.len);
        let bytes = bytemuck::cast_slice(data);
        gpu.queue().write_buffer(&self.buffers[0], 0, bytes);
        gpu.queue().write_buffer(&self.buffers[1], 0, bytes);
        self.front = 0;
    }
}

/// Thin wrapper over a `wgpu::ComputePipeline` supporting both direct and indirect dispatch
/// (allowing sparse / event-driven GPU simulations with `atomic` queues and indirect arguments).
pub struct ComputePass {
    pipeline: wgpu::ComputePipeline,
}

impl ComputePass {
    pub fn new(
        gpu: &GpuContext,
        label: &str,
        wgsl: &str,
        entry_point: &str,
        bind_group_layouts: &[Option<&wgpu::BindGroupLayout>],
    ) -> Self {
        let device = gpu.device();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(&format!("{label}-layout")),
            bind_group_layouts,
            immediate_size: 0,
        });

        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&format!("{label}-pipeline")),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        Self { pipeline }
    }

    pub fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &str,
        bind_groups: &[&wgpu::BindGroup],
        workgroups: [u32; 3],
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        for (i, bg) in bind_groups.iter().enumerate() {
            pass.set_bind_group(i as u32, *bg, &[]);
        }
        pass.dispatch_workgroups(workgroups[0], workgroups[1], workgroups[2]);
    }

    pub fn dispatch_indirect(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &str,
        bind_groups: &[&wgpu::BindGroup],
        indirect_buffer: &wgpu::Buffer,
        indirect_offset: u64,
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        for (i, bg) in bind_groups.iter().enumerate() {
            pass.set_bind_group(i as u32, *bg, &[]);
        }
        pass.dispatch_workgroups_indirect(indirect_buffer, indirect_offset);
    }
}

/// Ceiling division helper for computing 1D/2D workgroup counts.
pub const fn workgroups_for(elements: u32, workgroup_size: u32) -> u32 {
    elements.div_ceil(workgroup_size)
}

/// Allocate and initialize a 16-byte-aligned uniform buffer.
pub fn create_uniform_buffer<U: Pod + Zeroable>(
    gpu: &GpuContext,
    label: &str,
    initial: &U,
) -> wgpu::Buffer {
    assert!(
        std::mem::size_of::<U>() % 16 == 0,
        "Uniform struct must be a multiple of 16 bytes (got {} bytes)",
        std::mem::size_of::<U>()
    );
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: std::mem::size_of::<U>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue()
        .write_buffer(&buffer, 0, bytemuck::bytes_of(initial));
    buffer
}

/// Allocate and initialize a GPU storage buffer.
pub fn create_storage_buffer<T: Pod + Zeroable>(
    gpu: &GpuContext,
    label: &str,
    initial: &[T],
    extra_usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let size = (std::mem::size_of_val(initial) as u64).max(4);
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra_usage,
        mapped_at_creation: false,
    });
    if !initial.is_empty() {
        gpu.queue()
            .write_buffer(&buffer, 0, bytemuck::cast_slice(initial));
    }
    buffer
}

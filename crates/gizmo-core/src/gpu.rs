use std::sync::Arc;

/// Singleton WebGPU runtime shared by all gizmos on the page so multi-figure
/// articles do not allocate a separate `wgpu::Device` per canvas.
pub struct GpuRuntime {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl GpuRuntime {
    pub async fn init() -> Result<Arc<Self>, String> {
        #[cfg(target_arch = "wasm32")]
        let backends = wgpu::Backends::BROWSER_WEBGPU;
        #[cfg(not(target_arch = "wasm32"))]
        let backends = wgpu::Backends::PRIMARY;

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("Failed to request WebGPU adapter: {e:?}"))?;

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("gizmo-shared-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            })
            .await
            .map_err(|e| format!("Failed to request WebGPU device: {e:?}"))?;

        #[cfg(target_arch = "wasm32")]
        device.on_uncaptured_error(Arc::new(|err| {
            web_sys::console::error_1(&format!("[gizmo-core WebGPU error] {err}").into());
        }));

        Ok(Arc::new(Self {
            instance,
            adapter,
            device,
            queue,
        }))
    }
}

/// Per-canvas WebGPU surface bound to the shared [`GpuRuntime`].
pub struct GpuContext {
    pub runtime: Arc<GpuRuntime>,
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
    pub width: u32,
    pub height: u32,
}

impl GpuContext {
    #[cfg(target_arch = "wasm32")]
    pub fn from_canvas(
        runtime: Arc<GpuRuntime>,
        canvas: web_sys::HtmlCanvasElement,
    ) -> Result<Self, String> {
        let max_dim = runtime.device.limits().max_texture_dimension_2d;
        let width = canvas.width().max(1).min(max_dim);
        let height = canvas.height().max(1).min(max_dim);

        let surface = runtime
            .instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| format!("Failed to create canvas surface: {e:?}"))?;

        let caps = surface.get_capabilities(&runtime.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "Surface reports no supported texture formats".to_string())?;

        let mut config = surface
            .get_default_config(&runtime.adapter, width, height)
            .ok_or_else(|| "Surface is not supported by the WebGPU adapter".to_string())?;
        config.format = format;
        config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;

        surface.configure(&runtime.device, &config);

        Ok(Self {
            runtime,
            surface,
            config,
            width,
            height,
        })
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.runtime.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.runtime.queue
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn max_texture_dimension_2d(&self) -> u32 {
        self.runtime.device.limits().max_texture_dimension_2d
    }

    /// Reconfigure the surface for new physical pixel dimensions.
    /// Safely ignores zero dimensions (common before CSS layout settles).
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let max_dim = self.max_texture_dimension_2d();
        let w = width.min(max_dim);
        let h = height.min(max_dim);
        if w == self.width && h == self.height {
            return false;
        }
        self.width = w;
        self.height = h;
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.runtime.device, &self.config);
        true
    }

    /// Acquire the swapchain texture, run `draw(&view)`, and present.
    pub fn render_frame<F>(&mut self, draw: F) -> Result<(), String>
    where
        F: FnOnce(&Self, &wgpu::TextureView),
    {
        if self.width == 0 || self.height == 0 {
            return Ok(());
        }

        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.runtime.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("WebGPU surface validation error".to_string());
            }
        };

        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        draw(self, &view);
        self.runtime.queue.present(output);
        Ok(())
    }
}

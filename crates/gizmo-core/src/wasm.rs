#[cfg(feature = "gpu")]
use std::cell::RefCell;
#[cfg(feature = "gpu")]
use std::sync::Arc;

use wasm_bindgen::prelude::*;

use crate::Gizmo;
#[cfg(feature = "gpu")]
use crate::{GpuContext, GpuRuntime};

#[cfg(feature = "gpu")]
thread_local! {
    static SHARED_RUNTIME: RefCell<Option<Arc<GpuRuntime>>> = const { RefCell::new(None) };
}

/// Lazily initializes and shares one [`GpuRuntime`] across all gizmos on the page.
#[cfg(feature = "gpu")]
pub async fn get_or_init_runtime() -> Result<Arc<GpuRuntime>, String> {
    if let Some(rt) = SHARED_RUNTIME.with(|cell| cell.borrow().clone()) {
        return Ok(rt);
    }
    let rt = GpuRuntime::init().await?;
    SHARED_RUNTIME.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(existing) = slot.as_ref() {
            Arc::clone(existing)
        } else {
            *slot = Some(Arc::clone(&rt));
            rt
        }
    });
    Ok(SHARED_RUNTIME
        .with(|cell| cell.borrow().clone())
        .expect("runtime initialized"))
}

/// JS-facing handle owning a boxed [`Gizmo`] and zero or more named WebGPU canvas views.
/// All view-specific configuration, input, and dirty-checked state patches flow through
/// the open `configure_view` / `view_input` / `poll_view` / `view_buffer_f32` protocol.
#[wasm_bindgen]
pub struct GizmoHandle {
    #[cfg(feature = "gpu")]
    canvases: Vec<(String, GpuContext)>,
    gizmo: Box<dyn Gizmo>,
}

/// Construct a WebGPU-backed [`GizmoHandle`] with an initial named canvas view.
#[cfg(feature = "gpu")]
pub async fn create_gizmo_with<F>(
    view_id: String,
    canvas: web_sys::HtmlCanvasElement,
    factory: F,
) -> Result<GizmoHandle, JsValue>
where
    F: FnOnce(&GpuContext) -> Result<Box<dyn Gizmo>, String>,
{
    #[cfg(target_arch = "wasm32")]
    {
        let runtime = get_or_init_runtime()
            .await
            .map_err(|e| JsValue::from_str(&e))?;
        let gpu = GpuContext::from_canvas(runtime, canvas).map_err(|e| JsValue::from_str(&e))?;
        let gizmo = factory(&gpu).map_err(|e| JsValue::from_str(&e))?;
        Ok(GizmoHandle {
            canvases: vec![(view_id, gpu)],
            gizmo,
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (view_id, canvas, factory);
        Err(JsValue::from_str(
            "create_gizmo_with is only supported on wasm32",
        ))
    }
}

/// Construct a canvas-less [`GizmoHandle`] with no WebGPU initialization.
pub fn create_svg_gizmo_with<F>(factory: F) -> Result<GizmoHandle, JsValue>
where
    F: FnOnce() -> Result<Box<dyn Gizmo>, String>,
{
    let gizmo = factory().map_err(|e| JsValue::from_str(&e))?;
    Ok(GizmoHandle {
        #[cfg(feature = "gpu")]
        canvases: Vec::new(),
        gizmo,
    })
}

#[wasm_bindgen]
impl GizmoHandle {
    /// Attach an additional named WebGPU canvas view sharing the same simulation and GPU device.
    pub async fn add_canvas(
        &mut self,
        view_id: String,
        canvas: web_sys::HtmlCanvasElement,
    ) -> Result<(), JsValue> {
        #[cfg(all(feature = "gpu", target_arch = "wasm32"))]
        {
            let runtime = get_or_init_runtime()
                .await
                .map_err(|e| JsValue::from_str(&e))?;
            let gpu =
                GpuContext::from_canvas(runtime, canvas).map_err(|e| JsValue::from_str(&e))?;
            self.gizmo
                .resize_view_gpu(&view_id, &gpu, gpu.width, gpu.height);
            self.canvases.push((view_id, gpu));
            Ok(())
        }
        #[cfg(not(all(feature = "gpu", target_arch = "wasm32")))]
        {
            let _ = (view_id, canvas);
            Err(JsValue::from_str(
                "add_canvas requires the `gpu` feature on wasm32",
            ))
        }
    }

    pub fn set_ui_value(&mut self, name: &str, value: f32) {
        self.gizmo.set_ui_value(name, value);
    }

    pub fn get_ui_value(&self, name: &str) -> Option<f32> {
        self.gizmo.get_ui_value(name)
    }

    pub fn load_config(&mut self, json: &str) -> Result<(), JsValue> {
        self.gizmo
            .load_config(json)
            .map_err(|e| JsValue::from_str(&e))
    }

    pub fn capabilities_json(&self) -> Option<String> {
        self.gizmo.capabilities_json()
    }

    pub fn action(&mut self, name: &str) {
        self.gizmo.action(name);
    }

    pub fn configure_view(
        &mut self,
        view_id: &str,
        config: &str,
    ) -> Result<Option<String>, JsValue> {
        self.gizmo
            .configure_view(view_id, config)
            .map_err(|e| JsValue::from_str(&e))
    }

    pub fn view_input(&mut self, view_id: &str, input_json: &str) {
        self.gizmo.view_input(view_id, input_json);
    }

    pub fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        self.gizmo.poll_view(view_id, force)
    }

    pub fn view_buffer_f32(&self, view_id: &str, channel: &str) -> Option<js_sys::Float32Array> {
        self.gizmo
            .view_buffer_f32(view_id, channel)
            .map(js_sys::Float32Array::from)
    }

    pub fn resize_view(&mut self, view_id: &str, width: u32, height: u32) {
        #[cfg(feature = "gpu")]
        if let Some((_, gpu)) = self.canvases.iter_mut().find(|(id, _)| id == view_id)
            && gpu.resize(width, height)
        {
            self.gizmo
                .resize_view_gpu(view_id, gpu, gpu.width, gpu.height);
        }
        #[cfg(not(feature = "gpu"))]
        let _ = (view_id, width, height);
    }

    pub fn max_texture_dimension(&self) -> u32 {
        #[cfg(feature = "gpu")]
        {
            self.canvases
                .first()
                .map(|(_, g)| g.max_texture_dimension_2d())
                .unwrap_or(4096)
        }
        #[cfg(not(feature = "gpu"))]
        {
            4096
        }
    }

    /// Advance the simulation once (`step` + optional `step_gpu`) and render all attached WebGPU views.
    pub fn frame(&mut self, dt: f32) -> Result<(), JsValue> {
        let gizmo = &mut self.gizmo;
        gizmo.step(dt);
        #[cfg(feature = "gpu")]
        {
            if let Some((_, first_gpu)) = self.canvases.first() {
                gizmo.step_gpu(first_gpu, dt);
            }
            for (view_id, gpu) in &mut self.canvases {
                gpu.render_frame(|gpu, target| gizmo.render_view_gpu(view_id, gpu, target))
                    .map_err(|e| JsValue::from_str(&e))?;
            }
        }
        Ok(())
    }
}

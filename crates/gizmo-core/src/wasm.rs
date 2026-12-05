use std::cell::RefCell;
use std::sync::Arc;

use wasm_bindgen::prelude::*;

use crate::{Gizmo, GpuContext, GpuRuntime, ViewBounds};

thread_local! {
    static SHARED_RUNTIME: RefCell<Option<Arc<GpuRuntime>>> = const { RefCell::new(None) };
}

/// Lazily initializes and shares a single [`GpuRuntime`] (`Instance` + `Adapter` +
/// `Device` + `Queue`) across all gizmos mounted on the page.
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

/// Generic JS-facing handle owning a per-canvas [`GpuContext`] and a boxed [`Gizmo`].
/// Downstream site crates can expose `create_gizmo` by delegating to [`create_gizmo_with`].
#[wasm_bindgen]
pub struct GizmoHandle {
    gpu: GpuContext,
    gizmo: Box<dyn Gizmo>,
}

/// Construct a [`GizmoHandle`] for `canvas` using a site-specific gizmo factory.
pub async fn create_gizmo_with<F>(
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
        Ok(GizmoHandle { gpu, gizmo })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (canvas, factory);
        Err(JsValue::from_str(
            "create_gizmo_with is only supported on wasm32",
        ))
    }
}

#[wasm_bindgen]
impl GizmoHandle {
    pub fn set_param(&mut self, name: &str, value: f32) {
        self.gizmo.set_param(name, value);
    }

    pub fn load_config(&mut self, json: &str) -> Result<(), JsValue> {
        self.gizmo
            .load_config(json)
            .map_err(|e| JsValue::from_str(&e))
    }

    pub fn action(&mut self, name: &str) {
        self.gizmo.action(name);
    }

    pub fn pointer(&mut self, norm_x: f32, norm_y: f32, pressed: bool) {
        self.gizmo.pointer(norm_x, norm_y, pressed);
    }

    pub fn wheel(&mut self, norm_x: f32, norm_y: f32, delta_y: f32) {
        self.gizmo.wheel(norm_x, norm_y, delta_y);
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if self.gpu.resize(width, height) {
            self.gizmo.resize(&self.gpu, self.gpu.width, self.gpu.height);
        }
    }

    pub fn max_texture_dimension(&self) -> u32 {
        self.gpu.max_texture_dimension_2d()
    }

    pub fn bounds(&self) -> JsValue {
        match self.gizmo.bounds() {
            Some(ViewBounds {
                x_min,
                x_max,
                y_min,
                y_max,
            }) => {
                let obj = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&obj, &"x_min".into(), &JsValue::from_f64(x_min as f64));
                let _ = js_sys::Reflect::set(&obj, &"x_max".into(), &JsValue::from_f64(x_max as f64));
                let _ = js_sys::Reflect::set(&obj, &"y_min".into(), &JsValue::from_f64(y_min as f64));
                let _ = js_sys::Reflect::set(&obj, &"y_max".into(), &JsValue::from_f64(y_max as f64));
                obj.into()
            }
            None => JsValue::UNDEFINED,
        }
    }

    pub fn metrics(&self) -> Option<String> {
        self.gizmo.metrics()
    }

    pub fn overlay_svg(&self, width: f32, height: f32) -> Option<String> {
        self.gizmo.overlay_svg(width, height)
    }

    pub fn frame(&mut self, dt: f32) -> Result<(), JsValue> {
        let gizmo = &mut self.gizmo;
        self.gpu
            .render_frame(|gpu, view| gizmo.frame(gpu, view, dt))
            .map_err(|e| JsValue::from_str(&e))
    }
}

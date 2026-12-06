#[cfg(feature = "gpu")]
use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(feature = "gpu")]
use std::sync::Arc;

use wasm_bindgen::prelude::*;

#[cfg(feature = "gpu")]
use crate::{GpuContext, GpuRuntime};
use crate::{Frame, Gizmo, Keyframes, State, ViewBounds};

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

struct ViewKeyframes {
    keyframes: Keyframes,
    frame: Frame,
    last_state: Option<State>,
    initialized: bool,
}

/// JS-facing handle owning a boxed [`Gizmo`], zero or more named WebGPU canvas views,
/// and zero or more named SVG [`Keyframes`] views.
#[wasm_bindgen]
pub struct GizmoHandle {
    #[cfg(feature = "gpu")]
    canvases: Vec<(String, GpuContext)>,
    gizmo: Box<dyn Gizmo>,
    svg_views: HashMap<String, ViewKeyframes>,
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
            svg_views: HashMap::new(),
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

/// Construct a canvas-less pure-SVG [`GizmoHandle`] with no WebGPU initialization.
pub fn create_svg_gizmo_with<F>(factory: F) -> Result<GizmoHandle, JsValue>
where
    F: FnOnce() -> Result<Box<dyn Gizmo>, String>,
{
    let gizmo = factory().map_err(|e| JsValue::from_str(&e))?;
    Ok(GizmoHandle {
        #[cfg(feature = "gpu")]
        canvases: Vec::new(),
        gizmo,
        svg_views: HashMap::new(),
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
                .view_resize(&view_id, &gpu, gpu.width, gpu.height);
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

    /// Parse and register a [`Keyframes`] JSON document for `view_id`, returning its `format` map as JSON.
    pub fn load_keyframes(&mut self, view_id: &str, json: &str) -> Result<String, JsValue> {
        let keyframes = Keyframes::from_json(json).map_err(|e| JsValue::from_str(&e))?;
        let fmt = keyframes.format_json();
        let mut frame = keyframes.base.clone();
        frame.mark_all_dirty();
        self.svg_views.insert(
            view_id.to_string(),
            ViewKeyframes {
                keyframes,
                frame,
                last_state: None,
                initialized: false,
            },
        );
        Ok(fmt)
    }

    /// Evaluate `view_id`'s [`Keyframes`] in place against `Gizmo::state(view_id)` and flush
    /// only parameters whose dirty flag was set (or all parameters if `force`).
    pub fn eval_keyframes(&mut self, view_id: &str, force: bool) -> Option<String> {
        let entry = self.svg_views.get_mut(view_id)?;
        let st = self.gizmo.state(view_id);
        if !force && entry.initialized && entry.last_state == st {
            return None;
        }
        match st.as_ref() {
            Some(state) => entry.keyframes.eval_into(state, &mut entry.frame),
            None => entry.keyframes.eval_into(&State::new(), &mut entry.frame),
        }
        entry.last_state = st;
        entry.initialized = true;
        if force {
            entry.frame.mark_all_dirty();
        }
        entry.frame.flush_dirty_json()
    }

    pub fn action(&mut self, name: &str) {
        self.gizmo.action(name);
    }

    pub fn view_pointer(&mut self, view_id: &str, norm_x: f32, norm_y: f32, pressed: bool) {
        self.gizmo.view_pointer(view_id, norm_x, norm_y, pressed);
    }

    pub fn view_wheel(&mut self, view_id: &str, norm_x: f32, norm_y: f32, delta_y: f32) {
        self.gizmo.view_wheel(view_id, norm_x, norm_y, delta_y);
    }

    pub fn resize_view(&mut self, view_id: &str, width: u32, height: u32) {
        #[cfg(feature = "gpu")]
        if let Some((_, gpu)) = self.canvases.iter_mut().find(|(id, _)| id == view_id)
            && gpu.resize(width, height)
        {
            self.gizmo.view_resize(view_id, gpu, gpu.width, gpu.height);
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

    pub fn view_bounds(&self, view_id: &str) -> JsValue {
        Self::bounds_to_js(self.gizmo.view_bounds(view_id))
    }

    fn bounds_to_js(bounds: Option<ViewBounds>) -> JsValue {
        match bounds {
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

    pub fn view_overlay_svg(&self, view_id: &str, width: f32, height: f32) -> Option<String> {
        self.gizmo.view_overlay_svg(view_id, width, height)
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
                gpu.render_frame(|gpu, target| gizmo.render_view(view_id, gpu, target))
                    .map_err(|e| JsValue::from_str(&e))?;
            }
        }
        Ok(())
    }
}

use gizmo_core::wasm::{GizmoHandle, create_gizmo_with};
use gizmo_core::{Gizmo, GpuContext};
use wasm_bindgen::prelude::*;

fn instantiate_gizmo(name: &str, gpu: &GpuContext) -> Result<Box<dyn Gizmo>, String> {
    let _ = gpu;
    match name {
        #[cfg(feature = "domain-color")]
        "domain-color" => Ok(Box::new(gizmo_domain_color::DomainColorGizmo::new(gpu))),
        #[cfg(feature = "wave2d")]
        "wave2d" => Ok(Box::new(gizmo_wave2d::Wave2dGizmo::new(gpu))),
        #[cfg(feature = "scatter")]
        "scatter" => Ok(Box::new(gizmo_scatter::ScatterGizmo::new(gpu))),
        #[cfg(feature = "dpc")]
        "dpc" => Ok(Box::new(gizmo_dpc::DpcGizmo::new(gpu))),
        other => Err(format!(
            "Unknown or disabled gizmo '{other}' (check Cargo features on site-wasm)"
        )),
    }
}

/// Site-level async factory exposing all enabled gizmos over the shared WebGPU runtime.
#[wasm_bindgen]
pub async fn create_gizmo(
    name: String,
    canvas: web_sys::HtmlCanvasElement,
) -> Result<GizmoHandle, JsValue> {
    create_gizmo_with(canvas, move |gpu| instantiate_gizmo(&name, gpu)).await
}

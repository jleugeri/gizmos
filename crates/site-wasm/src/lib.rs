use gizmo_core::Gizmo;
use gizmo_core::wasm::{GizmoHandle, create_svg_gizmo_with};
#[cfg(feature = "gpu")]
use gizmo_core::{GpuContext, wasm::create_gizmo_with};
use wasm_bindgen::prelude::*;

#[cfg(feature = "gpu")]
fn instantiate_gpu_gizmo(name: &str, gpu: &GpuContext) -> Result<Box<dyn Gizmo>, String> {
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
        #[cfg(feature = "arm2d")]
        "arm2d" => Ok(Box::new(gizmo_arm2d::Arm2dGizmo::new(gpu))),
        other => Err(format!(
            "Unknown or disabled WebGPU gizmo '{other}' (check Cargo features on site-wasm)"
        )),
    }
}

fn instantiate_svg_gizmo(name: &str) -> Result<Box<dyn Gizmo>, String> {
    match name {
        #[cfg(any(feature = "dpc", feature = "dpc-svg"))]
        "dpc-svg" => Ok(Box::new(gizmo_dpc::DpcSvgGizmo::new())),
        #[cfg(feature = "player")]
        "keyframe-inspector" => Ok(Box::new(gizmo_player::KeyframeInspectorGizmo::new())),
        #[cfg(feature = "player")]
        "fsm" | "stepper" => Ok(Box::new(gizmo_player::FsmGizmo::new())),
        #[cfg(feature = "player")]
        "trace-player" => Ok(Box::new(gizmo_player::TracePlayerGizmo::new())),
        other => Err(format!(
            "Unknown or disabled pure-SVG gizmo '{other}' (check Cargo features on site-wasm)"
        )),
    }
}

/// Site-level async factory exposing WebGPU and canvas-less pure-SVG gizmos.
#[wasm_bindgen]
pub async fn create_gizmo(
    name: String,
    view_id: Option<String>,
    canvas: Option<web_sys::HtmlCanvasElement>,
) -> Result<GizmoHandle, JsValue> {
    match canvas {
        Some(c) => {
            #[cfg(feature = "gpu")]
            {
                let vid = view_id.unwrap_or_else(|| "main".to_string());
                create_gizmo_with(vid, c, move |gpu| instantiate_gpu_gizmo(&name, gpu)).await
            }
            #[cfg(not(feature = "gpu"))]
            {
                let _ = (view_id, c);
                Err(JsValue::from_str(&format!(
                    "WebGPU gizmo '{name}' unavailable (built without `gpu` feature)"
                )))
            }
        }
        None => create_svg_gizmo_with(move || instantiate_svg_gizmo(&name)),
    }
}

//! gizmos' WASM module for its built-in, data-driven engines (`engines/player/pkg/`): all of them
//! pure SVG, configured by `engine/config.json`.

use gizmo_core::Gizmo;
use gizmo_core::wasm::{GizmoHandle, create_svg_gizmo_with};
use wasm_bindgen::prelude::*;

fn instantiate(name: &str) -> Result<Box<dyn Gizmo>, String> {
    match name {
        #[cfg(feature = "player")]
        "keyframe-inspector" => Ok(Box::new(gizmo_player::KeyframeInspectorGizmo::new())),
        #[cfg(feature = "player")]
        "fsm" | "stepper" => Ok(Box::new(gizmo_player::FsmGizmo::new())),
        #[cfg(feature = "player")]
        "trace-player" => Ok(Box::new(gizmo_player::TracePlayerGizmo::new())),
        other => Err(format!(
            "Unknown gizmo '{other}' (check Cargo features on site-wasm)"
        )),
    }
}

/// Create a gizmo (these engines draw SVG; `canvas` is unused).
#[wasm_bindgen]
pub async fn create_gizmo(
    name: String,
    _view_id: Option<String>,
    _canvas: Option<web_sys::HtmlCanvasElement>,
) -> Result<GizmoHandle, JsValue> {
    create_svg_gizmo_with(move || instantiate(&name))
}

/// Capabilities JSON for a gizmo type without mounting it, so authoring tools can learn its
/// views, params, actions and readouts up front.
#[wasm_bindgen]
pub fn gizmo_capabilities(name: String) -> Option<String> {
    instantiate(&name).ok().and_then(|g| g.capabilities_json())
}

/// Gizmo type names compiled into this module.
#[wasm_bindgen]
pub fn gizmo_types() -> Vec<String> {
    let mut out: Vec<&str> = Vec::new();
    #[cfg(feature = "player")]
    out.extend(["keyframe-inspector", "fsm", "stepper", "trace-player"]);
    out.into_iter().map(String::from).collect()
}

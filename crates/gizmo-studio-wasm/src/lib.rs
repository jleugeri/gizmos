use std::collections::HashMap;

use gizmo_author::svg_xml::{compile_multilayer_svg, inspect_svg};
use gizmo_author::trace_convert::{ConvertOptions, convert_named_bytes};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

#[derive(Deserialize, Default)]
#[serde(default)]
struct TraceOptsJson {
    time_unit: String,
    max_points: usize,
    signals: Option<Vec<String>>,
    renames: HashMap<String, String>,
    time_col: Option<String>,
    t_start: Option<f64>,
    t_end: Option<f64>,
}

fn compile_multilayer_svg_impl(svg_text: &str) -> Result<String, String> {
    let (svg, keyframes) = compile_multilayer_svg(svg_text)?;
    serde_json::to_string(&serde_json::json!({
        "svg": svg,
        "keyframes": keyframes,
    }))
    .map_err(|e| e.to_string())
}

fn convert_trace_impl(filename: &str, bytes: &[u8], opts_json: &str) -> Result<String, String> {
    let parsed: TraceOptsJson = if opts_json.trim().is_empty() {
        TraceOptsJson::default()
    } else {
        serde_json::from_str(opts_json).map_err(|e| format!("Invalid trace options: {e}"))?
    };
    let opts = ConvertOptions {
        signals: parsed.signals,
        renames: parsed.renames,
        time_col: parsed.time_col,
        t_start: parsed.t_start,
        t_end: parsed.t_end,
        time_unit: if parsed.time_unit.is_empty() {
            "s".into()
        } else {
            parsed.time_unit
        },
        max_points: if parsed.max_points == 0 {
            2000
        } else {
            parsed.max_points
        },
        markers: Vec::new(),
        edge_markers: Vec::new(),
    };
    let trace = convert_named_bytes(filename, bytes, &opts)?;
    trace.to_json_pretty()
}

#[wasm_bindgen]
pub fn compile_multilayer_svg_wasm(svg_text: &str) -> Result<String, JsValue> {
    compile_multilayer_svg_impl(svg_text).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen]
pub fn inspect_svg_wasm(svg_text: &str) -> Result<String, JsValue> {
    let info = inspect_svg(svg_text).map_err(|e| JsValue::from_str(&e))?;
    serde_json::to_string(&info).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
pub fn convert_trace_wasm(
    filename: &str,
    bytes: &[u8],
    opts_json: &str,
) -> Result<String, JsValue> {
    convert_trace_impl(filename, bytes, opts_json).map_err(|e| JsValue::from_str(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_multilayer_svg_and_converts_csv_bytes() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" viewBox="0 0 100 100">
          <g inkscape:groupmode="layer" inkscape:label="base" id="l0">
            <circle id="dot" cx="50" cy="50" r="10" fill="#ff0000" opacity="0.2"/>
          </g>
          <g inkscape:groupmode="layer" inkscape:label="key:active:on=1" id="l1">
            <circle id="dot" cx="50" cy="50" r="10" fill="#00ff00" opacity="1.0"/>
          </g>
        </svg>"##;
        let out: serde_json::Value =
            serde_json::from_str(&compile_multilayer_svg_impl(src).unwrap()).unwrap();
        assert!(out["svg"].as_str().unwrap().contains("id=\"dot\""));
        assert!(out["keyframes"]["keys"]["active"].is_array());

        let csv = b"time,v(x)\n0.0,0.0\n1e-9,1.0\n";
        let trace_json =
            convert_trace_impl("sim.csv", csv, r#"{"time_unit":"ns"}"#).unwrap();
        let trace: serde_json::Value = serde_json::from_str(&trace_json).unwrap();
        assert_eq!(trace["time_unit"], "ns");
        assert_eq!(trace["channels"][0]["id"], "v_x");
    }
}

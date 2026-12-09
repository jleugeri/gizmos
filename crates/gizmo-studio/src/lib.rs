//! Gizmo Studio's Rust backend: the built-in [`Plugin`]s and the registry Studio's UI talks to.
//!
//! The same registry runs natively behind `gizmo studio` (`GET /api/plugins`,
//! `POST /api/call/<plugin>/<op>`, `POST /api/generate/<editor>`) and as WASM in the hosted Studio
//! (`describe()`, `call()`, `generate()`), so
//! the UI calls one interface either way (`web/studio/backend.js`).

use gizmo_author::svg_xml::{compile_multilayer_svg, inspect_svg};
use gizmo_plugin::{
    ChannelReq, GenerateCtx, GeneratedFile, GizmoType, Issue, OpInfo, Plugin, Registry, Role,
    SourceSpec, ViewReq,
};
use serde_json::{Value, json};

/// The plugins this Studio build includes: the layered-SVG instance editor, the tabs for the
/// built-in view kinds, and (by Cargo feature, all on by default) the tabs for the engines.
/// A site that wants other plugins composes its own registry the same way.
pub fn builtin_registry() -> Registry {
    let mut reg = Registry::new();
    reg.register(LayeredSvg)
        .register(gizmo_views_studio::BASIC_VIEWS)
        .register(gizmo_views_studio::NAV);
    #[cfg(feature = "player")]
    reg.register(gizmo_player::plugin::PlayerEngines)
        .register(gizmo_player_studio::FSM)
        .register(gizmo_player_studio::KEYFRAME_INSPECTOR)
        .register(gizmo_player_studio::TracePlayer);
    reg
}

fn text(data: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(data).map_err(|e| format!("input is not UTF-8: {e}"))
}

// ---------------------------------------------------------------------------
// layered-svg: `view.src.svg` (Inkscape layers `key:<name>[:<stop>]=<coord>`) → view.svg + keyframes
// ---------------------------------------------------------------------------

/// The layered-SVG editor: an instance editor for any engine with an `svg` view.
pub struct LayeredSvg;

impl LayeredSvg {
    /// `(view.svg, keyframes.json)` as written to a view folder.
    pub fn compile(src: &str) -> Result<(String, String), String> {
        let (svg, kf) = compile_multilayer_svg(src)?;
        Ok((
            svg,
            serde_json::to_string_pretty(&kf).map_err(|e| e.to_string())? + "\n",
        ))
    }
}

impl Plugin for LayeredSvg {
    fn id(&self) -> &str {
        "layered-svg"
    }

    fn label(&self) -> &str {
        "Layered SVG"
    }

    fn roles(&self) -> Vec<Role> {
        vec![Role::InstanceEditor {
            works_on: GizmoType {
                engines: Vec::new(),
                views: vec![ViewReq {
                    role: "drawing".into(),
                    kind: "svg".into(),
                }],
                channels: ChannelReq::Any,
            },
            source: SourceSpec::new(".src.svg", "views/{drawing}/view.src.svg"),
        }]
    }

    fn ops(&self) -> Vec<OpInfo> {
        vec![
            OpInfo::new("compile", "Layered source SVG (data) → { svg, keyframes }"),
            OpInfo::new(
                "inspect",
                "SVG (data) → layers, element ids, filters, duplicate ids",
            ),
        ]
    }

    fn call(&self, op: &str, _args: &Value, data: &[u8]) -> Result<Value, String> {
        match op {
            "compile" => {
                let (svg, kf) = compile_multilayer_svg(text(data)?)?;
                Ok(json!({ "svg": svg, "keyframes": kf }))
            }
            "inspect" => serde_json::to_value(inspect_svg(text(data)?)?).map_err(|e| e.to_string()),
            _ => Err(format!("`layered-svg` has no operation `{op}`")),
        }
    }

    fn generate(&self, source: &[u8], ctx: &GenerateCtx) -> Result<Vec<GeneratedFile>, Vec<Issue>> {
        let slot = ctx
            .roles
            .get("drawing")
            .ok_or_else(|| vec![Issue::new("no view attached to `drawing`")])?;
        let src = text(source).map_err(|e| vec![Issue::new(e)])?;
        let (svg, kf) = Self::compile(src).map_err(|e| vec![Issue::new(e)])?;
        Ok(vec![
            (format!("views/{slot}/view.svg"), svg.into_bytes()),
            (format!("views/{slot}/keyframes.json"), kf.into_bytes()),
        ])
    }
}

/// Studio's own modules a plugin UI may import (as `../../<name>`).
pub const STUDIO_MODULES: &[&str] = &["registry.js", "ui.js", "backend.js", "sources.js"];

/// Check every plugin UI in `reg`: its entry file exists, and each relative import is another
/// file of the same plugin (`./x.js`) or one of [`STUDIO_MODULES`]. Returns how many plugins
/// have a UI, or the problems. Composing crates run it in a test.
pub fn check_plugin_ui(reg: &Registry) -> Result<usize, Vec<String>> {
    let mut errors = Vec::new();
    let mut with_ui = 0;
    for p in reg.plugins() {
        let Some(ui) = p.ui() else { continue };
        with_ui += 1;
        let names: Vec<&str> = ui.files.iter().map(|(n, _)| *n).collect();
        if !names.contains(&ui.entry) {
            errors.push(format!("{}: entry {} missing", p.id(), ui.entry));
        }
        for (name, text) in ui.files {
            for line in text.lines().filter(|l| l.starts_with("import ")) {
                let spec = line.rsplit(['\'', '"']).nth(1).unwrap_or("");
                let ok = match (spec.strip_prefix("./"), spec.strip_prefix("../../")) {
                    (Some(f), _) => names.contains(&f),
                    (_, Some(f)) => STUDIO_MODULES.contains(&f),
                    _ => false,
                };
                if !ok {
                    errors.push(format!("{}/{name}: unresolved import `{spec}`", p.id()));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(with_ui)
    } else {
        Err(errors)
    }
}

// ---------------------------------------------------------------------------
// WASM bindings (hosted Studio)
// ---------------------------------------------------------------------------

/// A Studio's WASM module over the registry `$registry()` returns. It is both
/// - the backend of the hosted Studio: `describe()`, `call(path, args_json, data)`,
///   `generate(editor, args_json, source)`; and
/// - the engine module for every engine the plugins provide: `gizmo_types()`,
///   `gizmo_capabilities(type)`, `create_gizmo(type, view, canvas)`, so Studio previews every
///   engine from this one module.
///
/// The crate that assembles a Studio (e.g. gizmos' `studio/`) calls
/// `gizmo_studio::wasm_backend!(crate::registry);` in a `cdylib` that also depends on
/// `wasm-bindgen` and `wasm-bindgen-futures` (target `wasm32`).
#[macro_export]
macro_rules! wasm_backend {
    ($registry:expr) => {
        #[cfg(target_arch = "wasm32")]
        mod __gizmo_studio_backend {
            use std::sync::OnceLock;

            use wasm_bindgen::prelude::*;
            use $crate::__private::{Registry, serde_json};

            fn registry() -> &'static Registry {
                static REG: OnceLock<Registry> = OnceLock::new();
                REG.get_or_init($registry)
            }

            /// Engine ids this module creates.
            #[wasm_bindgen]
            pub fn gizmo_types() -> Vec<String> {
                registry().engine_ids()
            }

            /// Capabilities JSON of an engine, without mounting it.
            #[wasm_bindgen]
            pub fn gizmo_capabilities(name: String) -> Option<String> {
                registry()
                    .create_gizmo(&name)
                    .and_then(|g| g.capabilities_json())
            }

            /// Create a gizmo of engine `name` (pure-SVG engines; `canvas` is unused).
            #[wasm_bindgen]
            pub async fn create_gizmo(
                name: String,
                _view_id: Option<String>,
                _canvas: Option<$crate::__private::web_sys::HtmlCanvasElement>,
            ) -> Result<$crate::__private::gizmo_core::wasm::GizmoHandle, JsValue> {
                $crate::__private::gizmo_core::wasm::create_svg_gizmo_with(move || {
                    registry()
                        .create_gizmo(&name)
                        .ok_or_else(|| format!("No engine `{name}` in this Studio"))
                })
            }

            /// The installed plugins as JSON (`Registry::describe`).
            #[wasm_bindgen]
            pub fn describe() -> String {
                registry().describe().to_string()
            }

            /// Run instance editor `editor` on a source (`args`: `{ roles }`); returns `{ files }`.
            #[wasm_bindgen]
            pub fn generate(
                editor: &str,
                args_json: &str,
                source: &[u8],
            ) -> Result<String, JsValue> {
                let args: serde_json::Value = serde_json::from_str(args_json)
                    .map_err(|e| JsValue::from_str(&e.to_string()))?;
                registry()
                    .generate_json(editor, &args, source)
                    .map(|v| v.to_string())
                    .map_err(|e| JsValue::from_str(&e))
            }

            /// Call `<plugin>/<op>` with JSON args and a payload; returns the JSON result.
            #[wasm_bindgen]
            pub fn call(path: &str, args_json: &str, data: &[u8]) -> Result<String, JsValue> {
                let args = if args_json.trim().is_empty() {
                    serde_json::Value::Null
                } else {
                    serde_json::from_str(args_json)
                        .map_err(|e| JsValue::from_str(&e.to_string()))?
                };
                registry()
                    .call(path, &args, data)
                    .map(|v| v.to_string())
                    .map_err(|e| JsValue::from_str(&e))
            }
        }
    };
}

#[doc(hidden)]
pub mod __private {
    #[cfg(target_arch = "wasm32")]
    pub use gizmo_core;
    pub use gizmo_plugin::Registry;
    pub use serde_json;
    #[cfg(target_arch = "wasm32")]
    pub use web_sys;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gizmo_plugin::InstanceInfo;

    use super::*;

    const SRC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" viewBox="0 0 100 100">
      <g inkscape:groupmode="layer" inkscape:label="base" id="l0">
        <circle id="dot" cx="50" cy="50" r="10" fill="#ff0000" opacity="0.2"/>
      </g>
      <g inkscape:groupmode="layer" inkscape:label="key:active:on=1" id="l1">
        <circle id="dot" cx="50" cy="50" r="10" fill="#00ff00" opacity="1.0"/>
      </g>
    </svg>"##;

    #[test]
    fn plugin_ui_files_are_complete() {
        assert_eq!(check_plugin_ui(&builtin_registry()), Ok(5));
    }

    #[test]
    fn builtin_calls() {
        let reg = builtin_registry();
        let out = reg
            .call("layered-svg/compile", &Value::Null, SRC.as_bytes())
            .unwrap();
        assert!(out["svg"].as_str().unwrap().contains("id=\"dot\""));
        assert!(out["keyframes"]["keys"]["active"].is_array());

        let csv = b"time,v(x)\n0.0,0.0\n1e-9,1.0\n";
        let args = json!({ "filename": "sim.csv", "time_unit": "ns" });
        let trace = reg.call("trace-player/convert", &args, csv).unwrap();
        assert_eq!(trace["time_unit"], "ns");
        assert_eq!(trace["channels"][0]["id"], "v_x");
        assert!(reg.call("trace-player/convert", &Value::Null, csv).is_err());
    }

    #[test]
    fn layered_svg_generates_into_the_attached_slot() {
        let reg = builtin_registry();
        let inst = InstanceInfo {
            engine_id: "fsm".into(),
            views: vec![
                ("schema".into(), "svg".into()),
                ("nav".into(), "nav".into()),
            ],
            ..Default::default()
        };
        let found = reg.editors_for(&inst);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1["drawing"], ["schema"]);

        let roles = BTreeMap::from([("drawing".to_string(), "schema".to_string())]);
        let files = found[0]
            .0
            .generate(SRC.as_bytes(), &GenerateCtx { roles: &roles })
            .unwrap();
        let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            ["views/schema/view.svg", "views/schema/keyframes.json"]
        );
        assert!(files[1].1.ends_with(b"\n"));
    }
}

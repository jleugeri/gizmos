//! Instance manifest (`gizmo.json`, format version 1), project scaffolding (`gizmo init`),
//! headless native probing (`gizmo probe`) and `.tar` bundling (`gizmo bundle`).
//!
//! A project mirrors the deployed tree:
//!
//! ```text
//! <project>/Cargo.toml, src/, examples/probe.rs    the engine crate (optional)
//! <project>/instances/<slug>/gizmo.json             { version: 1, engine: { id, wasm }, … }
//! <project>/instances/<slug>/engine/config.json     the engine's config ({} = none)
//! <project>/instances/<slug>/views/<slot>/view.svg  svg views: the drawing …
//! <project>/instances/<slug>/views/<slot>/keyframes.json   … and its keyframes
//! ```
//!
//! Files an instance editor generates from a source (`gizmo.json` `sources`) live at the same
//! paths; see `sources.rs`.
//!
//! `gizmo bundle` writes the same `.tar` Gizmo Studio exports: `runtime/`, `engines/<id>/pkg/`
//! and `instances/<slug>/` (plus a standalone `index.html` each), to unpack into a site's gizmo
//! folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::sources::generated_files;
use crate::svg_xml::inspect_svg;

pub const DEFAULT_GIT_URL: &str = "https://github.com/jleugeri/gizmos";
pub const EMBEDDED_GIZMO_CSS: &str = include_str!("../../../web/gizmo.css");
pub const EMBEDDED_GIZMO_HOST_JS: &str = include_str!("../../../web/gizmo-host.js");

/// `gizmo.json` format version this CLI reads and writes.
pub const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GizmoManifest {
    pub version: u32,
    pub engine: EngineRef,
    /// Figure caption (rendered as `<figcaption>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// CSS grid columns for the panel row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_columns: Option<String>,
    /// Initial UI values (`set_ui_value` ids) applied after the views mount.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, f32>,
    pub views: BTreeMap<String, ViewManifest>,
    /// Source files owned by instance editor plugins, and the files they generate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceEntry>,
}

/// One `sources` entry: `editor` (an instance editor plugin) owns `file` and generates
/// `generates` from it; `roles` attaches the editor's view roles to the instance's slots.
/// Paths are relative to the instance folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceEntry {
    pub editor: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub roles: BTreeMap<String, String>,
    pub generates: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineRef {
    /// Gizmo type the WASM module creates (`create_gizmo(id)`).
    pub id: String,
    /// The module's JS glue, relative to the instance folder (`../../engines/<id>/pkg/<file>.js`).
    pub wasm: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ViewManifest {
    /// `svg` | `timeline` | `gpu` | `nav`, or a kind with a viewer registered on the page.
    pub kind: String,
    /// Engine channel this slot shows; defaults to the slot's own id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    /// `nav` views: control markup (`data-ui-value` / `data-action` / `data-readout`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// `nav` views: ordered auto-built items (ids of params, actions or readouts).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<serde_json::Value>,
    /// Further viewer settings (e.g. a gpu view's axis labels).
    #[serde(flatten)]
    pub props: BTreeMap<String, serde_json::Value>,
}

impl ViewManifest {
    pub fn of_kind(kind: &str) -> Self {
        Self {
            kind: kind.to_string(),
            channel: None,
            aspect_ratio: None,
            html: None,
            items: None,
            props: BTreeMap::new(),
        }
    }
}

/// Engine JS glue path for engine `id`, relative to an instance folder.
pub fn engine_wasm_path(id: &str) -> String {
    format!("../../engines/{id}/pkg/{}.js", to_snake(id))
}

/// Read and check an instance's `gizmo.json`.
pub fn read_manifest(instance_dir: &Path) -> Result<GizmoManifest, String> {
    let p = instance_dir.join("gizmo.json");
    let s = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let m: GizmoManifest = serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))?;
    if m.version != FORMAT_VERSION {
        return Err(format!(
            "{}: format version {}, this CLI reads version {FORMAT_VERSION}",
            p.display(),
            m.version
        ));
    }
    Ok(m)
}

/// Instance folders of a project (`instances/<slug>/`, sorted), or `dir` itself when it is one.
pub fn instance_dirs(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    if dir.join("gizmo.json").exists() {
        let canon = dir.canonicalize().map_err(|e| e.to_string())?;
        let slug = canon
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("gizmo")
            .to_string();
        return Ok(vec![(slug, dir.to_path_buf())]);
    }
    let root = dir.join("instances");
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for e in entries.flatten() {
            let p = e.path();
            if p.join("gizmo.json").is_file()
                && let Some(slug) = p.file_name().and_then(|n| n.to_str())
            {
                out.push((slug.to_string(), p.clone()));
            }
        }
    }
    out.sort();
    if out.is_empty() {
        return Err(format!(
            "No instances in `{}` (expected instances/<slug>/gizmo.json)",
            dir.display()
        ));
    }
    Ok(out)
}

pub const EMPTY_KEYFRAMES: &str = "{ \"base\": {}, \"keys\": {} }\n";

/// Standalone page for an instance folder unpacked under `<site>/instances/<slug>/` (the same
/// page Gizmo Studio exports).
pub fn instance_index_html(slug: &str) -> String {
    let title = slug.replace('&', "&amp;").replace('<', "&lt;");
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title}</title>
  <link rel="stylesheet" href="../../runtime/gizmo.css">
  <script type="module" src="../../runtime/gizmo-host.js"></script>
</head>
<body>
  <figure class="gizmo" data-gizmo-src="./"></figure>
</body>
</html>
"#
    )
}

pub fn to_snake(slug: &str) -> String {
    slug.replace('-', "_")
}

pub fn to_pascal(slug: &str) -> String {
    slug.split('-')
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect()
}

pub fn validate_slug(slug: &str) -> Result<(), String> {
    if slug.is_empty() {
        return Err("Gizmo slug cannot be empty".to_string());
    }
    let bytes = slug.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err(format!("Slug `{slug}` must start with a lowercase letter"));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(format!(
            "Slug `{slug}` may only contain lowercase letters, digits, and hyphens"
        ));
    }
    Ok(())
}

fn aspect_from_viewbox(vb: Option<&str>) -> Option<String> {
    let nums: Vec<f32> = vb?
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some(format!(
            "{} / {}",
            nums[2].round() as i32,
            nums[3].round() as i32
        ))
    } else {
        None
    }
}

fn starter_src_svg(title: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"
     xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     viewBox="0 0 320 220">
  <g inkscape:groupmode="layer" inkscape:label="base" id="layer-base">
    <rect id="bg" x="0" y="0" width="320" height="220" fill="#ffffff"/>
    <g id="node" inkscape:label="node" transform="translate(160,110)">
      <circle id="node-body" inkscape:label="node-body" cx="0" cy="0" r="34"
              style="fill:#d3d7cf;stroke:#1e293b;stroke-width:2"/>
    </g>
    <text id="readout" inkscape:label="readout" x="160" y="192" text-anchor="middle"
          fill="#475569" font-family="ui-monospace, monospace" font-size="12">0%</text>
  </g>
  <g inkscape:groupmode="layer" inkscape:label="key:active:on=1" id="layer-active">
    <circle id="node-body-on" inkscape:label="node-body" cx="0" cy="0" r="44"
            style="fill:#26a269;stroke:#0f5132;stroke-width:3"/>
    <text id="readout-on" inkscape:label="readout" x="160" y="192" text-anchor="middle">100%</text>
  </g>
</svg>
<!-- Starter template for {title} -->
"##
    )
}

pub struct InitOptions<'a> {
    pub dir: &'a Path,
    pub slug: &'a str,
    pub mode: &'a str,
    pub git_url: &'a str,
    pub core_path: Option<&'a Path>,
    pub import_svg: Option<&'a Path>,
}

/// Scaffold an engine crate plus one instance, `instances/<slug>/`, that uses it.
pub fn init_project(opts: &InitOptions<'_>) -> Result<Vec<PathBuf>, String> {
    validate_slug(opts.slug)?;
    if !matches!(opts.mode, "svg" | "gpu" | "hybrid") {
        return Err(format!(
            "Invalid mode `{}` (expected svg, gpu, or hybrid)",
            opts.mode
        ));
    }

    let snake = to_snake(opts.slug);
    let pascal = to_pascal(opts.slug);
    let struct_name = format!("{pascal}Gizmo");
    let use_gpu = opts.mode != "svg";
    let inst_dir = opts.dir.join("instances").join(opts.slug);

    std::fs::create_dir_all(opts.dir.join("src")).map_err(|e| format!("mkdir src: {e}"))?;
    std::fs::create_dir_all(opts.dir.join("examples"))
        .map_err(|e| format!("mkdir examples: {e}"))?;
    std::fs::create_dir_all(inst_dir.join("engine")).map_err(|e| format!("mkdir engine: {e}"))?;

    let mut written = Vec::new();

    // 1. Views: a layered drawing (compiled to view.svg + keyframes.json) and/or a GPU canvas.
    let mut views = BTreeMap::new();
    let mut sources = Vec::new();
    let mut key_names: Vec<String> = Vec::new();
    if opts.mode == "svg" || opts.mode == "hybrid" {
        let src_svg_str = if let Some(svg_file) = opts.import_svg {
            std::fs::read_to_string(svg_file)
                .map_err(|e| format!("Failed to read SVG `{}`: {e}", svg_file.display()))?
        } else {
            starter_src_svg(&pascal)
        };
        let (runtime_svg, kf_text) = gizmo_studio::LayeredSvg::compile(&src_svg_str)?;
        let kf_json: serde_json::Value =
            serde_json::from_str(&kf_text).map_err(|e| e.to_string())?;
        if let Some(obj) = kf_json.get("keys").and_then(|k| k.as_object()) {
            key_names.extend(obj.keys().cloned());
        }
        let insp = inspect_svg(&runtime_svg)?;
        let view_dir = inst_dir.join("views").join("main");
        std::fs::create_dir_all(&view_dir).map_err(|e| e.to_string())?;
        for (name, data) in [
            ("view.src.svg", src_svg_str.clone()),
            ("view.svg", runtime_svg),
            ("keyframes.json", kf_text),
        ] {
            let p = view_dir.join(name);
            std::fs::write(&p, data).map_err(|e| e.to_string())?;
            written.push(p);
        }
        sources.push(SourceEntry {
            editor: "layered-svg".into(),
            file: "views/main/view.src.svg".into(),
            roles: BTreeMap::from([("drawing".into(), "main".into())]),
            generates: vec![
                "views/main/keyframes.json".into(),
                "views/main/view.svg".into(),
            ],
        });
        let mut v = ViewManifest::of_kind("svg");
        v.aspect_ratio =
            aspect_from_viewbox(insp.view_box.as_deref()).or_else(|| Some("320 / 220".into()));
        views.insert("main".to_string(), v);
    }
    if use_gpu {
        let mut v = ViewManifest::of_kind("gpu");
        v.aspect_ratio = Some("16 / 10".to_string());
        views.insert(
            if opts.mode == "hybrid" {
                "plot"
            } else {
                "main"
            }
            .to_string(),
            v,
        );
    }
    views.insert("nav".to_string(), ViewManifest::of_kind("nav"));

    // 2. Cargo.toml (Git URL by default, or --core-path override)
    let core_dep_common = if let Some(cp) = opts.core_path {
        format!("path = \"{}\"", cp.display())
    } else {
        format!("git = \"{}\"", opts.git_url)
    };
    let kf_dep = if let Some(cp) = opts.core_path {
        let kf_path = cp
            .parent()
            .map(|p| p.join("gizmo-keyframes"))
            .unwrap_or_else(|| cp.to_path_buf());
        format!("path = \"{}\"", kf_path.display())
    } else {
        format!("git = \"{}\"", opts.git_url)
    };
    let core_features = if use_gpu {
        r#"default-features = false, features = ["gpu"]"#
    } else {
        r#"default-features = false"#
    };
    let wasm_core_features = if use_gpu {
        r#"default-features = false, features = ["gpu", "wasm"]"#
    } else {
        r#"default-features = false, features = ["wasm"]"#
    };

    let cargo_toml = format!(
        r#"[package]
name = "gizmo-{slug}"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
gizmo-core = {{ {core_dep_common}, {core_features} }}
gizmo-keyframes = {{ {kf_dep} }}
serde = {{ version = "1", features = ["derive"] }}
serde_json = "1"

[target.'cfg(target_arch = "wasm32")'.dependencies]
gizmo-core = {{ {core_dep_common}, {wasm_core_features} }}
wasm-bindgen = "0.2"
wasm-bindgen-futures = "0.4"
web-sys = {{ version = "0.3", features = ["HtmlCanvasElement"] }}

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"

[package.metadata.wasm-pack.profile.release]
wasm-opt = false
"#,
        slug = opts.slug,
        kf_dep = kf_dep,
    );
    let cargo_path = opts.dir.join("Cargo.toml");
    std::fs::write(&cargo_path, cargo_toml).map_err(|e| e.to_string())?;
    written.push(cargo_path);

    // 3. src/<snake>.rs
    let primary_key = key_names
        .first()
        .cloned()
        .unwrap_or_else(|| "active".to_string());
    let main_kind = if opts.mode == "gpu" { "gpu" } else { "svg" };
    let gizmo_rs = format!(
        r#"use gizmo_core::{{ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ViewSpec}};
use gizmo_keyframes::{{KeyframeView, State}};

pub struct {struct_name} {{
    time: f32,
    speed: f32,
    amplitude: f32,
    main_view: KeyframeView,
}}

impl Default for {struct_name} {{
    fn default() -> Self {{
        Self::new()
    }}
}}

impl {struct_name} {{
    pub fn new() -> Self {{
        Self {{
            time: 0.0,
            speed: 1.0,
            amplitude: 1.0,
            main_view: KeyframeView::new(),
        }}
    }}

    fn level(&self) -> f32 {{
        (0.5 + 0.5 * (self.time * self.speed * 2.5).sin()) * self.amplitude
    }}
}}

impl Gizmo for {struct_name} {{
    /// What the page's nav bar and Gizmo Studio offer: sliders, buttons, view slots.
    fn capabilities_json(&self) -> Option<String> {{
        Some(
            GizmoCapabilities {{
                views: vec![ViewSpec::new("main", "Main", &["{main_kind}"]), ViewSpec::nav()],
                params: vec![
                    ParamSpec::float("speed", "Speed", 0.0, 4.0, 0.1, "", 1.0),
                    ParamSpec::float("amplitude", "Amplitude", 0.0, 1.0, 0.05, "", 1.0),
                ],
                actions: vec![ActionSpec::new("reset", "Reset")],
                readouts: vec![],
            }}
            .to_json(),
        )
    }}

    fn set_ui_value(&mut self, name: &str, value: f32) {{
        match name {{
            "speed" => self.speed = value.clamp(0.0, 4.0),
            "amplitude" => self.amplitude = value.clamp(0.0, 1.0),
            _ => {{}}
        }}
    }}

    fn get_ui_value(&self, name: &str) -> Option<f32> {{
        match name {{
            "speed" => Some(self.speed),
            "amplitude" => Some(self.amplitude),
            _ => None,
        }}
    }}

    fn action(&mut self, name: &str) {{
        if name == "reset" {{
            self.time = 0.0;
        }}
    }}

    fn step(&mut self, dt: f32) {{
        self.time += dt;
    }}

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {{
        if view_id == "main" {{
            self.main_view.configure(config)
        }} else {{
            Ok(None)
        }}
    }}

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {{
        if view_id != "main" {{
            return None;
        }}
        let mut st = State::new();
        st.set("{primary_key}", self.level());
        self.main_view.poll(&st, force)
    }}
}}
"#
    );
    let gizmo_rs_path = opts.dir.join("src").join(format!("{snake}.rs"));
    std::fs::write(&gizmo_rs_path, gizmo_rs).map_err(|e| e.to_string())?;
    written.push(gizmo_rs_path);

    // 4. src/lib.rs
    let lib_rs = if use_gpu {
        format!(
            r#"pub mod {snake};

pub use {snake}::{struct_name};

#[cfg(target_arch = "wasm32")]
mod wasm_entry {{
    use gizmo_core::wasm::{{GizmoHandle, create_gizmo_with, create_svg_gizmo_with}};
    use wasm_bindgen::prelude::*;

    use crate::{struct_name};

    /// Gizmo types this module creates (Gizmo Studio lists them as engines).
    #[wasm_bindgen]
    pub fn gizmo_types() -> Vec<String> {{
        vec!["{slug}".to_string()]
    }}

    #[wasm_bindgen]
    pub async fn create_gizmo(
        name: String,
        view_id: Option<String>,
        canvas: Option<web_sys::HtmlCanvasElement>,
    ) -> Result<GizmoHandle, JsValue> {{
        match name.as_str() {{
            "{slug}" => match canvas {{
                Some(c) => {{
                    let vid = view_id.unwrap_or_else(|| "main".to_string());
                    create_gizmo_with(vid, c, |_gpu| Ok(Box::new({struct_name}::new()))).await
                }}
                None => create_svg_gizmo_with(|| Ok(Box::new({struct_name}::new()))),
            }},
            other => Err(JsValue::from_str(&format!("Unknown gizmo '{{other}}'"))),
        }}
    }}
}}
"#,
            slug = opts.slug,
        )
    } else {
        format!(
            r#"pub mod {snake};

pub use {snake}::{struct_name};

#[cfg(target_arch = "wasm32")]
mod wasm_entry {{
    use gizmo_core::wasm::{{GizmoHandle, create_svg_gizmo_with}};
    use wasm_bindgen::prelude::*;

    use crate::{struct_name};

    /// Gizmo types this module creates (Gizmo Studio lists them as engines).
    #[wasm_bindgen]
    pub fn gizmo_types() -> Vec<String> {{
        vec!["{slug}".to_string()]
    }}

    #[wasm_bindgen]
    pub async fn create_gizmo(
        name: String,
        _view_id: Option<String>,
        _canvas: Option<web_sys::HtmlCanvasElement>,
    ) -> Result<GizmoHandle, JsValue> {{
        match name.as_str() {{
            "{slug}" => create_svg_gizmo_with(|| Ok(Box::new({struct_name}::new()))),
            other => Err(JsValue::from_str(&format!("Unknown gizmo '{{other}}'"))),
        }}
    }}
}}
"#,
            slug = opts.slug,
        )
    };
    let lib_path = opts.dir.join("src/lib.rs");
    std::fs::write(&lib_path, lib_rs).map_err(|e| e.to_string())?;
    written.push(lib_path);

    // 5. examples/probe.rs (native headless probe invoked by `gizmo probe`)
    let probe_rs = format!(
        r#"//! Headless native probe binary invoked by `gizmo probe`. Never included in WASM builds.

use std::env;
use std::fs;

use gizmo_core::Gizmo;
use gizmo_{snake}::{struct_name};

fn main() {{
    let args: Vec<String> = env::args().skip(1).collect();
    let mut gizmo = {struct_name}::new();
    let mut view_id = "main".to_string();
    let mut step_dt = 0.0f32;
    let mut steps = 1usize;
    let mut kf_path: Option<String> = None;

    let mut i = 0;
    while i < args.len() {{
        match args[i].as_str() {{
            "--config" if i + 1 < args.len() => {{
                let txt = fs::read_to_string(&args[i + 1]).expect("read config");
                gizmo.load_config(&txt).expect("load_config");
                i += 2;
            }}
            "--ui" if i + 1 < args.len() => {{
                if let Some((k, v)) = args[i + 1].split_once('=') {{
                    gizmo.set_ui_value(k, v.parse().expect("valid f32"));
                }}
                i += 2;
            }}
            "--action" if i + 1 < args.len() => {{
                gizmo.action(&args[i + 1]);
                i += 2;
            }}
            "--step" if i + 1 < args.len() => {{
                step_dt = args[i + 1].parse().expect("valid dt");
                i += 2;
            }}
            "--steps" if i + 1 < args.len() => {{
                steps = args[i + 1].parse().expect("valid steps");
                i += 2;
            }}
            "--view" if i + 1 < args.len() => {{
                view_id = args[i + 1].clone();
                i += 2;
            }}
            "--keyframes" if i + 1 < args.len() => {{
                kf_path = Some(args[i + 1].clone());
                i += 2;
            }}
            _ => i += 1,
        }}
    }}

    if let Some(path) = kf_path {{
        let kf_str = fs::read_to_string(&path).expect("read keyframes");
        gizmo.configure_view(&view_id, &kf_str).expect("configure_view");
    }}

    if step_dt > 0.0 {{
        for _ in 0..steps {{
            gizmo.step(step_dt);
        }}
    }}

    let view_patch: serde_json::Value = gizmo
        .poll_view(&view_id, true)
        .and_then(|p| serde_json::from_str(&p).ok())
        .unwrap_or(serde_json::Value::Null);

    let out = serde_json::json!({{
        "view": view_id,
        "patch": view_patch,
    }});
    println!("{{}}", serde_json::to_string_pretty(&out).unwrap());
}}
"#
    );
    let probe_path = opts.dir.join("examples/probe.rs");
    std::fs::write(&probe_path, probe_rs).map_err(|e| e.to_string())?;
    written.push(probe_path);

    // 6. The instance: gizmo.json and an empty engine config.
    let manifest = GizmoManifest {
        version: FORMAT_VERSION,
        engine: EngineRef {
            id: opts.slug.to_string(),
            wasm: engine_wasm_path(opts.slug),
        },
        caption: Some(format!("{pascal} interactive figure.")),
        panel_columns: None,
        values: BTreeMap::new(),
        views,
        sources,
    };
    let manifest_path = inst_dir.join("gizmo.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;
    written.push(manifest_path);
    let cfg_path = inst_dir.join("engine/config.json");
    std::fs::write(&cfg_path, "{}\n").map_err(|e| e.to_string())?;
    written.push(cfg_path);

    let gitignore_path = opts.dir.join(".gitignore");
    if !gitignore_path.exists() {
        std::fs::write(
            &gitignore_path,
            "/target/\n/.gizmo-preview-pkg/\n/pkg/\n/dist/\n",
        )
        .map_err(|e| e.to_string())?;
        written.push(gitignore_path);
    }

    Ok(written)
}

pub fn find_wasm_js_in_dir(pkg_dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(pkg_dir).ok()?;
    for e in entries.flatten() {
        let fname = e.file_name();
        let Some(s) = fname.to_str() else {
            continue;
        };
        if s.ends_with(".js") && !s.ends_with("_bg.js") {
            return Some(s.to_string());
        }
    }
    None
}

/// Compile a project's engine in fast `--dev` mode into `<project>/.gizmo-preview-pkg` (named
/// after engine `engine_id`) for live preview.
pub fn build_dev_wasm(project_dir: &Path, engine_id: &str) -> Result<(String, u128), String> {
    if !project_dir.join("Cargo.toml").exists() {
        return Err(format!(
            "No `Cargo.toml` found in `{}` — cannot compile WASM.",
            project_dir.display()
        ));
    }
    let out_dir = project_dir.join(".gizmo-preview-pkg");
    let t0 = std::time::Instant::now();
    let output = Command::new("wasm-pack")
        .args(["build", "--target", "web", "--dev", "--out-name"])
        .arg(to_snake(engine_id))
        .arg("--out-dir")
        .arg(&out_dir)
        .current_dir(project_dir)
        .output()
        .map_err(|e| format!("Failed to invoke `wasm-pack`: {e} (is wasm-pack installed?)"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let combined = format!("{stderr}\n{stdout}").trim().to_string();
        return Err(combined);
    }

    let js_name = find_wasm_js_in_dir(&out_dir)
        .ok_or_else(|| "wasm-pack succeeded but no `.js` entry file was produced".to_string())?;
    Ok((js_name, t0.elapsed().as_millis()))
}

pub struct TarBundleOptions {
    /// Skip building the engine (ship the instances and runtime only).
    pub skip_wasm: bool,
}

/// What goes into a project archive besides the instances.
pub struct EntryOptions<'a> {
    /// Add `runtime/{gizmo-host.js, gizmo.css}`.
    pub runtime: bool,
    /// The project's engine, built: `(engine id, wasm-pack output dir)`; its `.js` and
    /// `_bg.wasm` become `engines/<id>/pkg/`, and every instance points at them.
    pub engine: Option<(&'a str, &'a Path)>,
}

/// The files of a project in the deployed layout (the layout Gizmo Studio exports):
/// `instances/<slug>/{gizmo.json, engine/…, views/<slot>/…, sources, index.html}`, with generated
/// files regenerated from their sources, plus the runtime and engine if asked.
pub fn project_entries(
    dir: &Path,
    opts: &EntryOptions<'_>,
) -> Result<Vec<crate::tarball::Entry>, String> {
    let instances = instance_dirs(dir)?;
    let mut manifests = Vec::new();
    for (slug, p) in &instances {
        manifests.push((slug.clone(), p.clone(), read_manifest(p)?));
    }
    let engine_id = manifests[0].2.engine.id.clone();
    if let Some((slug, _, m)) = manifests.iter().find(|(_, _, m)| m.engine.id != engine_id) {
        return Err(format!(
            "Instance `{slug}` uses engine `{}`, the others `{engine_id}`: a project has one engine",
            m.engine.id
        ));
    }

    let mut out: Vec<crate::tarball::Entry> = Vec::new();
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    if opts.runtime {
        out.push((
            "runtime/gizmo-host.js".into(),
            EMBEDDED_GIZMO_HOST_JS.as_bytes().to_vec(),
        ));
        out.push((
            "runtime/gizmo.css".into(),
            EMBEDDED_GIZMO_CSS.as_bytes().to_vec(),
        ));
    }
    if let Some((id, pkg_dir)) = opts.engine {
        let snake = to_snake(id);
        for name in [format!("{snake}.js"), format!("{snake}_bg.wasm")] {
            out.push((
                format!("engines/{id}/pkg/{name}"),
                read(&pkg_dir.join(&name))?,
            ));
        }
    }

    for (slug, inst_dir, mut m) in manifests {
        let base = format!("instances/{slug}");
        if let Some((id, _)) = opts.engine {
            m.engine.wasm = engine_wasm_path(id);
        }
        out.push((
            format!("{base}/gizmo.json"),
            (serde_json::to_string_pretty(&m).unwrap() + "\n").into_bytes(),
        ));
        // engine/ and views/<slot>/: every file; sources; then generated files, fresh from their
        // sources where the editor is installed.
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut dirs = vec!["engine".to_string()];
        dirs.extend(m.views.keys().map(|slot| format!("views/{slot}")));
        for d in dirs {
            for p in files_in(&inst_dir.join(&d)) {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                files.insert(format!("{d}/{name}"), read(&p)?);
            }
        }
        for src in &m.sources {
            if !crate::sources::safe_instance_path(&src.file) {
                return Err(format!("{slug}: unsafe source path `{}`", src.file));
            }
            files.insert(src.file.clone(), read(&inst_dir.join(&src.file))?);
        }
        let (generated, errors) = generated_files(&inst_dir, &m);
        if let Some(e) = errors.first() {
            return Err(format!("{slug}: {e}"));
        }
        files.extend(generated);
        files
            .entry("engine/config.json".into())
            .or_insert_with(|| b"{}\n".to_vec());
        for (slot, v) in &m.views {
            if v.kind == "svg" {
                if !files.contains_key(&format!("views/{slot}/view.svg")) {
                    return Err(format!("{slug}: svg view `{slot}` has no view.svg"));
                }
                files
                    .entry(format!("views/{slot}/keyframes.json"))
                    .or_insert_with(|| EMPTY_KEYFRAMES.as_bytes().to_vec());
            }
        }
        out.extend(
            files
                .into_iter()
                .map(|(rel, data)| (format!("{base}/{rel}"), data)),
        );
        out.push((
            format!("{base}/index.html"),
            instance_index_html(&slug).into_bytes(),
        ));
    }
    Ok(out)
}

/// Regular files directly inside `dir` (sorted; none if it does not exist).
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Build a `.tar` to unpack into a site's gizmo folder: the runtime, the engine (built with
/// `wasm-pack` + `wasm-opt` when the project has a `Cargo.toml`), and every instance.
pub fn bundle_tar(dir: &Path, tar_path: &Path, opts: &TarBundleOptions) -> Result<Vec<u8>, String> {
    let engine_id = {
        let (_, first) = instance_dirs(dir)?.into_iter().next().unwrap();
        read_manifest(&first)?.engine.id
    };
    let build = !opts.skip_wasm && dir.join("Cargo.toml").exists();
    let pkg_dir = std::env::temp_dir().join(format!("gizmo-bundle-pkg-{}", std::process::id()));
    if build {
        let _ = std::fs::remove_dir_all(&pkg_dir);
        let status = Command::new("wasm-pack")
            .args(["build", "--target", "web", "--release", "--out-name"])
            .arg(to_snake(&engine_id))
            .arg("--out-dir")
            .arg(&pkg_dir)
            .current_dir(dir)
            .status()
            .map_err(|e| format!("Failed to invoke `wasm-pack`: {e}"))?;
        if !status.success() {
            return Err("`wasm-pack build` failed".to_string());
        }
        let wasm = pkg_dir.join(format!("{}_bg.wasm", to_snake(&engine_id)));
        let _ = Command::new("wasm-opt")
            .args([
                "-Oz",
                "--enable-bulk-memory",
                "--enable-nontrapping-float-to-int",
                "--enable-sign-ext",
                "--enable-mutable-globals",
                "--enable-reference-types",
                "--enable-multivalue",
                "-o",
            ])
            .arg(&wasm)
            .arg(&wasm)
            .status();
    }
    let entries = project_entries(
        dir,
        &EntryOptions {
            runtime: true,
            engine: build.then_some((engine_id.as_str(), pkg_dir.as_path())),
        },
    );
    let _ = std::fs::remove_dir_all(&pkg_dir);
    let bytes = crate::tarball::write(&entries?)?;
    if let Some(parent) = tar_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(tar_path, &bytes).map_err(|e| format!("{}: {e}", tar_path.display()))?;
    Ok(bytes)
}

/// Run the project's native `examples/probe.rs` via `cargo run --quiet --example probe -- ...`.
pub fn run_probe(dir: &Path, probe_args: &[String]) -> Result<String, String> {
    if !dir.join("examples/probe.rs").exists() {
        return Err(format!(
            "No `examples/probe.rs` found in `{}` (projects created by `gizmo init` include one automatically)",
            dir.display()
        ));
    }
    let output = Command::new("cargo")
        .args(["run", "--quiet", "--example", "probe", "--"])
        .args(probe_args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("Failed to invoke `cargo run --example probe`: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "`gizmo probe` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("Non-UTF8 probe output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gizmo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn rejects_old_manifests() {
        let d = tmp("old-manifest");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("gizmo.json"),
            r#"{"version":1,"engine":{"id":"x","wasm":"a.js"},"views":{},"scenarios":{}}"#,
        )
        .unwrap();
        assert!(read_manifest(&d).unwrap_err().contains("scenarios"));
        std::fs::write(
            d.join("gizmo.json"),
            r#"{"version":0,"engine":{"id":"x","wasm":"a.js"},"views":{}}"#,
        )
        .unwrap();
        assert!(read_manifest(&d).unwrap_err().contains("version 0"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bundle_tar_writes_the_studio_layout() {
        let d = tmp("tar");
        let inst = d.join("instances/fig");
        std::fs::create_dir_all(inst.join("views/main")).unwrap();
        std::fs::create_dir_all(inst.join("views/nav")).unwrap();
        std::fs::write(
            inst.join("gizmo.json"),
            r#"{"version":1,"engine":{"id":"demo","wasm":"../../engines/demo/pkg/demo.js"},
                "views":{"main":{"kind":"svg","aspect_ratio":"1 / 1"},"nav":{"kind":"nav"}}}"#,
        )
        .unwrap();
        std::fs::write(inst.join("views/main/view.svg"), "<svg/>").unwrap();

        let out = d.join("out.tar");
        let bytes = bundle_tar(&d, &out, &TarBundleOptions { skip_wasm: true }).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for path in [
            "runtime/gizmo-host.js",
            "runtime/gizmo.css",
            "instances/fig/gizmo.json",
            "instances/fig/engine/config.json",
            "instances/fig/views/main/view.svg",
            "instances/fig/views/main/keyframes.json",
            "instances/fig/index.html",
        ] {
            assert!(text.contains(path), "missing {path}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn init_scaffolds_an_instance_that_validates() {
        let d = tmp("init");
        init_project(&InitOptions {
            dir: &d,
            slug: "blinky",
            mode: "svg",
            git_url: DEFAULT_GIT_URL,
            core_path: None,
            import_svg: None,
        })
        .unwrap();
        let m = read_manifest(&d.join("instances/blinky")).unwrap();
        assert_eq!(m.engine.wasm, "../../engines/blinky/pkg/blinky.js");
        let rep = crate::validate::validate_project_dir(&d, false);
        assert!(rep.ok, "{:?}", rep.errors);
        let _ = std::fs::remove_dir_all(&d);
    }
}

//! Project manifest (`gizmo.json`), scaffolding (`gizmo init`), headless native probing (`gizmo probe`),
//! embed HTML generation, and drop-in folder / `.zip` bundling (`gizmo bundle`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::svg_xml::{compile_multilayer_svg, inspect_svg};
use crate::zip::ZipWriter;

pub const DEFAULT_GIT_URL: &str = "https://github.com/jleugeri/gizmos";
pub const EMBEDDED_GIZMO_CSS: &str = include_str!("../../../web/gizmo.css");
pub const EMBEDDED_GIZMO_HOST_JS: &str = include_str!("../../../web/gizmo-host.js");

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GizmoManifest {
    pub name: String,
    pub slug: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    #[serde(default)]
    pub views: BTreeMap<String, ViewManifest>,
    #[serde(default)]
    pub controls: Vec<ControlManifest>,
    #[serde(default)]
    pub actions: Vec<ActionManifest>,
}

fn default_mode() -> String {
    "svg".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ViewManifest {
    #[serde(default = "default_view_kind")]
    pub kind: String, // "svg" | "gpu"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_svg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyframes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
}

fn default_view_kind() -> String {
    "svg".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlManifest {
    pub name: String,
    pub label: String,
    #[serde(default = "default_control_kind")]
    pub kind: String, // "range"
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

fn default_control_kind() -> String {
    "range".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActionManifest {
    pub name: String,
    pub label: String,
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
        Some(format!("{} / {}", nums[2].round() as i32, nums[3].round() as i32))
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

    std::fs::create_dir_all(opts.dir.join("src")).map_err(|e| format!("mkdir src: {e}"))?;
    std::fs::create_dir_all(opts.dir.join("examples")).map_err(|e| format!("mkdir examples: {e}"))?;
    std::fs::create_dir_all(opts.dir.join("assets")).map_err(|e| format!("mkdir assets: {e}"))?;

    let mut written = Vec::new();

    // 1. SVG + keyframes assets
    let mut views = BTreeMap::new();
    let mut key_names: Vec<String> = Vec::new();
    if opts.mode == "svg" || opts.mode == "hybrid" {
        let src_svg_str = if let Some(svg_file) = opts.import_svg {
            std::fs::read_to_string(svg_file)
                .map_err(|e| format!("Failed to read SVG `{}`: {e}", svg_file.display()))?
        } else {
            starter_src_svg(&pascal)
        };

        let src_rel = format!("assets/{}.src.svg", opts.slug);
        let svg_rel = format!("assets/{}.svg", opts.slug);
        let kf_rel = format!("assets/{}.keyframes.json", opts.slug);

        let (runtime_svg, kf_json) = compile_multilayer_svg(&src_svg_str)?;
        if let Some(obj) = kf_json.get("keys").and_then(|k| k.as_object()) {
            key_names.extend(obj.keys().cloned());
        }
        let insp = inspect_svg(&runtime_svg)?;
        let aspect = aspect_from_viewbox(insp.view_box.as_deref()).or_else(|| Some("320 / 220".into()));

        std::fs::write(opts.dir.join(&src_rel), &src_svg_str).map_err(|e| e.to_string())?;
        std::fs::write(opts.dir.join(&svg_rel), &runtime_svg).map_err(|e| e.to_string())?;
        std::fs::write(
            opts.dir.join(&kf_rel),
            serde_json::to_string_pretty(&kf_json).unwrap() + "\n",
        )
        .map_err(|e| e.to_string())?;
        written.push(opts.dir.join(&src_rel));
        written.push(opts.dir.join(&svg_rel));
        written.push(opts.dir.join(&kf_rel));

        views.insert(
            "main".to_string(),
            ViewManifest {
                kind: "svg".to_string(),
                svg: Some(svg_rel),
                src_svg: Some(src_rel),
                keyframes: Some(kf_rel),
                aspect_ratio: aspect,
            },
        );
    }
    if use_gpu {
        let view_key = if opts.mode == "hybrid" { "plot" } else { "main" };
        views.insert(
            view_key.to_string(),
            ViewManifest {
                kind: "gpu".to_string(),
                svg: None,
                src_svg: None,
                keyframes: None,
                aspect_ratio: Some("16 / 10".to_string()),
            },
        );
    }

    // 2. Cargo.toml (Git URL by default, or --core-path override)
    let core_dep_common = if let Some(cp) = opts.core_path {
        format!("path = \"{}\"", cp.display())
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
    );
    let cargo_path = opts.dir.join("Cargo.toml");
    std::fs::write(&cargo_path, cargo_toml).map_err(|e| e.to_string())?;
    written.push(cargo_path);

    // 3. src/<snake>.rs
    let primary_key = key_names
        .first()
        .cloned()
        .unwrap_or_else(|| "active".to_string());
    let gizmo_rs = format!(
        r#"use gizmo_core::{{Gizmo, State, metrics_json}};

pub struct {struct_name} {{
    time: f32,
    speed: f32,
    amplitude: f32,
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
        }}
    }}

    fn level(&self) -> f32 {{
        (0.5 + 0.5 * (self.time * self.speed * 2.5).sin()) * self.amplitude
    }}
}}

impl Gizmo for {struct_name} {{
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

    fn state(&self, view_id: &str) -> Option<State> {{
        if view_id != "main" {{
            return None;
        }}
        let mut st = State::new();
        st.set("{primary_key}", self.level());
        Some(st)
    }}

    fn metrics(&self) -> Option<String> {{
        let t = format!("{{:.2}} s", self.time);
        let lvl = format!("{{:.0}}%", self.level() * 100.0);
        Some(metrics_json(&[("Time", &t), ("Level", &lvl)]))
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

use gizmo_core::{{Gizmo, Keyframes, KeyQuery}};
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

    if step_dt > 0.0 {{
        for _ in 0..steps {{
            gizmo.step(step_dt);
        }}
    }}

    let state = gizmo.state(&view_id);
    let state_json: Vec<serde_json::Value> = state
        .as_ref()
        .map(|s| {{
            s.entries
                .iter()
                .map(|e| match &e.query {{
                    KeyQuery::At(c) => serde_json::json!({{ "key": e.key, "coord": c, "weight": e.weight }}),
                    KeyQuery::Between {{ from, to, t }} => serde_json::json!({{ "key": e.key, "from": from, "to": to, "t": t, "weight": e.weight }}),
                }})
                .collect()
        }})
        .unwrap_or_default();

    let frame_json = if let Some(path) = kf_path {{
        let kf_str = fs::read_to_string(&path).expect("read keyframes");
        let kf = Keyframes::from_json(&kf_str).expect("parse keyframes");
        let mut frame = kf.base.clone();
        if let Some(st) = state.as_ref() {{
            kf.eval_into(st, &mut frame);
        }}
        let mut map = serde_json::Map::new();
        for (k, v) in frame.iter() {{
            map.insert(k.to_string(), v.to_json());
        }}
        serde_json::Value::Object(map)
    }} else {{
        serde_json::Value::Null
    }};

    let metrics: serde_json::Value = gizmo
        .metrics()
        .and_then(|m| serde_json::from_str(&m).ok())
        .unwrap_or(serde_json::Value::Null);

    let out = serde_json::json!({{
        "view": view_id,
        "state": state_json,
        "frame": frame_json,
        "metrics": metrics,
    }});
    println!("{{}}", serde_json::to_string_pretty(&out).unwrap());
}}
"#
    );
    let probe_path = opts.dir.join("examples/probe.rs");
    std::fs::write(&probe_path, probe_rs).map_err(|e| e.to_string())?;
    written.push(probe_path);

    // 6. gizmo.json manifest
    let manifest = GizmoManifest {
        name: pascal.clone(),
        slug: opts.slug.to_string(),
        mode: opts.mode.to_string(),
        caption: format!("{pascal} interactive figure."),
        config: None,
        views,
        controls: vec![
            ControlManifest {
                name: "speed".into(),
                label: "Speed".into(),
                kind: "range".into(),
                min: 0.0,
                max: 4.0,
                step: 0.1,
                value: 1.0,
                unit: None,
            },
            ControlManifest {
                name: "amplitude".into(),
                label: "Amplitude".into(),
                kind: "range".into(),
                min: 0.0,
                max: 1.0,
                step: 0.05,
                value: 1.0,
                unit: None,
            },
        ],
        actions: vec![
            ActionManifest {
                name: "pause".into(),
                label: "Pause".into(),
            },
            ActionManifest {
                name: "reset".into(),
                label: "Reset".into(),
            },
        ],
    };
    let manifest_path = opts.dir.join("gizmo.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;
    written.push(manifest_path);

    let gitignore_path = opts.dir.join(".gitignore");
    if !gitignore_path.exists() {
        std::fs::write(&gitignore_path, "/target/\n/.gizmo-preview-pkg/\n/pkg/\n/dist/\n")
            .map_err(|e| e.to_string())?;
        written.push(gitignore_path);
    }

    Ok(written)
}

/// Generate a clean, ready-to-paste blog embed HTML snippet for `manifest`.
pub fn render_embed_html(manifest: &GizmoManifest, base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let prefix = if base.is_empty() {
        String::new()
    } else {
        format!("{base}/")
    };
    let gid = format!("{}#fig1", manifest.slug);

    let mut views_json = serde_json::Map::new();
    for (vname, v) in &manifest.views {
        if v.kind == "svg" {
            let mut obj = serde_json::Map::new();
            if let Some(svg) = &v.svg {
                obj.insert("svg".into(), serde_json::json!(format!("{prefix}{svg}")));
            }
            if let Some(kf) = &v.keyframes {
                obj.insert("keyframes".into(), serde_json::json!(format!("{prefix}{kf}")));
            }
            views_json.insert(vname.clone(), serde_json::Value::Object(obj));
        }
    }

    let mut m_obj = serde_json::Map::new();
    if let Some(cfg) = &manifest.config {
        m_obj.insert("config".into(), serde_json::json!(format!("{prefix}{cfg}")));
    }
    m_obj.insert("views".into(), serde_json::Value::Object(views_json));
    let manifest_json = serde_json::to_string_pretty(&serde_json::Value::Object(m_obj)).unwrap();

    let mut panels = String::new();
    for (vname, v) in &manifest.views {
        let ratio = v
            .aspect_ratio
            .as_deref()
            .map(|r| format!(" style=\"aspect-ratio: {r};\""))
            .unwrap_or_default();
        if v.kind == "gpu" {
            panels.push_str(&format!(
                "    <div class=\"gizmo-stage\"{ratio} data-gizmo=\"{gid}\" data-view=\"{vname}\"><canvas class=\"gizmo-canvas\"></canvas></div>\n"
            ));
        } else {
            panels.push_str(&format!(
                "    <div class=\"gizmo-panel\"{ratio} data-gizmo=\"{gid}\" data-view=\"{vname}\"></div>\n"
            ));
        }
    }

    let mut controls = String::new();
    for c in &manifest.controls {
        let unit = c
            .unit
            .as_deref()
            .map(|u| format!(" data-unit=\"{u}\""))
            .unwrap_or_default();
        controls.push_str(&format!(
            "    <label>{} <input type=\"range\" data-ui-value=\"{}\"{unit} min=\"{}\" max=\"{}\" step=\"{}\" value=\"{}\"></label>\n",
            c.label, c.name, c.min, c.max, c.step, c.value
        ));
    }
    for a in &manifest.actions {
        controls.push_str(&format!(
            "    <button type=\"button\" data-action=\"{}\">{}</button>\n",
            a.name, a.label
        ));
    }

    let noscript = manifest
        .views
        .values()
        .find_map(|v| v.svg.as_ref())
        .map(|svg| {
            format!(
                "  <noscript><p>Interactive figure requires JavaScript.</p><img src=\"{prefix}{svg}\" alt=\"{}\"></noscript>\n",
                manifest.name
            )
        })
        .unwrap_or_default();

    let controls_block = if controls.is_empty() {
        String::new()
    } else {
        format!("  <div class=\"gizmo-controls\" data-gizmo=\"{gid}\">\n{controls}  </div>\n")
    };

    let caption_block = if manifest.caption.is_empty() {
        String::new()
    } else {
        format!("  <figcaption>{}</figcaption>\n", manifest.caption)
    };

    format!(
        "<script type=\"application/json\" data-gizmo=\"{gid}\">\n{manifest_json}\n</script>\n<figure class=\"gizmo\">\n  <div class=\"gizmo-panels\">\n{panels}  </div>\n  <div class=\"gizmo-metrics\" data-gizmo=\"{gid}\"></div>\n{controls_block}{noscript}{caption_block}</figure>\n"
    )
}

/// Render a full standalone HTML preview document that runs `gizmo-host.js` + compiled WASM.
pub fn render_preview_html(
    manifest: &GizmoManifest,
    wasm_js_url: Option<&str>,
    asset_base_url: &str,
    css_url: &str,
    host_js_url: &str,
) -> String {
    let meta_wasm = wasm_js_url
        .map(|js| format!("  <meta name=\"gizmo-wasm\" content=\"{js}\">\n"))
        .unwrap_or_default();
    let embed = render_embed_html(manifest, asset_base_url);
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title}</title>
  <link rel="stylesheet" href="{css_url}">
{meta_wasm}  <script type="module" src="{host_js_url}"></script>
  <style>
    body {{ margin: 0 auto; padding: 1.5rem 1.25rem; max-width: 820px; font-family: system-ui, sans-serif; background: #fff; color: #0f172a; }}
  </style>
</head>
<body>
{embed}
</body>
</html>
"#,
        title = manifest.name,
    )
}

/// Find the generated wasm-bindgen `.js` entrypoint inside `pkg_dir`, if present.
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

/// Compile a project's WASM in fast `--dev` mode into `<project>/.gizmo-preview-pkg` for live preview.
pub fn build_dev_wasm(project_dir: &Path) -> Result<(String, u128), String> {
    if !project_dir.join("Cargo.toml").exists() {
        return Err(format!(
            "No `Cargo.toml` found in `{}` — cannot compile WASM.",
            project_dir.display()
        ));
    }
    let out_dir = project_dir.join(".gizmo-preview-pkg");
    let t0 = std::time::Instant::now();
    let output = Command::new("wasm-pack")
        .args(["build", "--target", "web", "--dev", "--out-dir"])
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

/// Build WASM (via `wasm-pack` + `wasm-opt`) if `Cargo.toml` is present and assemble a bundle
/// either into a directory (`out_dir`) or as a `.zip` archive (`zip_path`), returning the ZIP bytes if built.
pub fn bundle_project(
    dir: &Path,
    out_dir: Option<&Path>,
    zip_path: Option<&Path>,
    base_url: &str,
    skip_wasm: bool,
) -> Result<Vec<u8>, String> {
    let manifest_path = dir.join("gizmo.json");
    let manifest: GizmoManifest = if manifest_path.exists() {
        let s = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read gizmo.json: {e}"))?;
        serde_json::from_str(&s).map_err(|e| format!("Invalid gizmo.json: {e}"))?
    } else {
        return Err(format!(
            "No `gizmo.json` found in `{}`. Run `gizmo init` first.",
            dir.display()
        ));
    };

    let staging = std::env::temp_dir().join(format!(
        "gizmo-bundle-{}-{}",
        manifest.slug,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(staging.join("assets")).map_err(|e| e.to_string())?;

    let mut wasm_js_name: Option<String> = None;

    if !skip_wasm && dir.join("Cargo.toml").exists() {
        let pkg_dir = staging.join("pkg");
        let status = Command::new("wasm-pack")
            .args(["build", "--target", "web", "--release", "--out-dir"])
            .arg(&pkg_dir)
            .current_dir(dir)
            .status()
            .map_err(|e| format!("Failed to invoke `wasm-pack`: {e}"))?;
        if !status.success() {
            let _ = std::fs::remove_dir_all(&staging);
            return Err("`wasm-pack build` failed".to_string());
        }

        // Clean wasm-pack metadata files and run safe wasm-opt flags if wasm-opt is installed
        for junk in [".gitignore", "package.json", "README.md"] {
            let _ = std::fs::remove_file(pkg_dir.join(junk));
        }

        if let Ok(entries) = std::fs::read_dir(&pkg_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                    if fname.ends_with(".js") && !fname.ends_with("_bg.js") {
                        wasm_js_name = Some(fname.to_string());
                    }
                    if fname.ends_with(".wasm") {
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
                            .arg(&p)
                            .arg(&p)
                            .status();
                    }
                }
            }
        }
    }

    // Write embedded runtime host files
    std::fs::write(staging.join("gizmo.css"), EMBEDDED_GIZMO_CSS).map_err(|e| e.to_string())?;
    std::fs::write(staging.join("gizmo-host.js"), EMBEDDED_GIZMO_HOST_JS)
        .map_err(|e| e.to_string())?;

    // Copy runtime assets (skip *.src.svg editor source files)
    let src_assets = dir.join("assets");
    if src_assets.exists() {
        for entry in std::fs::read_dir(&src_assets).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let p = entry.path();
            if p.is_file() {
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !fname.ends_with(".src.svg") {
                    std::fs::copy(&p, staging.join("assets").join(fname))
                        .map_err(|e| format!("Copy asset {fname}: {e}"))?;
                }
            }
        }
    }

    // Generate embed.html (with base_url for blog) and standalone index.html preview
    let embed_snippet = render_embed_html(&manifest, base_url);
    std::fs::write(staging.join("embed.html"), &embed_snippet).map_err(|e| e.to_string())?;

    let wasm_rel = wasm_js_name.as_deref().map(|js| format!("pkg/{js}"));
    let index_html = render_preview_html(
        &manifest,
        wasm_rel.as_deref(),
        "",
        "gizmo.css",
        "gizmo-host.js",
    );
    std::fs::write(staging.join("index.html"), index_html).map_err(|e| e.to_string())?;

    // Copy to out_dir if requested
    if let Some(dest) = out_dir {
        copy_dir_recursive(&staging, dest)?;
    }

    // Build ZIP bytes from staging
    let mut zip = ZipWriter::new();
    add_dir_to_zip(&mut zip, &staging, &staging, &manifest.slug)?;
    let bytes = zip.finish()?;

    if let Some(zp) = zip_path {
        if let Some(parent) = zp.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(zp, &bytes).map_err(|e| format!("Write ZIP `{}`: {e}", zp.display()))?;
    }

    let _ = std::fs::remove_dir_all(&staging);
    Ok(bytes)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            std::fs::copy(&p, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn add_dir_to_zip(
    zip: &mut ZipWriter,
    root: &Path,
    cur: &Path,
    prefix: &str,
) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(cur)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            add_dir_to_zip(zip, root, &p, prefix)?;
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            let data = std::fs::read(&p).map_err(|e| e.to_string())?;
            zip.add_file(&format!("{prefix}/{rel}"), &data)?;
        }
    }
    Ok(())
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

#!/usr/bin/env python3
"""Scaffold a new gizmo crate (in this workspace) or standalone module (in a blog repo).

Usage:
  uv run tools/new_gizmo.py pendulum --mode svg
  uv run tools/new_gizmo.py heat2d --mode gpu
  uv run tools/new_gizmo.py cartpole --mode hybrid
  uv run tools/new_gizmo.py hopfield --mode svg --standalone ../my-blog/gizmos-src
"""

from __future__ import annotations

import argparse
import re
import xml.etree.ElementTree as ET
from pathlib import Path

from svg_keyframes import compile_multilayer_svg

NAME_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def to_pascal(slug: str) -> str:
    return "".join(part.capitalize() for part in slug.split("-"))


def to_snake(slug: str) -> str:
    return slug.replace("-", "_")


def starter_source_svg(title: str) -> str:
    return f"""<svg xmlns="http://www.w3.org/2000/svg"
     xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     viewBox="0 0 320 240">
  <g inkscape:groupmode="layer" inkscape:label="base" id="layer-base">
    <rect id="bg" x="0" y="0" width="320" height="240" fill="#ffffff"/>
    <text x="160" y="24" text-anchor="middle" fill="#475569"
          font-family="system-ui, sans-serif" font-size="13" font-weight="600">{title}</text>
    <g id="node" inkscape:label="node" transform="translate(160,130)">
      <circle id="node-body" inkscape:label="node-body" cx="0" cy="0" r="34"
              style="fill:#d3d7cf;stroke:#1e293b;stroke-width:2"/>
    </g>
  </g>

  <g inkscape:groupmode="layer" inkscape:label="key:active:on=1" id="layer-active">
    <circle id="node-body-on" inkscape:label="node-body" cx="0" cy="0" r="42"
            style="fill:#26a269;stroke:#0f5132;stroke-width:3"/>
  </g>
</svg>
"""


def rust_svg_template(struct_name: str, slug: str) -> str:
    return f"""use gizmo_core::{{Gizmo, State, metrics_json}};

/// Pure-SVG gizmo driven by Rust-evaluated `Keyframes`.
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

    fn activity(&self) -> f32 {{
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

    fn action(&mut self, name: &str) {{
        if name == "reset" {{
            self.time = 0.0;
        }}
    }}

    fn step(&mut self, dt: f32) {{
        self.time += dt;
    }}

    fn state(&self, view_id: &str) -> Option<State> {{
        if view_id != "{slug}" {{
            return None;
        }}
        let mut st = State::new();
        st.set("active", self.activity());
        Some(st)
    }}

    fn metrics(&self) -> Option<String> {{
        let act = format!("{{:.2}}", self.activity());
        let t = format!("{{:.1}} s", self.time);
        Some(metrics_json(&[("Activity", &act), ("Time", &t)]))
    }}
}}
"""


def rust_gpu_template(struct_name: str, slug: str) -> str:
    return f"""use bytemuck::{{Pod, Zeroable}};
use gizmo_core::{{FullscreenPass, Gizmo, GpuContext, ViewBounds, metrics_json}};

const FRAG_WGSL: &str = include_str!("shader.wgsl");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {{
    bounds: [f32; 4],
    time: f32,
    freq: f32,
    _pad: [f32; 2],
}}

const _: () = assert!(std::mem::size_of::<Uniforms>().is_multiple_of(16));

/// WebGPU fragment-shader gizmo using `FullscreenPass`.
pub struct {struct_name} {{
    pass: FullscreenPass<Uniforms>,
    uniforms: Uniforms,
    bounds: ViewBounds,
}}

impl {struct_name} {{
    pub fn new(gpu: &GpuContext) -> Self {{
        let bounds = ViewBounds::new(-2.0, 2.0, -1.5, 1.5);
        let uniforms = Uniforms {{
            bounds: [bounds.x_min, bounds.x_max, bounds.y_min, bounds.y_max],
            time: 0.0,
            freq: 3.0,
            _pad: [0.0; 2],
        }};
        let pass = FullscreenPass::new(gpu, "{slug}", FRAG_WGSL, &uniforms);
        Self {{
            pass,
            uniforms,
            bounds,
        }}
    }}
}}

impl Gizmo for {struct_name} {{
    fn set_ui_value(&mut self, name: &str, value: f32) {{
        if name == "freq" {{
            self.uniforms.freq = value.clamp(0.5, 12.0);
        }}
    }}

    fn action(&mut self, name: &str) {{
        if name == "reset" {{
            self.uniforms.time = 0.0;
        }}
    }}

    fn bounds(&self) -> Option<ViewBounds> {{
        Some(self.bounds)
    }}

    fn step(&mut self, dt: f32) {{
        self.uniforms.time += dt;
    }}

    fn render_view(&mut self, _view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {{
        self.pass.write_uniforms(gpu, &self.uniforms);
        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {{
                label: Some("{slug}-encoder"),
            }});
        self.pass.draw(&mut encoder, view);
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }}

    fn metrics(&self) -> Option<String> {{
        let t = format!("{{:.1}} s", self.uniforms.time);
        Some(metrics_json(&[("Time", &t)]))
    }}
}}
"""


def wgsl_template() -> str:
    return """struct Uniforms {
    bounds: vec4<f32>,
    time: f32,
    freq: f32,
    _pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

@fragment
fn fs_main(in: FullscreenVsOut) -> @location(0) vec4<f32> {
    let x = mix(u.bounds.x, u.bounds.y, in.uv.x);
    let y = mix(u.bounds.z, u.bounds.w, in.uv.y);
    let r = length(vec2<f32>(x, y));
    let v = 0.5 + 0.5 * sin(r * u.freq * 3.14159 - u.time * 3.0);
    return vec4<f32>(0.08 + 0.25 * v, 0.20 + 0.55 * v, 0.35 + 0.55 * v, 1.0);
}
"""


def rust_hybrid_template(struct_name: str, slug: str) -> str:
    return f"""use gizmo_core::{{
    Gizmo, GpuContext, State, ViewBounds, create_storage_buffer, metrics_json,
}};
use gizmo_plot::{{InstancedPlotPass, PlotMode, PlotPoint}};

const N_SAMPLES: usize = 128;

/// Hybrid gizmo combining an SVG keyframe view (`"{slug}"`) with a GPU `InstancedPlotPass` (`"plot"`).
pub struct {struct_name} {{
    time: f32,
    freq: f32,
    plot_pass: InstancedPlotPass,
    seg_buf: wgpu::Buffer,
    seg_bg: wgpu::BindGroup,
    cpu_points: Vec<PlotPoint>,
    bounds: ViewBounds,
}}

impl {struct_name} {{
    pub fn new(gpu: &GpuContext) -> Self {{
        let initial = vec![PlotPoint::default(); N_SAMPLES * 2];
        let seg_buf = create_storage_buffer(gpu, "{slug}-segs", &initial, wgpu::BufferUsages::empty());
        let plot_pass = InstancedPlotPass::new(gpu, "{slug}-plot", PlotMode::Segments);
        let seg_bg = plot_pass.create_points_bind_group(gpu, "{slug}-seg-bg", &seg_buf);
        Self {{
            time: 0.0,
            freq: 1.5,
            plot_pass,
            seg_buf,
            seg_bg,
            cpu_points: Vec::with_capacity(N_SAMPLES * 2),
            bounds: ViewBounds::new(-4.0, 0.0, -1.2, 1.2),
        }}
    }}
}}

impl Gizmo for {struct_name} {{
    fn set_ui_value(&mut self, name: &str, value: f32) {{
        if name == "freq" {{
            self.freq = value.clamp(0.2, 5.0);
        }}
    }}

    fn action(&mut self, name: &str) {{
        if name == "reset" {{
            self.time = 0.0;
        }}
    }}

    fn view_bounds(&self, view_id: &str) -> Option<ViewBounds> {{
        (view_id == "plot").then_some(self.bounds)
    }}

    fn step(&mut self, dt: f32) {{
        self.time += dt;
    }}

    fn state(&self, view_id: &str) -> Option<State> {{
        if view_id != "{slug}" {{
            return None;
        }}
        let mut st = State::new();
        st.set("active", 0.5 + 0.5 * (self.time * self.freq * 2.0).sin());
        Some(st)
    }}

    fn render_view(&mut self, view_id: &str, gpu: &GpuContext, view: &wgpu::TextureView) {{
        if view_id != "plot" {{
            return;
        }}
        self.cpu_points.clear();
        for i in 1..N_SAMPLES {{
            let x0 = -4.0 + 4.0 * ((i - 1) as f32 / (N_SAMPLES - 1) as f32);
            let x1 = -4.0 + 4.0 * (i as f32 / (N_SAMPLES - 1) as f32);
            let y0 = ((self.time + x0) * self.freq * 2.0).sin();
            let y1 = ((self.time + x1) * self.freq * 2.0).sin();
            self.cpu_points.push(PlotPoint {{ x: x0, y: y0, value: 0.3, size: 1.2 }});
            self.cpu_points.push(PlotPoint {{ x: x1, y: y1, value: 0.3, size: 1.2 }});
        }}
        gpu.queue().write_buffer(&self.seg_buf, 0, bytemuck::cast_slice(&self.cpu_points));
        self.plot_pass.update_uniforms(gpu, self.bounds, 1.8, 0.9);

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {{
                label: Some("{slug}-encoder"),
            }});
        let bg = wgpu::Color {{ r: 0.04, g: 0.06, b: 0.10, a: 1.0 }};
        self.plot_pass.draw(&mut encoder, view, &self.seg_bg, (self.cpu_points.len() / 2) as u32, Some(bg));
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }}

    fn metrics(&self) -> Option<String> {{
        let t = format!("{{:.1}} s", self.time);
        Some(metrics_json(&[("Time", &t)]))
    }}
}}
"""


def cargo_toml_template(slug: str, mode: str) -> str:
    deps = ['gizmo-core = { path = "../gizmo-core" }']
    if mode in ("gpu", "hybrid"):
        deps.insert(0, "bytemuck.workspace = true")
        deps.append("wgpu.workspace = true")
    if mode == "hybrid":
        deps.append('gizmo-plot = { path = "../gizmo-plot" }')
    deps_block = "\n".join(sorted(deps))
    return f"""[package]
name = "gizmo-{slug}"
version = "0.1.0"
edition.workspace = true
license.workspace = true

[dependencies]
{deps_block}
"""


def write_svg_assets(assets_dir: Path, slug: str, title: str) -> None:
    import json

    assets_dir.mkdir(parents=True, exist_ok=True)
    src_svg = assets_dir / f"{slug}.src.svg"
    src_text = starter_source_svg(title)
    src_svg.write_text(src_text, encoding="utf-8")
    runtime_tree, kf_doc = compile_multilayer_svg(ET.ElementTree(ET.fromstring(src_text)))
    ET.indent(runtime_tree, space="  ")
    runtime_tree.write(assets_dir / f"{slug}.svg", encoding="utf-8", xml_declaration=False)
    (assets_dir / f"{slug}.keyframes.json").write_text(
        json.dumps(kf_doc, indent=2) + "\n", encoding="utf-8"
    )


def scaffold(
    slug: str,
    mode: str,
    workspace_root: Path,
    standalone_dir: Path | None = None,
) -> list[Path]:
    if not NAME_RE.match(slug):
        raise ValueError(f"Invalid gizmo name '{slug}' (use lowercase letters, digits, hyphens)")

    struct_name = f"{to_pascal(slug)}Gizmo"
    created: list[Path] = []

    if mode == "svg":
        rust_src = rust_svg_template(struct_name, slug)
    elif mode == "gpu":
        rust_src = rust_gpu_template(struct_name, slug)
    else:
        rust_src = rust_hybrid_template(struct_name, slug)

    if standalone_dir is not None:
        src_dir = standalone_dir / "src"
        src_dir.mkdir(parents=True, exist_ok=True)
        rs_file = src_dir / f"{to_snake(slug)}.rs"
        if rs_file.exists():
            raise FileExistsError(f"{rs_file} already exists")
        rs_file.write_text(rust_src, encoding="utf-8")
        created.append(rs_file)
        if mode == "gpu":
            wgsl = src_dir / "shader.wgsl"
            wgsl.write_text(wgsl_template(), encoding="utf-8")
            created.append(wgsl)
        if mode in ("svg", "hybrid"):
            assets_dir = standalone_dir / "assets"
            write_svg_assets(assets_dir, slug, to_pascal(slug))
            created.extend(
                [
                    assets_dir / f"{slug}.src.svg",
                    assets_dir / f"{slug}.svg",
                    assets_dir / f"{slug}.keyframes.json",
                ]
            )
    else:
        crate_dir = workspace_root / "crates" / f"gizmo-{slug}"
        if crate_dir.exists():
            raise FileExistsError(f"{crate_dir} already exists")
        (crate_dir / "src").mkdir(parents=True)
        cargo_toml = crate_dir / "Cargo.toml"
        cargo_toml.write_text(cargo_toml_template(slug, mode), encoding="utf-8")
        lib_rs = crate_dir / "src" / "lib.rs"
        lib_rs.write_text(rust_src, encoding="utf-8")
        created.extend([cargo_toml, lib_rs])
        if mode == "gpu":
            wgsl = crate_dir / "src" / "shader.wgsl"
            wgsl.write_text(wgsl_template(), encoding="utf-8")
            created.append(wgsl)
        if mode in ("svg", "hybrid"):
            assets_dir = workspace_root / "web" / "assets"
            write_svg_assets(assets_dir, slug, to_pascal(slug))
            created.extend(
                [
                    assets_dir / f"{slug}.src.svg",
                    assets_dir / f"{slug}.svg",
                    assets_dir / f"{slug}.keyframes.json",
                ]
            )

    return created


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Scaffold a new gizmo skeleton.")
    parser.add_argument("name", help="Kebab-case gizmo name (e.g. pendulum, hopfield)")
    parser.add_argument(
        "--mode",
        choices=("svg", "gpu", "hybrid"),
        default="svg",
        help="Gizmo backend template (default: svg)",
    )
    parser.add_argument(
        "--standalone",
        type=Path,
        default=None,
        help="Scaffold as a module inside an external blog crate instead of crates/gizmo-<name>",
    )
    args = parser.parse_args(argv)

    root = Path(__file__).resolve().parent.parent
    created = scaffold(args.name, args.mode, root, args.standalone)
    struct_name = f"{to_pascal(args.name)}Gizmo"
    snake = to_snake(args.name)

    print("Created:")
    for p in created:
        print(f"  {p}")
    print("\nNext step — register in your WASM entry crate:")
    if args.mode == "svg":
        print(f'  "{args.name}" => Ok(Box::new(gizmo_{snake}::{struct_name}::new())),')
    else:
        print(f'  "{args.name}" => Ok(Box::new(gizmo_{snake}::{struct_name}::new(gpu))),')
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

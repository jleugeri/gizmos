# gizmos

Framework-free Rust + WGSL (`wgpu`) and SVG keyframe visualizations compiled to WebAssembly (`wasm-pack`) and embedded in static sites with plain HTML/CSS.

## Repository Layout

```text
crates/
  gizmo-core/         Core engine: Gizmo trait, shared WebGPU runtime/context,
                      FullscreenPass, ComputePass, DoubleBuffer,
                      Rust Keyframes/Key/Frame/State/Value engine, and wasm-bindgen bridge.
  gizmo-cli/          Native-only `gizmo` CLI + localhost visual editor server (never baked into WASM)
  gizmo-plot/         Optional GPU plotting crate: InstancedPlotPass (Scatter / Segments), PlotPoint.
  gizmo-dpc/          Example: DPC event simulator (WebGPU and pure-SVG JSON-configured versions)
  gizmo-arm2d/        Example: 2-DOF PID robot arm (SVG keyframes + GPU segment plot)
  gizmo-domain-color/ Example: complex domain coloring (fragment shader)
  gizmo-wave2d/       Example: 2D damped wave equation (compute + fragment)
  gizmo-scatter/      Example: 50k-particle dynamical flow (compute + SDF scatter)
  site-wasm/          Feature-gated WASM entry crate for the gallery and standalone exports
web/
  gizmo.css           Engine stylesheet (responsive layout, light/dark, print)
  gizmo-host.js       Engine host runtime (manifest loader, DOM bindings, SVG applier, axes, export)
  editor.html         Interactive browser editor served by `gizmo editor`
  keyframe-preview.html Standalone SVG keyframe scrubber (no Rust compile required)
  assets/             Example SVGs, *.keyframes.json, and network JSON configs
  index.html          Gallery of all examples
  dpc.html            Multi-embed article example (4 instances sharing one WASM module)
tools/
  svg_keyframes.py    Compile multi-layer Inkscape SVGs into runtime `.svg` + `.keyframes.json`
  new_gizmo.py        Scaffold a new gizmo crate (`svg`, `gpu`, or `hybrid`) or blog module
scripts/
  build-gallery.sh    Build full gallery WASM into `web/pkg/`
  build-dpc.sh        Build standalone DPC-only bundle into `dist/dpc/`
skills/
  create-gizmo/       Cross-agent skill (`SKILL.md`) for Antigravity, Claude Code, etc.
```

---

## Quickstart: `gizmo` CLI & Visual Editor

`crates/gizmo-cli` installs a standalone native `gizmo` binary (never linked into WASM gizmos) for scaffolding, inspecting SVGs, evaluating keyframes headlessly, launching the browser editor, and exporting drop-in `.zip` bundles:

```bash
# Install once onto PATH
cargo install --path crates/gizmo-cli

# From any folder, scaffold a new standalone gizmo (depends on gizmo-core via Git URL)
gizmo init my-widget --mode svg --svg artwork.svg
cd my-widget

# Launch the interactive browser editor backed by the Rust CLI engine
gizmo editor . --port 4173

# Headless checks (for CI or AI agents, no browser required)
gizmo inspect assets/my-widget.svg
gizmo eval assets/my-widget.keyframes.json --set active=0.5
gizmo render-svg assets/my-widget.svg assets/my-widget.keyframes.json --set active=1.0 -o out.svg
gizmo probe --ui speed=2.0 --step 0.5 --keyframes assets/my-widget.keyframes.json
gizmo validate --test

# Build WASM + assets + embed.html into a drop-in .zip bundle
gizmo bundle --zip dist/my-widget.zip --base-url /gizmos/my-widget
```

For AI agents (Antigravity, Claude Code, etc.), see `AGENTS.md`, `CLAUDE.md`, and `skills/create-gizmo/SKILL.md`.

---

## Using `gizmos` to Build a New Gizmo for Your Blog

The recommended setup keeps **one** small Rust crate inside your blog repo (`gizmos-src/`) so all blog posts share a single cached `.wasm` bundle, while depending on `gizmo-core` from this repo by Git tag.

### 1. One-Time Blog Setup

Create a `gizmos-src/` crate in your blog repo and copy the two engine host files (`web/gizmo.css` and `web/gizmo-host.js`) into your blog's static assets folder (e.g. `static/gizmos/`):

```text
your-blog/
├── gizmos-src/
│   ├── Cargo.toml
│   └── src/
│       └── lib.rs
└── static/gizmos/
    ├── gizmo.css
    ├── gizmo-host.js
    ├── pkg/               # compiled WASM output (shared across all posts)
    └── assets/            # per-post SVGs, *.keyframes.json, configs
```

`gizmos-src/Cargo.toml`:
```toml
[package]
name = "blog-gizmos"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
gizmo-core = { git = "https://github.com/<you>/gizmos", tag = "v0.1.0", features = ["wasm"] }
# Optional, if you use GPU scatter/line plots:
# gizmo-plot = { git = "https://github.com/<you>/gizmos", tag = "v0.1.0" }
wasm-bindgen = "0.2"
wasm-bindgen-futures = "0.4"
web-sys = { version = "0.3", features = ["HtmlCanvasElement"] }

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"

[package.metadata.wasm-pack.profile.release]
wasm-opt = false
```

`gizmos-src/src/lib.rs`:
```rust
mod pendulum;

use gizmo_core::wasm::{GizmoHandle, create_gizmo_with, create_svg_gizmo_with};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub async fn create_gizmo(
    name: String,
    view_id: Option<String>,
    canvas: Option<web_sys::HtmlCanvasElement>,
) -> Result<GizmoHandle, JsValue> {
    match (name.as_str(), canvas) {
        ("pendulum", None) => create_svg_gizmo_with(|| Ok(Box::new(pendulum::PendulumGizmo::new()))),
        // WebGPU gizmos receive `Some(c)`:
        // ("wave", Some(c)) => create_gizmo_with(view_id.unwrap_or_else(|| "main".into()), c, |gpu| Ok(Box::new(wave::WaveGizmo::new(gpu)))).await,
        (other, _) => Err(JsValue::from_str(&format!("Unknown gizmo '{other}'"))),
    }
}
```

### 2. Scaffold a New Gizmo

From this repo, run the scaffolder targeting your blog crate:

```bash
uv run tools/new_gizmo.py pendulum --mode svg --standalone ../your-blog/gizmos-src
```

(`--mode` supports `svg`, `gpu`, or `hybrid`. Omit `--standalone` to scaffold a workspace crate under `crates/gizmo-<name>`.)

This creates `src/pendulum.rs`, a starter multi-layer Inkscape file `assets/pendulum.src.svg`, and pre-compiled `assets/pendulum.svg` + `assets/pendulum.keyframes.json`.

### 3. Draw & Compile SVG Keyframes in Inkscape

Open `pendulum.src.svg` in Inkscape:
- Put resting artwork on normal layers (e.g. `base`, `labels`). Give every animated object a stable `inkscape:label` (Object Properties → Label).
- For each animation stop, create a layer named `key:<key_name>:<stop_name>=<coord>` (e.g. `key:active:on=1` or `key:angle:pos90=90`).
- Duplicate (`Ctrl+D`) **only** the elements that change into that layer and restyle/move/rotate them normally in Inkscape.
- If a key has only one stop (e.g. `key:active:on=1`), a `"base"` stop at `coord = 0.0` is synthesized automatically from the `base` layer.

Compile the Inkscape file into a clean runtime SVG + keyframes JSON:

```bash
uv run tools/svg_keyframes.py ../your-blog/static/gizmos/assets/pendulum.src.svg \
  -o ../your-blog/static/gizmos/assets/pendulum
```

Preview and scrub every key interactively before compiling Rust by opening `web/keyframe-preview.html` (via local HTTP server) and loading the exported `.svg` + `.keyframes.json`.

### 4. Implement the Simulation (`Gizmo` Trait)

Implement only the hooks your gizmo needs in `src/pendulum.rs`:

| Method | Purpose |
| :--- | :--- |
| `set_ui_value(&mut self, name, val)` | Receive slider/checkbox/select changes from `[data-ui-value]`. |
| `get_ui_value(&self, name) -> Option<f32>` | Optional: sync values back to DOM sliders after canvas/SVG drags. |
| `load_config(&mut self, json)` | Optional: load per-instance JSON from manifest `"config"`. |
| `action(&mut self, name)` | Handle button clicks (`data-action="..."`). |
| `step(&mut self, dt)` | Advance CPU simulation once per frame. |
| `step_gpu(&mut self, gpu, dt)` | Optional: advance GPU compute passes once per frame. |
| `state(&self, view_id) -> Option<State>` | Return key coordinates for an SVG view; Rust evaluates `Keyframes` and flushes only dirty parameters. |
| `render_view(&mut self, view_id, gpu, target)` | Optional: draw a named WebGPU `<canvas>` view. |
| `view_pointer` / `view_wheel` | Handle pointer drags (`(nx, ny) ∈ [0,1]²`, `y=0` bottom) and scroll zoom per view. |
| `view_bounds` / `view_overlay_svg` | Optional: world bounds for SVG axes on WebGPU views, or dynamic SVG markup for `[data-dynamic-layer]`. |
| `metrics(&self)` | Optional: KPI readout strip via `gizmo_core::metrics_json(...)`. |

### 5. Build the WASM Bundle

Compile your blog's `gizmos-src/` crate into `static/gizmos/pkg/` and optimize with standard browser-supported WebAssembly features (do **not** pass `--all-features` to `wasm-opt`):

```bash
wasm-pack build gizmos-src --target web --release --out-dir ../static/gizmos/pkg

wasm-opt -Oz \
  --enable-bulk-memory \
  --enable-nontrapping-float-to-int \
  --enable-sign-ext \
  --enable-mutable-globals \
  --enable-reference-types \
  --enable-multivalue \
  -o static/gizmos/pkg/blog_gizmos_bg.wasm \
     static/gizmos/pkg/blog_gizmos_bg.wasm
```

If the output filename is not `site_wasm.js`, add `<meta name="gizmo-wasm" content="/gizmos/pkg/blog_gizmos.js">` to your blog post `<head>` (or call `setWasmUrl(...)`).

### 6. Embed in a Blog Post

Load `gizmo.css` and `gizmo-host.js` once on posts that use gizmos, declare a central manifest (`<script type="application/json" data-gizmo="type#id">` or `defineGizmo(...)`), and place views, metrics, and controls anywhere in the article:

```html
<link rel="stylesheet" href="/gizmos/gizmo.css">
<meta name="gizmo-wasm" content="/gizmos/pkg/blog_gizmos.js">
<script type="module" src="/gizmos/gizmo-host.js"></script>

<script type="application/json" data-gizmo="pendulum#fig1">
{
  "export": true,
  "views": {
    "pendulum": {
      "svg": "/gizmos/assets/pendulum.svg",
      "keyframes": "/gizmos/assets/pendulum.keyframes.json"
    }
  }
}
</script>

<figure class="gizmo">
  <div class="gizmo-panel" data-gizmo="pendulum#fig1" data-view="pendulum"></div>
  <div class="gizmo-metrics" data-gizmo="pendulum#fig1"></div>
  <div class="gizmo-controls" data-gizmo="pendulum#fig1">
    <label>Speed <input type="range" data-ui-value="speed" min="0" max="4" step="0.1" value="1"></label>
    <button type="button" data-action="pause">Pause</button>
    <button type="button" data-action="reset">Reset</button>
  </div>
</figure>
```

Multiple views (both SVG and WebGPU) can share the same `data-gizmo="type#id"` even when separated by paragraphs of prose; `IntersectionObserver` pauses off-screen instances automatically.

### HTML Attribute Reference
- `data-gizmo="<type>#<id>"` (or `data-gizmo="<type>"` on a single container): links views, metrics, controls, and manifest to one Rust `Gizmo` instance.
- `data-view="<id>"`: names an SVG view or WebGPU view (containing `<canvas class="gizmo-canvas">`).
- `data-ui-value="<name>"`: binds `<input>` / `<select>` to `set_ui_value` and `get_ui_value` (optional `data-unit="ms"` formats slider readouts).
- `data-action="<name>"`: binds `<button>` to `action` (`pause` and `reset` also update host state).
- `data-zoom="true"` / `data-export="true"` / `data-poster="<url>"`: enable wheel zoom, PNG/WebM/SVG export, or WebGPU fallback image (also configurable in the central manifest).

---

## Developing This Repository Locally

Prerequisites: `rustup target add wasm32-unknown-unknown`, `wasm-pack`, `binaryen` (`wasm-opt`), and `uv`.

```bash
# Rust tests & clippy
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Python tool tests
uv run python -m unittest discover -s tools -v

# Build full gallery into web/pkg/
./scripts/build-gallery.sh

# Build standalone DPC-only blog bundle into dist/dpc/
./scripts/build-dpc.sh

# Serve gallery or keyframe previewer locally
uv run python -m http.server 8080 --directory web
```

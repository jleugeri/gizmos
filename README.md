# gizmos

Framework-free Rust + SVG/Timeline/WebGPU interactive figures compiled to WebAssembly and embedded cleanly in static sites or Astro blogs.

## Architecture

`gizmos` separates **engines** (compiled Rust → WASM), **instances** (pure-data `gizmo.json` + SVG/keyframe/trace assets), and **viewers** (pluggable JS modules in `web/gizmo-host.js`):

| Crate / Path | Role |
| :--- | :--- |
| `crates/gizmo-core` | Open View Protocol (`Gizmo` trait: `configure_view`, `poll_view`, `view_input`, `view_buffer_f32`), `ViewBounds`, `GpuOverlay`, `GizmoHandle` WASM bridge, WebGPU helpers. |
| `crates/gizmo-keyframes` | `Keyframes`, `State`, `Frame`, and `KeyframeView` controller for authored SVGs. |
| `crates/gizmo-timeline` | `Playhead` + `StopMarker` state machine, `TimelineScene`, `TimelineView`, and `TraceSet` for finite/rolling timelines and waveforms. |
| `crates/gizmo-plot` | Optional instanced WebGPU scatter & segment plotting (`InstancedPlotPass`). |
| `crates/gizmo-cli` | Native-only `gizmo` CLI (`init`, `dev`, `editor`, `compile-svg`, `convert-trace`, `validate`, `probe`, `bundle`). |
| `integrations/astro/` | Optional Astro embed helper (`gizmo-embed.mjs`) and `<Gizmo />` component (`Gizmo.astro`). |
| `web/` | `gizmo-host.js` (`registerViewer` with built-in `"svg"`, `"timeline"`, `"gpu"`), `gizmo.css`, gallery & PoC pages. |

---

## Tutorial: Creating, Developing, and Deploying a Gizmo

### 1. Install the `gizmo` CLI

Prerequisites: `rustup target add wasm32-unknown-unknown`, `wasm-pack`, and `binaryen` (`wasm-opt`).

```bash
cargo install --path crates/gizmo-cli
```

### 2. Scaffold a Project & Prepare Assets

Create a standalone gizmo project (pure SVG/timeline by default, or `--mode gpu` / `--mode hybrid` for WebGPU):

```bash
gizmo init my-widget --mode svg --svg artwork.svg
cd my-widget
```

Generate runtime assets using the offline compilers (never linked into WASM):
- **Inkscape multi-layer SVG**: `gizmo compile-svg assets/my-widget.src.svg -o assets/my-widget`
- **Circuit simulation waveforms (`.csv`, SPICE `.raw`, PSF ASCII)**:
  ```bash
  gizmo convert-trace sim.raw -o assets/my-widget.trace.json \
    --time-unit ns --max-points 2000 --edge-marker clk_rise:v(clk):rise:0.9
  ```
- **Schematics (`cmos-gizmos`)**: `schem` exports compatible `assets/<slug>.svg` + `assets/<slug>.keyframes.json` keyed by SPICE signal names.

### 3. Implement the Rust Engine (`trait Gizmo`)

In `src/my_widget.rs`, own your simulation state plus any view controllers (`KeyframeView`, `TimelineView`, `Playhead`) and wire them to `Gizmo`:

```rust
impl Gizmo for MyWidget {
    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        match view_id {
            "main" => self.main_view.configure(config),
            _ => Ok(None),
        }
    }

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        match view_id {
            "main" => self.main_view.poll(&self.build_state(), force),
            "timeline" => self.timeline.poll(self.playhead.t, force),
            _ => None,
        }
    }

    fn view_input(&mut self, view_id: &str, input_json: &str) {
        // Forward pointer/wheel or TimelineView actions
    }

    fn step(&mut self, dt: f32) {
        self.playhead.step(dt);
    }
}
```

Declare views (`"svg"`, `"timeline"`, or `"gpu"`), sliders (`controls`), and buttons (`actions`) in `gizmo.json`.

### 4. Fast Live-Reload Dev Loop (`gizmo dev`)

Run the live dev server inside your gizmo project:

```bash
gizmo dev --port 4173
```

`gizmo dev` does **not** hook into `cargo` itself; it runs an independent watcher around `wasm-pack build --dev` and `compile_multilayer_svg` on `Cargo.toml`, `src/**/*.rs`, `gizmo.json`, and `assets/**`, serving the live figure at `http://127.0.0.1:4173/`, showing inline compiler errors if a build fails, and reloading the browser automatically on success.

You can also run headless checks at any time:

```bash
gizmo validate --test
gizmo probe --ui speed=2.0 --step 0.1 --steps 5 --keyframes assets/my-widget.keyframes.json
```

### 5. Bundle as a Mergeable `.tar` Archive

Package a release WASM build + assets into a mergeable `.tar` archive:

```bash
# Standard static site (unpack into public/gizmos/):
gizmo bundle --tar dist/my-widget.tar
tar -xf dist/my-widget.tar -C /path/to/site/public/gizmos/

# Astro site (includes src/components/Gizmo.astro + src/lib/gizmo-embed.mjs):
gizmo bundle --tar dist/my-widget.tar --astro
tar -xf dist/my-widget.tar -C /path/to/astro-site/
```

This produces a shared layout where multiple instances can reuse one compiled engine:

```text
public/gizmos/
├── runtime/{gizmo-host.js, gizmo.css}
├── engines/<engine>/pkg/{<engine>.js, <engine>_bg.wasm}
└── instances/<instance>/{gizmo.json, assets/...}
```

To add another data-only instance using an already-deployed engine (without recompiling WASM or overwriting `runtime/`):

```bash
gizmo bundle --tar dist/nand-gate.tar --engine cmos-replay --instance nand-gate --no-wasm --no-runtime
```

### 6. Embed in Astro or Markdown

Add `gizmo: true` in a post's frontmatter (so the layout loads `/gizmos/runtime/gizmo.css` and `/gizmos/runtime/gizmo-host.js`), then embed by instance name:

- **In `.astro` / `.mdx`**:
  ```astro
  import Gizmo from '../../components/Gizmo.astro';
  <Gizmo instance="my-widget" scenario="default" />
  ```
- **In `.md`** (with `remarkGizmoEmbed` wired in `astro.config.mjs`):
  ```html
  <gizmo-embed instance="my-widget" scenario="default" />
  ```

---

## Developing This Repository Locally

```bash
# Run all workspace tests
cargo test --workspace

# Check pure-SVG builds (no wgpu)
cargo check -p gizmo-core --no-default-features
cargo check -p gizmo-dpc --no-default-features

# Build gallery & DPC WASM bundles
./scripts/build-gallery.sh
./scripts/build-dpc.sh
```

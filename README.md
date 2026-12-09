# gizmos

Framework-free Rust + SVG/Timeline/WebGPU interactive figures compiled to WebAssembly and embedded cleanly in static sites or Astro blogs.

## Architecture

`gizmos` separates **engines** (compiled Rust → WASM), **instances** (an `instances/<slug>/` folder: `gizmo.json`, `engine/config.json`, `views/<slot>/…`), and **viewers** (pluggable JS modules in `web/gizmo-host.js`):

| Crate / Path | Role |
| :--- | :--- |
| `crates/gizmo-core` | Open View Protocol (`Gizmo` trait: `configure_view`, `poll_view`, `view_input`, `capabilities_json`, `view_buffer_f32`), `ViewBounds`, `GpuOverlay`, `GizmoHandle` WASM bridge, WebGPU helpers. |
| `crates/gizmo-keyframes` | `Keyframes`, `State`, `Frame`, and `KeyframeView` controller for authored SVGs. |
| `crates/gizmo-timeline` | `Playhead` + `StopMarker` (with pause-frame `caption`), `TimelineScene`, `TimelineView`, and `TraceSet` for finite/rolling timelines and waveforms. |
| `crates/gizmo-player` | Reusable data-driven engines: `keyframe-inspector` (sliders for any drawing's `keyframes.json`), `fsm` / `stepper` (state machines & linear walkthroughs), and `trace-player` (prerecorded `.trace.json` playback). |
| `crates/gizmo-author` | Pure-Rust (OS-free) SVG keyframe compiler (`compile_multilayer_svg`), evaluator, and trace converter (`convert_bytes`). |
| `crates/gizmo-plugin` | Plugin interface for Studio (engines, view kinds, studio tabs, instance editors) and the `Registry`; see [docs/plugins.md](docs/plugins.md). |
| `crates/gizmo-studio` | Studio's Rust backend and plugin registry (`layered-svg` for `.src.svg` plus the tab crates below), run natively by `gizmo studio` and as WASM by the hosted `web/studio.html`. |
| `crates/gizmo-views-studio`, `gizmo-player-studio` | Studio tabs as plugins: editors for the view kinds (svg, timeline, gpu, nav) and engines (fsm, keyframe-inspector, trace-player), with their JS UI and demo files embedded (`gizmo export-plugins` writes them out for the hosted Studio). The engines themselves are plugins of `gizmo-player` (feature `plugin`), which is also how `gizmo validate` checks their configs. |
| `crates/gizmo-plot` | Optional instanced WebGPU scatter & segment plotting (`InstancedPlotPass`). |
| `crates/gizmo-cli` | Native-only `gizmo` CLI (`init`, `dev`, `studio`, `generate`, `convert-trace`, `validate`, `probe`, `bundle`), also a library (`gizmo_cli::run_with`): a Studio crate builds its own `gizmo` with its plugins. |
| `studio/` | Johannes' Studio: gizmos' plugins plus schem and dpc (by git), one crate for the hosted Studio (one WASM module with every plugin engine, served on Pages next to the gallery) and the local `gizmo`; `scripts/build-studio.sh [--install]`. A workspace of its own. |
| `crates/site-wasm` | The WASM module of the built-in engines (`engines/player/pkg/`). |
| `examples/` | Example gizmo projects with engines of their own: `arm2d`, `domain-color`, `wave2d`, `scatter` (WebGPU). Not part of the workspace; `gizmo init --example <name>` scaffolds a copy (with `cargo install --path crates/gizmo-cli --features examples`). |
| `integrations/astro/` | Optional `<Gizmo instance=… />` component (`Gizmo.astro`), a one-line `data-gizmo-src` figure. |
| `web/` | `gizmo-host.js` (annotation overlay for `svg` views: notes, TeX labels, arrows, axes; see [docs/annotations.md](docs/annotations.md); `registerViewer` with built-in `"svg"`, `"timeline"`, `"gpu"`, `"nav"`, plus `loadWasmFromBlobs` for uploaded applets), `gizmo.css`, `studio.html` (hosted Gizmo Studio), the gallery (`index.html`). |

Plugins (engines, view kinds, Studio tabs, instance editors) and how other repositories add their own: [docs/plugins.md](docs/plugins.md). Domain engines live in their own repositories: dendritic plateau computation in [dpc-gizmos](../dpc-gizmos), schematics (schem) in [cmos-gizmos](../cmos-gizmos). gizmos' base crates name none of them; the Studio crate `studio/` lists the plugins it includes as dependencies.

---

## Choose Your Workflow

See [docs/tutorial.md](docs/tutorial.md) for step-by-step instructions. Four of the five workflows need **no Rust compilation** (they reuse the pre-built `player` WASM applet and [Gizmo Studio](web/studio.html)):

| Goal | Authoring Tool | Engine | Needs Rust Compile? |
| :--- | :--- | :--- | :--- |
| Static schematic SVG | `cmos-gizmos` (`schem`) | Plain `<img>` / `<svg>` | No |
| Animated schematic with sliders | `cmos-gizmos` or Inkscape → Studio | `keyframe-inspector` | No |
| Protocol / state-machine schematic | `cmos-gizmos` or Inkscape → Studio | `fsm` / `stepper` | No |
| Pre-recorded SPICE trace + pause-frames | `cmos-gizmos` + `.raw`/`.csv` → Studio | `trace-player` | No |
| Custom live simulation / shader | `gizmo init` + `trait Gizmo` | Custom per-engine WASM | Yes |

---

## Tutorial: Creating, Developing, and Deploying a Custom Rust Gizmo

### 1. Install the `gizmo` CLI

Prerequisites: `rustup target add wasm32-unknown-unknown`, `wasm-pack`, and `binaryen` (`wasm-opt`).

```bash
cargo install --path crates/gizmo-cli
```

### 2. Scaffold a Project & Prepare Assets

Create a project: an engine crate plus one instance that uses it (pure SVG/timeline by default, or `--mode gpu` / `--mode hybrid` for WebGPU):

```bash
gizmo init my-widget --mode svg --svg artwork.svg
cd my-widget
```

A project has the same shape as the deployed tree, so what you edit is what ships:

```text
my-widget/
├── Cargo.toml, src/, examples/probe.rs          the engine crate
└── instances/my-widget/
    ├── gizmo.json                                { version: 1, engine: { id, wasm }, views, sources, … }
    ├── engine/config.json                        the engine's config ({} = none)
    └── views/main/{view.src.svg, view.svg, keyframes.json}
```

Add more instances as more `instances/<slug>/` folders (same engine, own config and drawings).

Prepare view files with the offline compilers (never linked into WASM):
- **Inkscape multi-layer SVG**: `view.src.svg` is the *source* of `view.svg` + `keyframes.json`, declared in `gizmo.json` (`gizmo init` sets this up):
  ```json
  "sources": [{ "editor": "layered-svg", "file": "views/main/view.src.svg",
                "roles": { "drawing": "main" },
                "generates": ["views/main/keyframes.json", "views/main/view.svg"] }]
  ```
  `gizmo generate` rewrites generated files from their sources; `gizmo dev` and `gizmo studio` do it whenever a source changes, `gizmo bundle` uses fresh output, and `gizmo validate` reports stale files. Studio shows generated files read-only. Other instance editors plug in the same way: cmos-gizmos' `schem` editor keeps a circuit as `views/<slot>/view.schematic.json` and generates the drawing from it, in a `gizmo` built with it (`studio/`, `scripts/build-studio.sh --install`); see [docs/plugins.md](docs/plugins.md).
- **Circuit simulation waveforms (`.csv`, SPICE `.raw`, PSF ASCII)**:
  ```bash
  gizmo convert-trace sim.raw -o my-widget.trace.json \
    --time-unit ns --max-points 2000 --edge-marker clk_rise:v(clk):rise:0.9
  ```
- **Schematics (`cmos-gizmos`)**: `schem`'s `export_gizmo` writes a view folder (`view.svg` + SPICE-keyed `keyframes.json`); point its `dir` at `instances/<slug>/views/<slot>`.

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

Report sliders, buttons and view slots from `capabilities_json()`; the instance's `nav` view builds its bar from them (or lists `items`, or brings its own `html`). Views (`"svg"`, `"timeline"`, `"gpu"`, `"nav"`) are declared per instance in `gizmo.json`.

### 4. Fast Live-Reload Dev Loop (`gizmo dev`)

Run the live dev server inside your gizmo project:

```bash
gizmo dev --port 4173
```

`gizmo dev` serves the project as the deployed tree (`/runtime/`, `/engines/<id>/pkg/`, `/instances/<slug>/`) at `http://127.0.0.1:4173/`. It watches `Cargo.toml`, `src/**/*.rs` and `instances/**`, rebuilds the engine with `wasm-pack build --dev` or regenerates files whose sources changed, shows compiler errors inline, and reloads the open instance pages on success.

To edit the project in **Gizmo Studio** instead, run:

```bash
gizmo studio --port 4174
```

It serves the same Studio as the hosted one, opened on this project: the instances load from `instances/`, the project's engine is rebuilt (dev mode) when `src/` changes, **Save to project** (⌘S) writes back into `instances/`, and edits made on disk (by hand, by `schem`'s `export_gizmo`, or by an agent) show up in Studio within a second or two. Unsaved Studio edits are never overwritten; Studio warns instead.

Studio's Rust side (SVG layer compiling, trace import, and later plugin editors) runs natively in this server; the hosted Studio runs the same code as WASM. See [docs/plugins.md](docs/plugins.md).

You can also run headless checks at any time:

```bash
gizmo validate --test
gizmo probe --ui speed=2.0 --step 0.1 --steps 5 --keyframes instances/my-widget/views/main/keyframes.json
```

### 5. Bundle as a `.tar`

```bash
gizmo bundle                       # my-widget.tar (release WASM + every instance)
tar -xf my-widget.tar -C /path/to/site/public/assets/gizmos/
```

The archive is the same one [Gizmo Studio](web/studio.html) exports (and imports again), so instances made either way deploy alike:

```text
public/assets/gizmos/
├── runtime/{gizmo-host.js, gizmo.css}
├── engines/<engine>/pkg/{<engine>.js, <engine>_bg.wasm}
└── instances/<slug>/{gizmo.json, engine/config.json, views/<slot>/…, index.html}
```

Any folder works, but on GitHub Pages a top-level folder must not share its name with another of your repositories that has Pages enabled: GitHub serves that repository's site at `/<repo>/` instead (so a top-level `/gizmos/` would be this repository's gallery). Nesting it, as in `/assets/gizmos/`, avoids that.

Each instance's `index.html` is a standalone page. `--no-wasm` leaves the engine out (for instances of an engine already deployed).

### 6. Embed

Load the runtime once per page, then point a figure at an instance folder; the host fetches its `gizmo.json` and builds the figure:

```html
<link rel="stylesheet" href="/assets/gizmos/runtime/gizmo.css">
<script type="module" src="/assets/gizmos/runtime/gizmo-host.js"></script>

<figure class="gizmo" data-gizmo-src="/assets/gizmos/instances/my-widget/"></figure>
```

Raw HTML like this works in Markdown as is. In `.astro` files, `integrations/astro/Gizmo.astro` wraps it: `<Gizmo instance="my-widget" />`.

---

## Developing This Repository Locally

```bash
# Run all workspace tests
cargo test --workspace

# Check pure-SVG builds (no wgpu)
cargo check -p gizmo-core --no-default-features

# Build the gallery: the player WASM, the examples' bundles (web/examples/), Studio's backend
./scripts/build-gallery.sh

# An example on its own (a gizmo project)
gizmo dev examples/arm2d

# After editing a Studio tab's UI (crates/*-studio/ui/*.js): refresh the files a static web/
# server uses (`gizmo studio` serves them from the binary, so reinstall it instead)
cargo run -p gizmo-cli -- export-plugins web/studio/plugins
```

---

## Examples & Live Gallery

On [the live gallery](https://jleugeri.github.io/gizmos/), the built-in engines share `web/engines/player/pkg/`; each example is a bundled gizmo project under `web/examples/<name>/`:

| Preview | Pattern | Engine & Views | Live Demo |
| :--- | :--- | :--- | :--- |
| <img src="docs/previews/cmos-inverter.svg" width="180" alt="CMOS inverter schematic"> | Slider-driven schematic inspector (`*:phase` current flow) | `keyframe-inspector` (`schema` + auto `nav`) | [Live `#inspector`](https://jleugeri.github.io/gizmos/#inspector) |
| — | Protocol sequence FSM & plain-HTML `nav` auto-disabling | `fsm` (`schema` + plain-HTML `nav`) | [Live `#fsm`](https://jleugeri.github.io/gizmos/#fsm) |
| — | Pre-recorded SPICE transient with captioned pause-frames | `trace-player` (`schema` + read-only `activity` + `nav`) | [Live `#trace`](https://jleugeri.github.io/gizmos/#trace) |
| — | Linear step-by-step walkthrough | `stepper` (`schema` + `nav`) | [Live `#stepper`](https://jleugeri.github.io/gizmos/#stepper) |
| — | Hybrid SVG keyframes + synced WebGPU plot / shaders (example projects) | `arm2d`, `domain-color`, `wave2d`, `scatter` | [Live `#examples`](https://jleugeri.github.io/gizmos/#examples) |

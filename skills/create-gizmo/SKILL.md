---
name: create-gizmo
description: Create, edit, verify, and bundle interactive SVG/Timeline/WebGPU gizmos from a specification, SVG artwork, or waveform traces using the `gizmo` CLI toolkit. Use whenever creating a new gizmo, wiring an SVG or timeline to Rust, converting waveform traces, inspecting interpolated values, or exporting a `.tar` bundle.
---

# Creating a Gizmo with the `gizmo` CLI

Always use the `gizmo` CLI (from `crates/gizmo-cli`) instead of hand-writing boilerplate, guessing SVG element IDs, or manually assembling `gizmo-host.js` bundles.

If `gizmo` is not on `PATH`, install it once from the `gizmos` repo:
```bash
cargo install --path crates/gizmo-cli
```
(Or invoke via `cargo run -p gizmo-cli -- <subcommand>` inside the `gizmos` workspace.)

## Mandatory Workflow

### 1. Inspect the Input SVG First
Never guess element `id`s, `<filter>` IDs, `viewBox`, or Inkscape layers. Run:
```bash
gizmo inspect path/to/artwork.svg
```
This outputs JSON listing `view_box`, `duplicate_ids`, `filters`, `layers` (including parsed `key:<name>[:<stop>]=<coord>` layers), and every element's `id`, `tag`, `props`, `transform`, and `text`.

If the user's SVG lacks meaningful `id` attributes on elements that need animation, add clean semantic `id`s to the SVG before authoring keyframes.

### 2. Scaffold the Gizmo Repository
Start from one of gizmos' examples (needs `gizmo` installed with `--features examples`):
```bash
gizmo init --example arm2d --dir <path>
```
By default the copy depends on gizmos by Git URL (`https://github.com/jleugeri/gizmos`); `--git <url>` or `--core-path <gizmos/crates/gizmo-core>` override that. A gizmo's repository (see `docs/packages.md`):
- `Cargo.toml`: lib (`crate-type = ["cdylib", "rlib"]`) and a `gizmo` binary; `gizmo-cli` only as a non-wasm dependency.
- `src/lib.rs`: the engine (`Gizmo` impl), `pub fn package() -> Package` (components + `.engine(…)` or `.gpu_engine(caps, create)` + `.with_demo(…)`), `pub fn packages()`, `gizmo_package::export!(packages)`.
- `src/bin/gizmo.rs`: `gizmo_cli::run_with_packages(<crate>::packages())`.
- `instances/<slug>/instance.json` (`"gizmo": "<id>@<version>"` plus its blocks), `assets/…`, and `generated/…` (written by `gizmo generate`, never edited).

`gizmo new <slug>` adds an instance from the package's demo; `gizmo packages --json` prints the manifest (blocks, types, views).

### 3. Author Assets (Keyframes & Waveform Traces)
- **Drawings** are `gizmo/keyed-svg@1` blocks (`/views/<slot>`: `svg` text or `{ "asset": "assets/…" }`, plus `keyframes`), from `SvgView::new(slot)`. Write keyframes using only verified `#id`s from `gizmo inspect`; `gizmo generate` writes `generated/views/<slot>/view.svg` + `keyframes.json`.
- **Circuit / Simulation Waveforms** (`.csv`, SPICE `.raw` ASCII/binary, PSF ASCII):
  ```bash
  gizmo convert-trace sim.raw -o <slug>.trace.json \
    --time-unit ns --max-points 2000 --edge-marker clk_rise:v(clk):rise:0.9
  ```
  *(Binary Cadence PSF/`psfbin` is detected and rejected with export instructions.)*

Keyframes schema summary:
```json
{
  "base": {
    "node-body.fill": [0.8275, 0.8431, 0.8118, 1.0],
    "node-body.opacity": 1.0,
    "arm.transform": { "tx": 0, "ty": 0, "rot": 0, "sx": 1, "sy": 1, "px": 0, "py": 0 },
    "readout.text": 0.0
  },
  "format": {
    "readout.text": "{}%"
  },
  "keys": {
    "active": [
      { "name": "base", "coord": 0.0, "values": { "node-body.fill": [0.8275, 0.8431, 0.8118, 1.0], "readout.text": 0.0 } },
      { "name": "on",   "coord": 1.0, "values": { "node-body.fill": [0.149, 0.6353, 0.4118, 1.0], "readout.text": 100.0 } }
    ]
  }
}
```
Rules:
- Parameter keys are strictly `<element-id>.<attr>` (`fill`, `stroke`, `opacity`, `fill-opacity`, `stroke-opacity`, `stroke-width`, `r`, `rx`, `ry`, `cx`, `cy`, `x`, `y`, `width`, `height`, `transform`, `text`).
- Colors are RGBA floats in `[0, 1]` (or `"#rrggbb"` hex strings).
- Every key should have at least 2 stops (typically `coord: 0.0` matching `base`, and `coord: 1.0` for active state).
- If a `<filter id="...">` is used across multiple inline SVG views on one page, ensure filter IDs are unique per view.

### 4. Implement `Gizmo` and the Package
- Own your view controllers inside the gizmo struct:
  - `gizmo_keyframes::KeyframeView` for `"svg"` views (`configure_view` → `poll_view(&state, force)`).
  - `gizmo_timeline::TimelineView` + `Playhead` for `"timeline"` views (`poll_view` → `handle_input`).
  - `gizmo_core::GpuOverlay` for `"gpu"` views (`poll_view` → `BasicInput::parse`).
- Implement `set_ui_value`, `get_ui_value`, `action`, `step`, `configure_view`, `poll_view`, `view_input`, and optionally `view_buffer_f32`.
- Report params (sliders), actions (buttons) and readouts from `capabilities_json()`; `NavBar::new("nav")` builds the control bar from them. An instance refines it in `/views/nav` (`show`, `hide`, `labels`, or `html`).
- The package's views (`SvgView`, `NavBar`, `timeline(slot)`, `gpu(slot)`) must match the view ids the engine handles. Engine settings are a `Block::form::<T>` (serde + `JsonSchema`), read in `.engine(|inst| …)`.

### 5. Verify Headlessly (No Browser Required)
Always verify interpolated values and simulation output directly from the terminal using the exact Rust `gizmo-keyframes::Keyframes` engine:

1. **Check keyframe interpolation at key coordinates**:
   ```bash
   gizmo eval instances/<slug>/generated/views/main/keyframes.json --set active=0.5
   ```
   Returns JSON with both raw `values` and exact formatted `svg_attrs` (matching `gizmo-host.js`).

2. **Render a static SVG snapshot for visual inspection**:
   ```bash
   gizmo render-svg instances/<slug>/generated/views/main/view.svg instances/<slug>/generated/views/main/keyframes.json --set active=1.0 -o /tmp/check.svg
   ```

3. **Validate every instance and run the Rust tests** (must exit 0 before bundling; a test that runs the demo through `package().create(…)`, `step` and `poll_view` replaces a probe):
   ```bash
   gizmo validate && cargo test
   ```

### 6. Live Dev Loop & Bundle
- **Live-reload dev server** (the bundle layout; rebuilds the module and regenerates on changes to `src/` or `instances/`):
  ```bash
  gizmo dev --port 4173
  ```
- **`.tar` bundle** (`gizmo-host.js`, `gizmo.css`, `packages/<id>/package.js` + `package_bg.wasm`, `instances/<slug>/…`, an `index.html`; the same layout Gizmo Studio exports and imports):
  ```bash
  gizmo bundle                      # <project>.tar; unpack into the site's gizmo folder, e.g. public/assets/gizmos/
  ```
  `--no-wasm` leaves the module out. `gizmo bundle` compiles WASM with `wasm-pack` + safe `wasm-opt` flags (never `--all-features`).
- **Embed** on a page that loads `/assets/gizmos/gizmo.css` and `/assets/gizmos/gizmo-host.js`:
  ```html
  <figure class="gizmo" data-gizmo-src="/assets/gizmos/instances/<slug>/"></figure>
  ```

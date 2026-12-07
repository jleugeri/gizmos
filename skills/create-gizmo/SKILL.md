---
name: create-gizmo
description: Create, edit, verify, and bundle interactive SVG/Timeline/WebGPU gizmos from a specification, SVG artwork, or waveform traces using the `gizmo` CLI toolkit. Use whenever creating a new gizmo, wiring an SVG or timeline to Rust, converting waveform traces, inspecting interpolated values, or exporting a mergeable `.tar` / `.zip` bundle.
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

### 2. Scaffold the Gizmo Project
From the target directory (or using `--dir`):
```bash
gizmo init <slug> --mode svg --svg path/to/artwork.svg
```
Flags:
- `--mode svg` (default): pure SVG/timeline, `gizmo-core` with `default-features = false` (no `wgpu`, smallest WASM).
- `--mode gpu` or `--mode hybrid`: enables the `gpu` feature on `gizmo-core`.
- By default, `Cargo.toml` depends on `gizmo-core` and `gizmo-keyframes` via Git URL (`https://github.com/jleugeri/gizmos`). Override with `--git <url>` or `--core-path <path>` (useful for offline/local monorepo development). Add `gizmo-timeline` if the gizmo uses `Playhead`, `TimelineView`, or `TraceSet`.

This creates:
- `Cargo.toml` (`crate-type = ["cdylib", "rlib"]`)
- `gizmo.json` (views, controls, actions, caption)
- `src/lib.rs` (WASM entry point) and `src/<slug>.rs` (`Gizmo` trait implementation)
- `examples/probe.rs` (native headless simulation probe; never compiled into WASM)
- `assets/<slug>.src.svg`, `assets/<slug>.svg`, and `assets/<slug>.keyframes.json`

### 3. Author Assets (Keyframes & Waveform Traces)
- **Multi-layer Inkscape SVG** (layers named `key:<key_name>[:<stop_name>]=<coord>`):
  ```bash
  gizmo compile-svg assets/<slug>.src.svg -o assets/<slug>
  ```
- **Plain SVG** (no Inkscape `key:` layers): edit `assets/<slug>.keyframes.json` directly using only verified `#id`s from `gizmo inspect`.
- **Circuit / Simulation Waveforms** (`.csv`, SPICE `.raw` ASCII/binary, PSF ASCII):
  ```bash
  gizmo convert-trace sim.raw -o assets/<slug>.trace.json \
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

### 4. Implement `Gizmo` Using the Open View Protocol & Update `gizmo.json`
- Own your view controllers inside the gizmo struct:
  - `gizmo_keyframes::KeyframeView` for `"svg"` views (`configure_view` → `poll_view(&state, force)`).
  - `gizmo_timeline::TimelineView` + `Playhead` for `"timeline"` views (`poll_view` → `handle_input`).
  - `gizmo_core::GpuOverlay` for `"gpu"` views (`poll_view` → `BasicInput::parse`).
- Implement `set_ui_value`, `get_ui_value`, `action`, `step`, `configure_view`, `poll_view`, `view_input`, and optionally `load_config` / `view_buffer_f32` / `metrics` in `src/<slug>.rs`.
- Keep `gizmo.json` (`controls`, `actions`, `views` with `"kind": "svg" | "timeline" | "gpu"`, `caption`) in sync with the UI names handled in `src/<slug>.rs`. Note `"timeline"` views require no `.svg` or `.keyframes.json` file.

### 5. Verify Headlessly (No Browser Required)
Always verify interpolated values and simulation output directly from the terminal using the exact Rust `gizmo-keyframes::Keyframes` engine:

1. **Check keyframe interpolation at key coordinates**:
   ```bash
   gizmo eval assets/<slug>.keyframes.json --set active=0.5
   ```
   Returns JSON with both raw `values` and exact formatted `svg_attrs` (matching `gizmo-host.js`).

2. **Render a static SVG snapshot for visual inspection**:
   ```bash
   gizmo render-svg assets/<slug>.svg assets/<slug>.keyframes.json --set active=1.0 -o /tmp/check.svg
   ```

3. **Probe the Rust simulation headlessly** (drives `set_ui_value`, `action`, `step`, `configure_view`, `poll_view`, and prints `patch` and `metrics` as JSON):
   ```bash
   gizmo probe --ui speed=2.0 --step 0.1 --steps 5 --keyframes assets/<slug>.keyframes.json
   ```

4. **Run the deterministic validator and Rust tests** (must exit 0 before bundling):
   ```bash
   gizmo validate --test
   ```

### 6. Live Dev Loop & Mergeable Bundle (`.tar` or `.zip`)
- **Live-reload dev server** (watches `Cargo.toml`, `src/**/*.rs`, `gizmo.json`, `assets/**`):
  ```bash
  gizmo dev --port 4173
  ```
- **Mergeable `.tar` archive** (`runtime/` + `engines/<engine>/pkg/` + `instances/<instance>/`):
  ```bash
  # Standard static site (unpack into public/gizmos/)
  gizmo bundle --tar dist/<slug>.tar

  # Astro site (includes src/components/Gizmo.astro + src/lib/gizmo-embed.mjs; unpack into Astro root)
  gizmo bundle --tar dist/<slug>.tar --astro
  ```
  Pass `--engine <name> --instance <name> --no-wasm --no-runtime` when adding a data-only instance that reuses an already-deployed engine.
- **Standalone `.zip` bundle** (legacy single-folder embed):
  ```bash
  gizmo bundle --zip dist/<slug>.zip --base-url /gizmos/<slug>
  ```
  `gizmo bundle` compiles WASM with `wasm-pack` + safe `wasm-opt` flags (never `--all-features`).

### Optional: Interactive Visual Keyframe Editor
```bash
gizmo editor . --port 4173
```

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
- `src/lib.rs` (WASM entry point with `gizmo_types()` and `create_gizmo`) and `src/<slug>.rs` (`Gizmo` trait implementation, including `capabilities_json`)
- `examples/probe.rs` (native headless simulation probe; never compiled into WASM)
- `instances/<slug>/gizmo.json` (`{ "version": 1, "engine": { "id", "wasm" }, "caption", "views" }`)
- `instances/<slug>/engine/config.json` (`{}` until the engine takes a config)
- `instances/<slug>/views/main/view.src.svg` (the source) and the `view.svg` + `keyframes.json` generated from it (`sources` in `gizmo.json`)

The project mirrors the deployed tree; more instances are more `instances/<slug>/` folders.

### 3. Author Assets (Keyframes & Waveform Traces)
- **Multi-layer Inkscape SVG** (layers named `key:<key_name>[:<stop_name>]=<coord>`):
  ```bash
  gizmo generate      # rewrites view.svg + keyframes.json from view.src.svg (any `sources` entry)
  ```
- **Plain SVG** (no Inkscape `key:` layers): edit `instances/<slug>/views/main/keyframes.json` directly using only verified `#id`s from `gizmo inspect`.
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

### 4. Implement `Gizmo` Using the Open View Protocol & Update `gizmo.json`
- Own your view controllers inside the gizmo struct:
  - `gizmo_keyframes::KeyframeView` for `"svg"` views (`configure_view` → `poll_view(&state, force)`).
  - `gizmo_timeline::TimelineView` + `Playhead` for `"timeline"` views (`poll_view` → `handle_input`).
  - `gizmo_core::GpuOverlay` for `"gpu"` views (`poll_view` → `BasicInput::parse`).
- Implement `set_ui_value`, `get_ui_value`, `action`, `step`, `configure_view`, `poll_view`, `view_input`, and optionally `load_config` / `view_buffer_f32` in `src/<slug>.rs`.
- Report params (sliders), actions (buttons), readouts and view slots from `capabilities_json()`; the `nav` view builds its bar from them. To show a subset or reorder, give the nav view `"items": ["reset", "speed"]` in `gizmo.json` (entries may also be `{ "id", "label" }`, `{ "readout": "state" }` or groups `{ "group": "Title", "items": [...] }`); for custom markup, `"html"`.
- Keep `gizmo.json` `views` (`"kind": "svg" | "timeline" | "gpu" | "nav"`) in sync with the view ids handled in `src/<slug>.rs` (a slot named differently from its engine view sets `"channel"`). `"timeline"`, `"gpu"` and `"nav"` views need no files; each `"svg"` view needs `views/<slot>/view.svg` (+ `keyframes.json`).

### 5. Verify Headlessly (No Browser Required)
Always verify interpolated values and simulation output directly from the terminal using the exact Rust `gizmo-keyframes::Keyframes` engine:

1. **Check keyframe interpolation at key coordinates**:
   ```bash
   gizmo eval instances/<slug>/views/main/keyframes.json --set active=0.5
   ```
   Returns JSON with both raw `values` and exact formatted `svg_attrs` (matching `gizmo-host.js`).

2. **Render a static SVG snapshot for visual inspection**:
   ```bash
   gizmo render-svg instances/<slug>/views/main/view.svg instances/<slug>/views/main/keyframes.json --set active=1.0 -o /tmp/check.svg
   ```

3. **Probe the Rust simulation headlessly** (drives `set_ui_value`, `action`, `step`, `configure_view`, `poll_view`, and prints `patch` as JSON):
   ```bash
   gizmo probe --ui speed=2.0 --step 0.1 --steps 5 --keyframes instances/<slug>/views/main/keyframes.json
   ```

4. **Run the deterministic validator and Rust tests** (must exit 0 before bundling):
   ```bash
   gizmo validate --test
   ```

### 6. Live Dev Loop & Bundle
- **Live-reload dev server** (serves `/instances/<slug>/`; watches `Cargo.toml`, `src/**/*.rs`, `instances/**` and regenerates files from changed sources):
  ```bash
  gizmo dev --port 4173
  ```
- **Studio on the project** (the person edits in Studio while you edit files; Studio reloads on disk changes and saves into `instances/`):
  ```bash
  gizmo studio --port 4174
  ```
  Treat `gizmo.json` as the single source: Studio reads and writes nothing else besides `engine/config.json` and the view files.
- **`.tar` bundle** (`runtime/` + `engines/<slug>/pkg/` + `instances/<slug>/…` with a standalone `index.html` each; the same layout Gizmo Studio exports and imports):
  ```bash
  gizmo bundle                      # <project>.tar; unpack into the site's gizmo folder, e.g. public/gizmos/
  ```
  `--no-wasm` leaves the engine out. `gizmo bundle` compiles WASM with `wasm-pack` + safe `wasm-opt` flags (never `--all-features`).
- **Embed** on a page that loads `/gizmos/runtime/gizmo.css` and `/gizmos/runtime/gizmo-host.js`:
  ```html
  <figure class="gizmo" data-gizmo-src="/gizmos/instances/<slug>/"></figure>
  ```

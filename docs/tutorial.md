# Gizmo Studio & Data-Driven Workflows

Most interactive figures and animated schematics do **not** require writing custom Rust code. Using the pre-built `player` WASM applet (`engines/player/pkg/site_wasm.js`) and **Gizmo Studio** (`web/studio.html`), you can author, preview, and bundle figures purely from SVG + JSON assets.

---

## 1. Animated Schematic with Sliders (`keyframe-inspector`)

Use `keyframe-inspector` when you want sliders for every key in a `*.keyframes.json` file (voltages, currents, compartment activations) with automatic `*:phase` dash animation.

1. **From `cmos-gizmos`:** Draw your circuit, attach voltage/current/state probes, and click **Open in Studio →** (or export `<slug>.svg` + `<slug>.keyframes.json` and drop them into Studio).
2. **From Inkscape:** Name layers `key:<name>[:<stop>]=<coord>` on top of a `base` layer, save as `<slug>.src.svg`, and drop it onto **Gizmo Studio** (which compiles it in-browser via `gizmo-studio-wasm`, or run `gizmo compile-svg <slug>.src.svg -o <slug>` locally).
3. In Studio, keep **Engine** set to `keyframe-inspector (Sliders)`. Every non-`:phase` key appears automatically as a slider in the `nav` viewer.
4. Optionally restrict or label controls in **Instance Config JSON**:
   ```json
   {
     "labels": { "v(x)": "Output v(x)", "i(Mp:d)": "PMOS Current" },
     "units": { "v(x)": "V", "i(Mp:d)": "mA" },
     "params": ["v(x)", "i(Mp:d)"]
   }
   ```
5. Click **Download .tar** (data-only instance archive) or **Embed HTML**.

---

## 2. Protocol / Sequence Schematic (`fsm` & `stepper`)

Use `fsm` when multiple signals change together per state and only specific transitions should be enabled at each step.

1. Load your `<slug>.svg` + `<slug>.keyframes.json` into Studio and switch **Engine** to `fsm (Protocol / States)`.
2. Define states and allowed transitions in **Instance Config JSON** (or drop a `.fsm.json` file):
   ```json
   {
     "initial": "idle",
     "transition_s": 0.25,
     "action_order": ["pulse_a", "pulse_b", "pulse_c"],
     "states": {
       "idle": {
         "label": "Idle",
         "caption": "Send Pulse A first.",
         "values": {},
         "transitions": {
           "pulse_a": { "label": "Pulse A", "to": "seg_a" }
         }
       },
       "seg_a": {
         "label": "Seg A Active",
         "caption": "Now Pulse B is unlocked.",
         "values": { "syn_a1": 1.0, "seg_a": 1.0 },
         "transitions": {
           "pulse_b": { "label": "Pulse B", "to": "fired" }
         }
       },
       "fired": {
         "label": "Fired",
         "caption": "Sequence complete.",
         "values": { "seg_a": 0.4, "syn_b1": 1.0, "soma": 1.0 },
         "transitions": {}
       }
     }
   }
   ```
3. The `fsm` engine emits state-aware `capabilities_json()` on every transition, so either an auto-generated `nav` viewer or a plain-HTML `<div data-view="nav">` automatically enables valid buttons and disables invalid ones.
4. For simple linear walkthroughs, use the `"steps": [...]` shorthand (or `stepper` engine).

---

## 3. Pre-Recorded SPICE Simulation with Pause-Frames (`trace-player`)

Use `trace-player` to scrub and play back SPICE/CSV waveforms alongside an animated schematic, stopping at explained pause-frames.

1. Drop a `.raw` (ngspice/Xyce ASCII or binary), `.csv`, or `.psf` (ASCII) file onto **Gizmo Studio** (or convert offline with `gizmo convert-trace sim.raw -o <slug>.trace.json --time-unit ns`).
2. Studio switches the instance to `trace-player` and opens the **Pause Markers** editor in the sidebar.
3. Add or edit `StopMarker` pause-frames (`label`, `t`, `caption`). They render as faint dashed vertical lines on the `activity` timeline (`edit_markers` is `false` by default in published embeds so visitors cannot move them, or set `"edit_markers": true` in config if you want them draggable).
4. In **Nav items**, include `pause, reset, prev_marker, next_marker, stop_at_markers, play_speed, time_readout, caption` (or leave blank for defaults).

---

## 4. Testing Custom Rust Gizmos & Multiple Instances in Studio

When you build a custom simulation gizmo (`gizmo init my-sim`):

1. Build it for the browser:
   ```bash
   wasm-pack build --target web --release
   ```
   (or package it with `gizmo bundle --tar dist/my-sim.tar`).
2. Open **Gizmo Studio** (`studio.html`), click **Upload Engine (.js+.wasm / .tar)…**, and select `pkg/my_sim.js` + `pkg/my_sim_bg.wasm` (or `dist/my-sim.tar`). Enter the gizmo type name matched in `create_gizmo`.
3. Use **Instances → + Add / Dup** to test multiple independent configs (e.g., different DPC network JSONs) against the same loaded WASM engine without rebuilding.
4. On your website, deploy one applet per engine (`engines/<engine>/pkg/site_wasm.js`) so each page only downloads the single engine it uses.

---

## 5. Local Preview & Cross-Repo Handoff

From `/Users/johannes/Projects/gizmos`:

```bash
./scripts/build-gallery.sh
uv run python -m http.server 8000 --directory web
```

- Gallery: `http://127.0.0.1:8000/`
- Gizmo Studio: `http://127.0.0.1:8000/studio.html`
- To test the one-click handoff from a local `cmos-gizmos` editor (`http://127.0.0.1:8001/schem-editor.html?mode=wasm&studio=http://127.0.0.1:8000/studio.html`), click **Open in Studio →** in the schematic editor topbar.

# Gizmo Studio & Data-Driven Workflows

Most interactive figures and animated schematics do **not** require writing custom Rust code. Using the pre-built `player` WASM applet (`engines/player/pkg/site_wasm.js`) and **Gizmo Studio** (`web/studio.html`), you can author, preview, and bundle figures purely from SVG + JSON assets.

---

## 1. Animated Schematic with Sliders (`keyframe-inspector`)

Use `keyframe-inspector` when you want sliders for every key in a drawing's `keyframes.json` (voltages, currents, compartment activations) with automatic `*:phase` dash animation.

1. **From `cmos-gizmos`:** Draw your circuit, attach voltage/current/state probes, and click **Open in Studio →** (or export a view folder, `view.svg` + `keyframes.json`, and drop both into Studio).
2. **From Inkscape:** Name layers `key:<name>[:<stop>]=<coord>` on top of a `base` layer, save as `view.src.svg`, and load it into **Gizmo Studio** with **Load file…** (Studio compiles it with its `layered-svg` plugin, natively under `gizmo studio` and as WASM when hosted; it becomes the view's source in `gizmo.json` `sources`, and `view.svg` + `keyframes.json` are generated from it; locally, `gizmo generate` does the same).
3. In Studio, keep **Engine** set to **Direct Input** (`keyframe-inspector`). Every non-`:phase` key appears automatically as a slider in the `nav` viewer.
4. Optionally restrict or label controls in the **Engine** tab (Sliders editor, or **Config JSON (advanced)**):
   ```json
   {
     "labels": { "v(x)": "Output v(x)", "i(Mp:d)": "PMOS Current" },
     "units": { "v(x)": "V", "i(Mp:d)": "mA" },
     "params": ["v(x)", "i(Mp:d)"]
   }
   ```
5. Open the **Outputs** tab. It lists every file of the session `.tar` (click one to view it):
   ```text
   runtime/gizmo-host.js, runtime/gizmo.css
   engines/<pkg>/pkg/<module>.js, <module>_bg.wasm
   instances/<slug>/gizmo.json                     what the page loads
   instances/<slug>/engine/config.json             the engine's config ({} = none)
   instances/<slug>/views/<slot>/view.svg          each svg view's drawing …
   instances/<slug>/views/<slot>/keyframes.json    … and its keyframes
   instances/<slug>/index.html                     standalone page
   ```
   Click **Download .tar** and unpack it into the site's gizmo folder (e.g. `public/gizmos/`), or **Embed HTML** for the snippet to paste into a page: `<figure class="gizmo" data-gizmo-src="/gizmos/instances/<slug>/"></figure>` plus the two runtime links. **Import .tar…** on the Overview tab (or dropping the .tar on the preview) reopens the session; Studio also keeps the current session in the browser between visits.

---

## 2. Protocol / Sequence Schematic (`fsm`)

Use `fsm` when the figure moves through states and only some buttons make sense in each.

1. Pick **State Machine** (`fsm`) as the engine on the Overview tab and load your `view.svg` + `keyframes.json` (Engine tab → **Load file…**).
2. Build the machine in the **Engine** tab (or drop a `.fsm.json`). Each state has a label, a caption, **Set** rows and a **Transitions** table; the graph above draws one arrow per transition and highlights the preview's current state. Clicking a state (or opening its card) shows it in the preview.

A state is four things:

```json
{
  "initial": "idle",
  "transition_s": 0.3,
  "vars": { "n": 0, "max": 3 },
  "states": {
    "idle": {
      "label": "Idle",
      "caption": "{n} pulses so far",
      "set": { "v(x)": { "op": "=", "value": 0 } },
      "transitions": {
        "pulse": [
          { "guard": { "var": "n", "op": "<", "value": "max" }, "to": "active" },
          { "to": "full" }
        ]
      }
    },
    "active": {
      "label": "Active",
      "caption": "Pulse {n}",
      "set": { "v(x)": { "op": "=", "value": 1 }, "n": { "op": "+=", "value": 1 } },
      "after": [ { "delay_s": 1, "to": "idle" } ]
    },
    "full": {
      "label": "Full",
      "set": { "v(x)": { "op": "=", "value": "n" } },
      "transitions": { "again": { "to": "idle" } }
    }
  }
}
```

- **`set`**: what the state sets, by name: `{ "op", "value" }` with `op` one of `= += -= *= /=` and `value` a number or a variable name. Studio shows each as a row (key or variable, operator, value) and only accepts a number or a declared variable. A bare number means `=`; older string forms (`"n"`, `"n + 1"`, `"+= 1"`) are still read.
  - *Picture keys* (any name that is not a declared variable, e.g. the keyframe key `v(x)`): `= number` slides there over `transition_s`; `= variable` makes the key follow it live while in this state; `+=` etc. compute a new target from the current picture on entry and slide there.
  - *Variables*: assigned once when the state is entered. All values are read from before entry, so `"n": { "op": "+=", "value": 1 }` counts visits. Dividing by zero leaves the value unchanged.
- **`vars`**: memory that survives state changes, as a start value or `{ value, label, unit, readout }`. Each is shown as a number in the control bar unless `readout` is `false`, and `{n}` in a caption inserts it (`{{`/`}}` for literal braces).
- **Transitions** (one table in Studio, three JSON fields): `transitions` for events (an event id maps to one transition or a list tried in order), `after` for a delay in seconds, `always` for "as soon as the condition holds" (re-checked after every event, at most 16 in a row). Each event becomes an action in the gizmo's capabilities; its button text comes from the control bar (default: the id humanized, `raise_x` → "Raise x"). In Studio the Event column lists the gizmo's actions plus "after (s)", "as soon as" and "New event…". Each transition may have a `guard`: `{ "var", "op", "value" }` with `op` one of `== != < <= > >=` (default `!= 0`) and `value` a number or a variable name (older configs: `var2`), combined with `{ "all": [...] }`, `{ "any": [...] }`, `{ "not": {...} }`. Studio's If column parses text like `n >= max && armed` and rejects undeclared variables. A button whose transitions all fail their guard is disabled. A transition without `to` stays in the state.
- **Reset** returns to `initial` with start values and enters it again.
- **Step slider**: `"sequence": ["s1", "s2", …]` adds a Step slider and "Step k / n" readout for walkthroughs; **Start a linear walkthrough** in Studio creates states chained by `next_step` / `prev_step`. The old `"steps": [...]` shorthand and the `stepper` id still load in pages, and Studio converts them.
- **Go to state**: every graph with more than one state offers a `state` parameter (a choice; the value is the state's index in id order) that jumps straight there, keeping variables and setting nothing. It is listed in capabilities, so it can go in a custom control bar, but has `"auto_nav": false`, so automatic bars leave it out. Studio's state selection uses it, and in Studio the param's row under **Initial values** edits the config's `initial` instead.

Older configs keep working: per-state `values` (numbers for picture keys), `on_enter` / `on_exit` effect lists and transition effects (`do`: `set` / `add` with `min`/`max` / `toggle`) are still read. Studio turns `values` and plain on-enter assignments into Set rows and flags the rest as "kept, edit in Config JSON". A variable no longer drives a picture key just by sharing its name: bind it with a Set row (`"v(x)": { "op": "=", "value": "n" }`).

---

## 3. Pre-Recorded SPICE Simulation with Pause-Frames (`trace-player`)

Use `trace-player` to scrub and play back SPICE/CSV waveforms alongside an animated schematic, stopping at explained pause-frames.

1. Drop a `.raw` (ngspice/Xyce ASCII or binary), `.csv`, or `.psf` (ASCII) file onto **Gizmo Studio** (or convert offline with `gizmo convert-trace sim.raw -o <slug>.trace.json --time-unit ns`).
2. Studio switches the instance to `trace-player` and opens the **Pause Markers** editor in the **Engine** tab.
3. Add or edit `StopMarker` pause-frames (`label`, `t`, `caption`). They render as faint dashed vertical lines on the `activity` timeline (`edit_markers` is `false` by default in published embeds so visitors cannot move them, or set `"edit_markers": true` in config if you want them draggable).
4. In the **Controls** tab click **Customize layout** (it starts from exactly what the automatic bar shows) to arrange `pause`, `reset`, `prev_marker`, `next_marker`, `stop_at_markers`, `play_speed`, the `time` readout and the `caption` (or keep the automatic layout).

---

## 4. Testing Custom Rust Gizmos in Studio

When you build a custom simulation gizmo (`gizmo init my-sim`):

1. Package it: `gizmo bundle` writes `my-sim.tar` (release WASM + the project's instances), the same layout Studio exports.
2. Open **Gizmo Studio** (`studio.html`), pick **Upload custom engine…** in the engine dropdown on the Overview tab, and select `engines/my-sim/pkg/my_sim.js` + `my_sim_bg.wasm` (or the `.tar`). The module must export `gizmo_types()`; Studio registers every type it lists (`gizmo init` scaffolds it).
3. A Studio session holds several *instances* of one engine (the tab bar above the preview; **+** duplicates the active one). They share the engine, views and controls layout; each has its own slug, config, initial values and drawings. The session is saved in the browser and travels as the `.tar`.
4. On your website, deploy one engine folder per engine (`engines/<engine>/pkg/`), so each page only downloads the engine it uses.

---

## 5. How Studio Composes a Figure

Studio shows the instance tabs and live preview on the left and five tabs on the right, each marked ✓ when that part is configured and consistent with the rest (hover a ! for the problem). Until an engine is chosen (or a `.tar` imported), only Overview is active.

| Tab | Edits | Lands in |
| --- | --- | --- |
| **Overview** | engine choice / upload with its capabilities and config summary; the views and controls as chips (click to open, select to add); import, new session | `gizmo.json` `engine` |
| **Engine** | the instance's slug and files, the engine's editor, initial values, raw config JSON | `engine/config.json`; `gizmo.json` `values` |
| **Views** | figure panels: slot, channel, kind, drawing, panel columns | `gizmo.json` `views` (non-nav), `panel_columns`; `views/<slot>/` |
| **Controls** | the control bar(s) | `gizmo.json` `views.<nav slot>` (`items`, `html`, or nothing for auto) |
| **Outputs** | read-only: every file of the .tar, download, embed snippet | |

Studio offers gizmos' built-in engines: **Direct Input** (`keyframe-inspector`), **State Machine** (`fsm`) and **Trace Player** (`trace-player`). Engines from other repositories come with their plugins (dependencies of the Studio crate, e.g. **Dendrites** from dpc-gizmos in gizmos' `studio/`), and a project's own engine is listed first.

Studio has no per-engine layout code. Each engine describes itself through `capabilities_json()` (also available before mounting via the WASM export `gizmo_capabilities(type)`):

```json
{
  "views":    [{ "id": "schema", "label": "Schematic", "kinds": ["svg"] },
               { "id": "activity", "kinds": ["timeline"], "optional": true },
               { "id": "nav", "kinds": ["nav"], "optional": true, "multiple": true }],
  "params":   [{ "id": "speed", "kind": "float", "min": 0.1, "max": 4 }],
  "actions":  [{ "id": "reset", "label": "Reset" }],
  "readouts": [{ "id": "time", "label": "Time", "kind": "number", "unit": "s" }]
}
```

- The **Views** tab lists every figure view *slot* of the instance (the **Controls** tab holds the `nav` ones). Required views are added automatically; optional ones (and extra copies of `multiple` ones) come from **+ Add…**. A slot shows one engine *channel*; a second slot on the same channel gets its own id and a `channel` field in `gizmo.json`, e.g. a toolbar and a separate caption line both driven by `nav`.
- Selecting a view opens its **view editor**: SVG/keyframe assets for `svg`, props such as axis labels for `gpu`, and the drag-and-drop layout editor for `nav`.
- **Initial values** lists every parameter the engine offers. Moving a control updates the preview at once and stores the value in `gizmo.json` as `"values": { "<param>": <number> }` . Pages apply these after the views mount, so they work for any engine, GPU ones included. **Capture current** stores whatever the preview shows now.
- Engines with authoring needs add an **engine editor** to the Engine tab: slider labels, units and visibility for `keyframe-inspector`; pause markers for `trace-player`; the state machine (tables + drawn graph) for `fsm`. Plugins from other repositories bring their own (e.g. presets, inputs, compartments and synapses for `dpc-svg` in dpc-gizmos).
- The **Controls** layout editor lists everything the engine offers (items already placed stay listed even if the current config stops offering them, struck through) and stores groups of actions, params and readouts and stores them in `gizmo.json` as the nav view's `items`: ids, `{ "id", "label" }` for a renamed control, `{ "readout": … }`, and groups `{ "group": "Title", "items": [...] }`. The page's `nav` viewer draws exactly that, so `gizmo.json` is all Studio needs to reopen an instance. **Customize layout** starts from the bar the engine would build on its own.

New editors plug in from JS:

```js
import { registerEngineEditor, registerViewEditor } from './studio/registry.js';
registerEngineEditor('my-sim', { label: 'Network', render(container, ctx) { /* edit ctx.inst.configText */ } });
registerViewEditor('my-kind', { createPanel(view, gid) { /* … */ }, manifest(view) { return { kind: 'my-kind', ...view.props }; } });
```

`gizmo.json` carries `"version": 1`; the host and `gizmo validate` reject other versions; `gizmo validate` also rejects unknown fields and checks `channel`, nav markup, unknown view kinds, each instance's `engine/config.json` and every drawing against its keyframes.

---

## 6. Local Preview & Cross-Repo Handoff

From `/Users/johannes/Projects/gizmos`:

```bash
./scripts/build-gallery.sh
uv run python -m http.server 8000 --directory web
```

- Gallery: `http://127.0.0.1:8000/`
- Gizmo Studio: `http://127.0.0.1:8000/studio.html`
- To test the one-click handoff from a local `cmos-gizmos` editor (`http://127.0.0.1:8001/schem-editor.html?mode=wasm&studio=http://127.0.0.1:8000/studio.html`), click **Open in Studio →** in the schematic editor topbar.

# Gizmo Studio: figures without Rust

Most interactive figures and animated schematics need no Rust of your own. gizmos' player
packages (`keyframe-inspector`, `fsm`, `trace-player`) are compiled into **Gizmo Studio**
(`web/studio.html`, hosted next to the gallery; `gizmo studio` serves it locally). You make an
instance of one, fill in its blocks with Studio's editors, and download the result as a `.tar`
that is both a project and a publishable bundle. How packages, blocks and editors fit together:
[packages.md](packages.md).

Studio's layout: Studio starts with no instances: **+ New instance** makes one, empty or from the package's example. The main pane has
**Preview** plus a tab for each big block (a drawing, a state machine, a schematic); the sidebar
has a box for each small one (settings, the control bar, a recording) and the problem list. Each
block has an editor dropdown: Studio's own editors, the ones the package suggests by URL, and a
form built from the block's schema. A block that can be generated from another one offers
**Generate from…**; an adapted block shows read-only output and **Edit a copy**.

---

## 1. Animated schematic with sliders (`keyframe-inspector`)

Sliders for every key of a drawing's keyframes (voltages, currents, activations). Animation that
runs by itself, like a current's flowing dashes, is the drawing's own (an SVG `<animate>`); a key
only steers it (the current sets the dashes' speed and direction).

1. Make the drawing:
   - **schem** (cmos-gizmos): draw the circuit in the **Schematic** tab (schem's editor, loaded
     from its Pages); the drawing (`/views/schema`) is generated from it with SPICE-keyed
     keyframes; or
   - **by hand**: in the drawing's svg keyframe editor, load an SVG and add keys, or load an
     Inkscape file whose layers are named `key:<name>[:<stop>]=<coord>` over a `base` layer.
2. The control bar box (`/views/nav`) refines the automatic bar: `show` (ordered patterns, `*`
   matches anything), `hide`, `labels`, or `html` markup of your own.
3. **Download .tar**, unpack it into the site's gizmo folder, and embed (step 5).

---

## 2. Protocol / sequence schematic (`fsm`)

The figure moves through states, and only some buttons make sense in each. The machine
(`/engine`, type `player/fsm@1`) has its own editor tab: the graph, where you drag states to
place them and drag from a state's handle (●) onto another state to draw a transition (onto
empty space for a new state), and beside it the **memory** table. Clicking a state or a
transition opens it in a **State** or **Transition** panel; selecting one draws faint lines to
the memories it sets (a state) or reads (a transition's condition).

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
      "pos": [110, 80]
    },
    "active": {
      "label": "Active",
      "caption": "Pulse {n}",
      "set": { "v(x)": { "op": "=", "value": 1 }, "n": { "op": "+=", "value": 1 } },
      "pos": [330, 80]
    },
    "full": {
      "label": "Full",
      "set": { "v(x)": { "op": "=", "value": "n" } },
      "pos": [110, 200]
    }
  },
  "transitions": [
    { "from": "idle", "to": "active", "on": "pulse", "if": { "op": "<", "a": "n", "b": "max" } },
    { "from": "idle", "to": "full", "on": "pulse" },
    { "from": "active", "to": "idle", "after": 1 },
    { "from": "full", "to": "idle", "on": "again" }
  ]
}
```

- **`set`**: what the state sets, by name: `{ "op", "value" }` with `op` one of `= += -= *= /=` (default `=`) and `value` a number or a memory's name. This is the only way a machine changes anything; transitions only choose the next state.
  - *Picture keys* (any name that is not a memory, e.g. the keyframe key `v(x)`): `= number` slides there over `transition_s`; `= memory` makes the key follow it live while in this state; `+=` etc. compute a new target from the current picture on entry and slide there. Studio lists them in the State panel ("Sets in the picture").
  - *Memories*: assigned once when the state is entered. All values are read from before entry, so `"n": { "op": "+=", "value": 1 }` counts visits. Dividing by zero leaves the value unchanged. Studio edits them in the memory table's column for the selected state.
- **`vars`** (memories): kept across state changes, as a start value or `{ value, label, unit, readout }`. Each is shown as a number in the control bar unless `readout` is `false`, and `{n}` in a caption inserts it (`{{`/`}}` for literal braces).
- **`pos`**: where a state sits in the graph (states without one are laid out automatically).
- **`transitions`**: a list; each goes `from` a state `to` a state (the same one: it is entered again, so its `set` runs again, e.g. a counter of presses) on exactly one trigger: `on` an event (a button; `label` is its text, default the id humanized, `raise_x` → "Raise x"), `after` seconds in the state, or `always` (as soon as its condition holds; re-checked after every event, at most 16 in a row). Transitions from one state with the same trigger are tried in list order, and the first whose condition holds is taken; a button whose transitions all fail is disabled.
- **`if`** (a condition): a number, a memory's name, or `{ "op", "a", "b" }` with `op` one of `>= > <= < == !=`, `and`, `or`, or `not` (which takes only `a`); `a` and `b` are again any of these, so conditions nest. A value counts as true when it is not 0. In Studio you pick the operator (≥, ∧, ¬, …), and for each side a memory (x), a number (#) or a nested condition (( )).
- **Reset** returns to `initial` with start values and enters it again.
- **Step slider**: `"sequence": ["s1", "s2", …]` adds a Step slider and "Step k / n" readout for walkthroughs; **Start a linear walkthrough** in Studio creates states chained by `next_step` / `prev_step`.
- **Go to state**: every graph with more than one state offers a `state` parameter (a choice; the value is the state's index in id order) that jumps straight there, keeping variables and setting nothing. It is listed in capabilities, so it can go in a custom control bar, but has `"auto_nav": false`, so automatic bars leave it out. Studio's state selection uses it, and in Studio the param's row under **Initial values** edits the config's `initial` instead.

---

## 3. Recorded simulation with pause frames (`trace-player`)

Scrub and play back SPICE/CSV waveforms next to an animated schematic.

1. Upload the recording (`.raw` from ngspice/Xyce, ASCII or binary; `.csv`; `.psf` ASCII) in the
   **Recording** box; the import settings (signals, renames, time unit, point budget, edge
   markers) say how it becomes the trace (`/trace`, kept channels, renames, time window and unit, point budget, markers), which
   is regenerated whenever either changes.
2. Pause frames are the trace's markers (`label`, `t`, `caption`); they show as dashed lines on
   the `activity` timeline. **Edit a copy** on the trace makes it a held value you can edit.
3. The player settings box (`/engine`) sets speed, the mode (loop, once, or stop at each
   marker), scrubbing and zooming, and which drawing key each channel drives (by default the
   key named like the channel).

---

## 4. A gizmo of your own

A gizmo with an engine of its own is a Rust crate with a package (see
[packages.md](packages.md), "A gizmo's repository"); a copy of one of gizmos' examples
(`examples/<name>/`, its gizmos dependencies by git) is a good start. `gizmo dev` serves its instances live while you work; `gizmo bundle` writes
the `.tar`. To edit its instances in Studio, upload the package (**Packages…** → a wasm-pack
folder as `.tar`, or the URL its CI publishes), or add it to a Studio's crate (as
[gizmo-studio](https://github.com/jleugeri/gizmo-studio) does).

---

## 5. Publishing and local preview

A `.tar` from Studio or `gizmo bundle` unpacks to a static site (`gizmo-host.js`, `gizmo.css`,
`packages/<id>/`, `instances/<slug>/`). A page loads the runtime once and points figures at
instances:

```html
<link rel="stylesheet" href="/assets/gizmos/gizmo.css">
<script type="module" src="/assets/gizmos/gizmo-host.js"></script>

<figure class="gizmo" data-gizmo-src="/assets/gizmos/instances/my-figure/"></figure>
```

Locally, from the gizmos checkout:

```bash
./scripts/build-gallery.sh
gizmo studio
```

Studio is then at `http://127.0.0.1:4174/studio.html` and the gallery at
`http://127.0.0.1:4174/index.html`.

# Plugins: engines, view kinds, and instance editors

Status: design, not implemented. This document describes how gizmos is split into plugin crates so
that the `gizmos` repo stays generic (no circuits, no dendrites) and domain repos such as
`cmos-gizmos` bring their own engines and editors.

## The pieces of a gizmo

A deployed gizmo has three layers. Each is made of plugins, except the instance format itself:

| Layer | Example | Defined by | Shipped to readers |
|---|---|---|---|
| **Engine** | `fsm`, `trace-player`, `dpc-svg`, a circuit simulator | engine runtime crate | yes (WASM) |
| **View kind** | `svg`, `timeline`, `nav`, `gpu` | view-kind runtime crate | yes (runtime JS + Rust controller linked into engines) |
| **Instance** | one of the four neurons in a blog post, one of ten schematics | `instances/<slug>/` files | yes (plain files) |

An engine and a view kind are code. An instance is data: `gizmo.json`, `engine/config.json`, and
`views/<slot>/…`. The blog post's four neurons are four instances of one engine with the same view
kinds.

## Plugin crates

There are three roles. All are ordinary Rust crates (with embedded JS/CSS assets where they have a
UI); none is loaded dynamically.

### 1. Runtime crates (engine or view kind)

What readers download. A runtime crate **owns its config format**: the Rust types for
`engine/config.json` (engine) or for the view's files and props (view kind), with parsing and
validation. Nothing else may define those types.

- Engine runtime crate: implements `gizmo_core::Gizmo`, declares capabilities (views, params,
  actions, readouts, channels), and exposes `config_schema()` / `validate_config()`.
- View-kind runtime crate: the Rust controller engines link to drive the view (today
  `gizmo-keyframes` for `svg`, `gizmo-timeline` for `timeline`) plus the JS viewer the host
  registers with `registerViewer` (today built into `gizmo-host.js`).

### 2. Component studio crates (one per engine or view kind, optional)

The Studio tab for configuring that component, e.g. the FSM state/transition editor, the
keyframe-inspector slider table, the nav item/group editor. Depends on its runtime crate and uses its
types, so it can only write configs the runtime accepts.

These are generic and low-level: they edit one component's files directly and work for every
instance that uses that component. Where a studio part is tiny (nav's item list), a `studio` Cargo
feature on the runtime crate replaces the separate crate.

### 3. Instance editors

Domain editors for *what one instance shows*: schem (a circuit), a future neuron editor (a dendritic
tree). They are Studio-only; readers never need them, because their output is plain files in
formats that runtime crates already define.

An instance editor:

- keeps its own **source file** in the instance (e.g. `source/circuit.schematic.json`);
- **generates** some of the instance's component files from it: view content (`views/<slot>/view.svg`
  + `keyframes.json`), engine config (`engine/config.json`), or both;
- declares **which gizmo type it works on** (below), so Studio only offers it where it fits.

Example: a neuron editor draws the dendritic tree once and generates both the `dpc-svg` network
(`engine/config.json`) and the matching schema drawing (`views/schema/`). Today these are edited
separately and paired by hand through presets in `web/studio/engines/dpc.js`.

## Gizmo types: matching editors to instances

Every instance editor declares the gizmo type it works on as requirements, not as a name in a
central registry:

```rust
pub struct GizmoType {
    /// Engines whose config the editor understands, with the config format versions it supports.
    /// Empty: any engine (the editor writes view content only).
    pub engines: &'static [EngineReq],          // e.g. [EngineReq { id: "dpc-svg", config: 1..=1 }]
    /// View roles the editor fills, each needing a view of a given kind.
    pub views: &'static [ViewReq],              // e.g. [ViewReq { role: "drawing", kind: "svg" }]
    /// Engine channels the generated content binds to (checked against capabilities).
    pub channels: ChannelReq,                   // e.g. Any, or the channels a schematic animates
}
```

An instance matches if its engine is listed (or the list is empty), it has a view of each required
kind, and the engine's capabilities provide the required channels. Roles are mapped to the
instance's actual slot names when the editor is attached (see below), so an editor never assumes a
slot is called `schema`.

- The neuron editor: `engines: [dpc-svg]`, `views: [drawing: svg]`.
- schem generating only a drawing for a data-driven engine: `engines: []` (any),
  `views: [drawing: svg]`, `channels: the keyframe keys it animates`. With a circuit engine it would
  additionally list that engine and generate its config.

## Sources and generated files

`gizmo.json` records which editor owns which files:

```json
"sources": [
  { "editor": "schem", "file": "source/circuit.schematic.json",
    "roles": { "drawing": "schema" },
    "generates": ["views/schema/view.svg", "views/schema/keyframes.json"] }
]
```

Rules (generalizing today's `view.src.svg` rule):

- A generated file is **derived**. Component studio tabs show it read-only and point to the owning
  editor; `PUT /api/project.tar` and `gizmo validate` refuse/flag hand edits that diverge from the
  source.
- Each file has at most one owner. Files without an owner are edited directly by the component tabs.
- The source travels with the instance (in the tar, in the deploy tree). Readers ignore it.
- Without the editor installed, Studio still loads, previews, and saves the instance; the generated
  files are simply locked and the source is kept untouched.

`view.src.svg` becomes the first instance editor under these rules (the built-in layered-SVG editor,
`views: [drawing: svg]`), so there is one mechanism instead of a special case.

## Composition: two builds from one list

A small composing crate (e.g. in `jleugeri.github.io`, or a `studio-dist` crate) lists the plugins
it wants:

```toml
[dependencies]
gizmo-view-svg = "…"          gizmo-view-svg-studio = "…"
gizmo-view-timeline = "…"     gizmo-view-nav = { features = ["studio"] }
fsm-engine = "…"              fsm-engine-studio = "…"
dpc-engine = { git = "…" }    dpc-neuron-editor = { git = "…" }
schem-gizmo-editor = { git = "…cmos-gizmos" }
```

From that it builds:

1. **The runtime**: engines and view kinds only (what `site-wasm` does today with Cargo features).
   Studio crates never end up in readers' downloads because the runtime build doesn't depend on
   them.
2. **Studio**: everything. Its registry is generated from the dependency list (`inventory`-style
   registration or an explicit `register_all()` in the composing crate).

`gizmos` itself ships the generic pieces (svg, timeline, nav, gpu view kinds; the data-driven
`fsm`, `trace-player`, `keyframe-inspector` engines; the layered-SVG editor) and builds a Studio
with just those.

## Where the code runs

| Part | Local (`gizmo studio`) | Hosted Studio |
|---|---|---|
| Studio UI (JS) | browser | browser |
| Studio-side Rust: validation, SVG/source compilation, instance-editor generation, file IO | **native**, behind the `gizmo studio` HTTP API | WASM in the page |
| Engine preview | WASM (the exact artifact readers get) | WASM |
| Engines headless (`gizmo probe`, scripted checks) | native | — |

The JS UI calls one backend interface (`backend.compile(…)`, `backend.generate(editor, source)`,
`backend.save(…)`) implemented by HTTP locally and by WASM when hosted, the same split schem
already uses (API mode vs `?mode=wasm`). The native backend is also where an MCP layer for Studio
would attach.

## Interface sketch (`gizmo-plugin` crate in gizmos)

```rust
pub trait EngineRuntime  { fn id(&self) -> &str; fn config_version(&self) -> u32;
                           fn validate_config(&self, cfg: &serde_json::Value) -> Result<(), Vec<Issue>>; }
pub trait ViewKindRuntime { fn kind(&self) -> &str;
                           fn validate_view(&self, files: &ViewFiles, props: &serde_json::Value) -> Result<(), Vec<Issue>>; }

pub trait ComponentStudio { fn target(&self) -> Target;            // Engine(id) | ViewKind(kind)
                            fn ui(&self) -> UiAssets; }             // embedded ES module + CSS

pub trait InstanceEditor { fn id(&self) -> &str;
                           fn works_on(&self) -> GizmoType;
                           fn ui(&self) -> UiAssets;
                           /// source + role→slot mapping → generated files (paths relative to the instance)
                           fn generate(&self, source: &[u8], ctx: &GenerateCtx) -> Result<Vec<(String, Vec<u8>)>, Vec<Issue>>; }
```

The UI half stays JS (Studio and schem's editor are JS today); a plugin's `ui()` is an ES module
exporting `mount(container, api)` that Studio imports. The Rust half carries everything that must be
correct: types, validation, generation.

## Mapping of today's code

| Today | Becomes |
|---|---|
| `gizmo-keyframes` + svg viewer in `gizmo-host.js` | `svg` view-kind runtime |
| `gizmo-timeline` + timeline viewer | `timeline` view-kind runtime |
| nav viewer + `web/studio/views/nav.js` | `nav` runtime with `studio` feature |
| `web/studio/views/basic.js` | svg/timeline/gpu component studio parts |
| `gizmo-player` (fsm, trace-player, keyframe-inspector) | generic engine runtimes in gizmos |
| `web/studio/engines/{fsm,inspector,player}.js` | their component studio crates |
| `gizmo-author` + `gizmo-studio-wasm` (`view.src.svg`) | the layered-SVG instance editor + Studio backend |
| `gizmo-dpc` + `web/studio/engines/dpc.js` | move to a domain repo: dpc engine runtime + studio, later a neuron instance editor |
| `gizmo-arm2d`, `gizmo-wave2d`, `gizmo-domain-color`, `gizmo-scatter` | move out of gizmos (examples or domain repos) |
| schem's gizmo export (`export_gizmo`, `gizmo_view.rs`) | `schem-gizmo-editor` instance editor in cmos-gizmos |
| `site-wasm` features | the composing crate's runtime build |
| `web/studio/registry.js` (`registerEngineEditor`, `registerViewEditor`) | generated from the composing crate; adds `registerInstanceEditor` |

## Open questions

- **Engine config versioning**: `EngineReq` needs a config format version per engine; engines don't
  declare one today.
- **Instance editors that change the view set**: may an editor add/remove view slots, or only fill
  slots the instance already has? Proposal: only fill; Studio adds the slots when attaching.
- **Hosted Studio plugin set**: one hosted build with all public plugins, or one per site? The
  composing crate allows either.
- **UI API surface** for plugin modules (`api.readFile`, `api.writeSource`, `api.preview`, …) needs
  to be pinned down before the second editor is written.

## Order of work

1. `gizmo-plugin` interface crate; Studio backend interface (HTTP + WASM) over today's
   `gizmo-studio-wasm` functions.
2. `sources` in `gizmo.json`; port `view.src.svg` handling to the instance-editor mechanism.
3. Split the built-in engines and view kinds into runtime + studio parts; generate Studio's registry
   from a composing crate.
4. `schem-gizmo-editor` in cmos-gizmos as the first external instance editor.
5. Move dpc and the other domain engines out; neuron editor after that.

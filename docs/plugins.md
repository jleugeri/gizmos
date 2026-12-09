# Plugins: engines, view kinds, and instance editors

Status: steps 1–4 implemented (`gizmo-plugin`, `gizmo-studio`, the backend interface, `sources` with `layered-svg` as the first instance editor, Studio tabs as plugin crates whose UI Studio loads from the registry, engines declared by their runtime crates, composing builds, schem as the first external instance editor); the rest is design. This document describes how gizmos is split into plugin crates so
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
separately and paired by hand through presets in dpc-gizmos' `crates/gizmo-dpc-studio/ui/dpc.js`.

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

Rules:

- A generated file is **derived**. Studio shows it read-only and names the source and editor
  (replace the source, or **Detach source** to keep the files as plain files). `gizmo generate`,
  `gizmo dev` and `gizmo studio` (before Studio reads the project, and after it saves) rewrite
  generated files from their sources; `gizmo bundle` uses fresh output; `gizmo validate` reports
  stale ones and checks the entries (safe paths, one owner per file, roles attached to views of the
  kind the editor needs, editor output = `generates`).
- Each file has at most one owner. Files without an owner are edited directly by the component tabs.
- The source travels with the instance (in the tar, in the deploy tree). Readers ignore it.
- Without the editor installed, Studio still loads, previews, and saves the instance; the generated
  files are simply locked and the source is kept untouched.

`view.src.svg` is the first instance editor under these rules (`layered-svg`, `views: [drawing:
svg]`), so there is one mechanism instead of a special case. Implementation: `crates/gizmo-cli/src/sources.rs`
(CLI), `web/studio/sources.js` (Studio), backend `generate` (`POST /api/generate/<editor>` natively,
`generate()` in WASM).

## Composition: a Studio is a crate (implemented)

A Studio is a small crate that depends on gizmos' crates and on the plugin crates it wants, and
registers them. gizmos' own is `studio/` (Johannes' Studio, served on Pages next to the gallery);
anyone can assemble theirs the same way, anywhere. Cargo does the work: dependencies, local
checkouts (`[patch]`), the lockfile.

```toml
# studio/Cargo.toml
[dependencies]
gizmo-plugin = { path = "../crates/gizmo-plugin" }
gizmo-studio = { path = "../crates/gizmo-studio" }
schem-gizmo-editor = { git = "https://github.com/jleugeri/schem-gizmo" }
gizmo-dpc = { git = "https://github.com/jleugeri/dpc-gizmos", default-features = false, features = ["plugin"] }
gizmo-dpc-studio = { git = "https://github.com/jleugeri/dpc-gizmos" }

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
gizmo-cli = { path = "../crates/gizmo-cli" }

# the plugins depend on gizmos by git: one plugin interface, this checkout's
[patch."https://github.com/jleugeri/gizmos"]
gizmo-plugin = { path = "../crates/gizmo-plugin" }   # … and the other gizmos crates they use
```

```rust
// studio/src/lib.rs
pub fn registry() -> Registry {
    let mut reg = gizmo_studio::builtin_registry();
    reg.register(schem_gizmo_editor::Schem)
        .register(gizmo_dpc::plugin::DpcEngine)
        .register(gizmo_dpc_studio::DPC);
    reg
}
gizmo_studio::wasm_backend!(crate::registry);

// studio/src/main.rs
fn main() -> ExitCode { gizmo_cli::run_with(studio::registry()) }
```

The one crate gives both Studios, so a plugin is added once (a dependency and a `register` line):

- **WASM**: one module (`web/engines/studio/pkg/gizmo_studio.js`) that is both the hosted
  Studio's backend and the engine module of every plugin engine (`create_gizmo` goes through
  [`Plugin::create_gizmo`]). Studio previews all engines from it; no module per engine.
- **native**: the `gizmo` CLI with the same plugins (`gizmo studio`, `generate`, `validate`, …).

`scripts/build-studio.sh` builds the module and the plugins' UI files into `web/`
(`--install` also installs the `gizmo`); `scripts/build-gallery.sh` runs it, so Pages serves
`web/` with the gallery and Studio. `gizmo studio` locally serves the same `web/`.

`studio/` is a workspace of its own, so building gizmos never fetches the plugin repositories.
To work on a plugin repository side by side, patch its git URL to the local checkout in
`studio/.cargo/config.toml` (gitignored). Cargo still fetches a patched git repository, so each
plugin repository has to exist on GitHub. The Pages workflow reads private ones with the secret
`PLUGIN_REPOS_TOKEN`.

Readers never get Studio: a published page loads the runtime and its engine's own module. An
engine plugin may name a smaller `runtime` module at the web root (the player engines:
`engines/player/pkg/site_wasm.js`), which Studio exports ship; otherwise they ship Studio's module.
Projects with their own engine (dpc-gizmos) bundle it with `gizmo bundle`.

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

## Interface (`crates/gizmo-plugin`)

One trait, with the roles as data, so a crate that plays several roles (a view kind and its tab)
registers once:

```rust
pub enum Role {
    Engine { id: String, label: String, config_version: u32, runtime: Option<String> }, // created by Plugin::create_gizmo
    ViewKind { kind: String },
    Studio { target: Target },                 // Target::Engine(id) | Target::ViewKind(kind)
    InstanceEditor { works_on: GizmoType, source: SourceSpec },   // SourceSpec { suffix, path }
}

pub trait Plugin: Send + Sync {
    fn id(&self) -> &str;
    fn label(&self) -> &str { self.id() }
    fn roles(&self) -> Vec<Role>;
    /// Backend operations for the plugin's UI, called as `<id>/<op>`.
    fn ops(&self) -> Vec<OpInfo> { vec![] }
    fn call(&self, op: &str, args: &Value, data: &[u8]) -> Result<Value, String> { … }
    fn validate_engine_config(&self, engine: &str, config: &Value) -> Vec<Issue> { vec![] }
    /// source + role→slot mapping → generated files (paths relative to the instance)
    fn generate(&self, source: &[u8], ctx: &GenerateCtx) -> Result<Vec<GeneratedFile>, Vec<Issue>> { … }
}
```

`Registry` holds a build's plugins: `describe()` (what Studio's UI reads), `call("<id>/<op>", args,
data)`, `engine(id)`, and `editors_for(&InstanceInfo)` (the matcher above, with the candidate slots
per role).

## Studio backend (implemented)

`crates/gizmo-studio` composes Studio's registry (`builtin_registry()`): the `layered-svg` instance
editor (`compile` / `inspect` ops, `generate`) and the Studio-tab crates below, the engine ones by
Cargo feature (`player`, `dpc`; on by default). The same registry runs:

- natively in `gizmo studio`: `GET /api/plugins`, `POST /api/call/<plugin>/<op>` (body: JSON args,
  a newline, the raw payload; reply `{ "ok": … }` or `{ "error": … }`);
- as WASM in the hosted Studio (`web/engines/studio/pkg/gizmo_studio.js`: `describe()`, `call()`).

`web/studio/backend.js` picks one per page (native when `api/plugins` answers, else WASM;
`?backend=wasm` forces WASM) and exposes `await backend()` → `{ mode, plugins, call(path, args,
data) }`. Studio's UI only uses that.

## Studio tabs as plugin crates (implemented)

A plugin's UI is JS that ships inside its crate (`Plugin::ui()` → `UiAssets { entry, files }`,
embedded with `include_str!`; UI-only tabs use `gizmo_plugin::StudioTab`):

| Crate | Plugins (id → targets) | UI files |
|---|---|---|
| `gizmo-views-studio` | `views` → svg, timeline, gpu, `*`; `nav` → nav | `ui/basic.js`, `ui/nav.js` |
| `gizmo-player-studio` | `fsm`, `keyframe-inspector`, `trace-player` (+ `convert` op) | `ui/fsm*.js`, `ui/inspector.js`, `ui/player.js` |
| `gizmo-dpc-studio` (dpc-gizmos) | `dpc-svg` | `ui/dpc.js` |

At startup Studio imports `studio/plugins/<id>/<entry>` for every plugin the backend lists; the
module registers its editors (`registerEngineEditor` / `registerViewEditor`) and imports Studio's
helpers as `../../ui.js`, `../../registry.js`, `../../backend.js`, `../../sources.js` (that is
the UI API for now). `gizmo studio` serves the files from the binary; for the hosted Studio,
`gizmo export-plugins web/studio/plugins` writes them out (`scripts/build-gallery.sh` does; the
folder is gitignored). A test in `gizmo-studio` checks every plugin's entry and relative imports.

## Engines as plugins (implemented)

The runtime crates declare their engines behind a `plugin` Cargo feature: `gizmo-player`
(`gizmo_player::plugin::PlayerEngines`, id `player`: keyframe-inspector, fsm, trace-player) and,
in dpc-gizmos, `gizmo-dpc` (`gizmo_dpc::plugin::DpcEngine`, id `dpc`: dpc-svg). Each `Role::Engine` carries the
engine's id, label and config version, and the plugin creates the engine
(`Plugin::create_gizmo`): that is how Studio's one WASM module runs every engine, and how the
default `validate_engine_config` loads a config the way the runtime does, so `gizmo validate`
reports a config the engine would reject.

Studio's engine menu is the `engine` roles of the plugin list, in registration order (then any
custom engine of the project or session). The instance a session starts from when it first
switches to an engine is the engine editor's `demo` (`registerEngineEditor(id, { demo })`); its
files ship in the Studio tab plugin under `demo/` and are addressed relative to the module
(`new URL('demo/…', import.meta.url)`). A project that builds its own engine with a plugin's id
(say dpc-gizmos' `dpc-svg`) runs its own build in Studio, under the plugin's label.

## schem as an instance editor (implemented)

`schem-gizmo-editor` (in cmos-gizmos' workspace, `crates/schem-gizmo-editor`) is the `schem`
instance editor. It works on any engine with an svg view (`views: [drawing: svg]`); source
`views/<slot>/view.schematic.json` (suffix `.schematic.json`); it generates `view.svg` +
`keyframes.json` with `schem_layout::gizmo_view`, the same function as schem's `export_gizmo` and
the editor's Studio hand-off. gizmos' `studio/` includes it, so the hosted Studio and the `gizmo`
it installs have it.

Instance editors declare their source (`SourceSpec { suffix, path }`): Studio hands a dropped file
to the editor whose suffix it ends with (longest wins), attaches the editor's view roles to the
instance's views and stores the source at `path` (`{role}` → slot). A plain `gizmo` without the
editor keeps the source and files untouched and warns that it cannot check them.

The schem editor's **Open in Studio** hand-off now sends the schematic too (`sourceName`,
`source`): a Studio with `schem` attaches it as the view's source, others take the drawing as plain
files.

## Domain engines out of gizmos (implemented)

gizmos keeps the generic pieces: the runtime and view kinds, the data-driven player engines
(`site-wasm`, `engines/player/pkg/`), Studio and its view and player tabs, and the CLI.
Every domain engine is a gizmo project of its own (a cdylib engine crate plus `instances/`):

- **dpc-gizmos** (its own repository): `gizmo-dpc` (the `dpc-svg` engine and its plugin),
  `gizmo-dpc-studio` (the Dendrites tab), the four blog instances (the root crate is their engine
  module), and the GPU explorer as a project in `explorer/`. gizmos' `studio/` includes the two plugin crates. `scripts/publish-blog.sh` bundles the instances into the
  blog.
  blog.
- **`examples/`** in gizmos: `arm2d`, `domain-color`, `wave2d`, `scatter`. Each has its own
  `[workspace]` and is excluded from gizmos', so `cargo build --workspace` does not build them.
  `scripts/build-gallery.sh` bundles them into `web/examples/<name>/` and the gallery links to
  their pages. `gizmo init --example <name> [--dir <d>]` scaffolds a copy, its path dependencies
  turned into `git = …` (or `--core-path` for a local checkout); the files are embedded only
  when `gizmo` is built with feature `examples`
  (`cargo install --path crates/gizmo-cli --features examples`), otherwise the command says how to
  get them.

## Mapping of today's code

| Today | Becomes |
|---|---|
| `gizmo-keyframes` + svg viewer in `gizmo-host.js` | `svg` view-kind runtime |
| `gizmo-timeline` + timeline viewer | `timeline` view-kind runtime |
| nav viewer + nav editor | `nav` runtime + `nav` tab in `gizmo-views-studio` (tab done) |
| svg/timeline/gpu editors | `views` tab in `gizmo-views-studio` (done) |
| `gizmo-player` (fsm, trace-player, keyframe-inspector) | generic engine runtimes in gizmos; `player` engine plugin (done) |
| fsm / inspector / trace-player editors | `gizmo-player-studio` (done) |
| `gizmo-author` (`view.src.svg`) | the `layered-svg` instance editor in `gizmo-studio` (done) |
| `gizmo-dpc` (`dpc` engine plugin) + `gizmo-dpc-studio` | the dpc-gizmos repository (done); a neuron instance editor next |
| `gizmo-arm2d`, `gizmo-wave2d`, `gizmo-domain-color`, `gizmo-scatter` | example projects in `examples/` (done) |
| schem's gizmo export (`export_gizmo`, `gizmo_view.rs`) | `schem-gizmo-editor` instance editor in cmos-gizmos |
| `site-wasm` features | `site-wasm` builds only the player engines; every other engine is its project's own cdylib (done) |
| `web/studio/registry.js` (`registerEngineEditor`, `registerViewEditor`) | filled by plugin UI modules loaded from the registry; the engine list comes from `engine` roles (done); `registerInstanceEditor` when an instance editor gets a UI |

## Open questions

- **Engine config versioning**: engines declare `config_version` (all 1 today), but configs don't
  carry a version yet, so `EngineReq` can only check the engine's current one.
- **Instance editors that change the view set**: may an editor add/remove view slots, or only fill
  slots the instance already has? Proposal: only fill; Studio adds the slots when attaching.
- **Hosted Studio plugin set**: one hosted build with all public plugins, or one per site? The
  composing crate allows either. cmos-gizmos builds its Studio locally only so far (its Pages
  workflow would need a gizmos checkout).
- **UI API surface** for plugin modules (`api.readFile`, `api.writeSource`, `api.preview`, …) needs
  to be pinned down before the second editor is written.

## Order of work

1. ✓ `gizmo-plugin` interface crate; Studio backend interface (HTTP + WASM) in `gizmo-studio`.
2. ✓ `sources` in `gizmo.json`; `view.src.svg` handled as the `layered-svg` instance editor.
3. ✓ Studio tabs split into plugin crates, UI loaded from the registry; engines declared by their
   runtime crates (`Role::Engine`, config validation), demos in the tabs.
4. ✓ Composing builds (`gizmo_cli::run_with`, `wasm_backend!`); `schem-gizmo-editor` in
   cmos-gizmos as the first external instance editor. The Studio is one crate, `studio/`, with
   every plugin engine in its WASM module.
5. ✓ dpc moved to its own repository (below); arm2d, wave2d, domain-color and scatter became
   example projects in `examples/`.
6. The neuron instance editor in dpc-gizmos.

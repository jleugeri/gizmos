# Gizmo packages: one gizmo, one crate (design)

Status: steps 1–5 of the work plan are implemented: the `gizmo-package` crate, the CLI, the core
components, Studio and the page runtime, and the existing gizmos ported (gizmos' player packages
and examples, schem, dpc). Packages are now the only model; the plugin model they replaced
(engine roles, Studio tabs, engine editors, `gizmo.json` projects) is gone. The work plan is at
the end.

## Summary

- A **gizmo is one Rust crate**. Its author picks components (an engine, viewers, controls) from
  the core crates or writes their own, connects them, and implements one trait.
- The compiled gizmo is a **package**: one WASM module plus UI files. It describes itself through
  functions Studio calls: what an instance consists of, which editors can fill each part, whether an
  instance is consistent.
- An **instance** is one authored document made of typed **blocks** (a circuit, a state machine,
  a control panel, a few parameters), plus assets it references and the files generated from it.
- **Studio knows no domain.** When a package is loaded, it asks for the manifest, creates an
  instance from the package's demo or defaults, and shows the editors the manifest names: big ones
  as tabs in the main pane next to **Preview**, small ones as boxes in the sidebar. A form from the
  block's JSON Schema is always available.
- **Editors are chosen by type**: any editor that handles a block's type can edit it. The crate
  that defines a type brings its editor along (its files embedded), so a Studio built with that
  crate serves the editor itself; packages may also suggest editors by URL.
- **Adaptors** let a block of one type serve where another is required (a `dpc/neuron` where a
  `gizmo/keyed-svg` is needed). Editing a block through an adaptor converts it.
- **The package validates**, Studio routes each problem to the editor that owns its block.
- **Published output** is the package's runtime module plus the generated files. Studio, editors
  and adaptors never ship to readers.

## Terms

| Term | Meaning |
|---|---|
| **Component** | A reusable crate: an engine (`event-trace-player`), a viewer (`svg-viewer`), controls (`basic-ui`), or a domain crate (schem, dpc) with its types, adaptors and editors. |
| **Gizmo package** | One crate combining components; compiled to one WASM module plus UI files. Implements `GizmoPackage`. |
| **Instance** | One concrete use of a package: a document of blocks, assets, and generated files. |
| **Block** | One part of the instance document, at a JSON Pointer (`/model`, `/views/controls`), with a required type. |
| **Type** | A namespaced, versioned data format: `gizmo/keyed-svg@1`, `gizmo/form@1`, `schem/schematic@1`, `dpc/network@1`. |
| **Adaptor** | Rust code in a package that turns one type into another (`dpc/network@1 → gizmo/keyed-svg@1`). |
| **Editor** | A UI that edits blocks of the types it declares. Runs in a frame; talks to Studio by messages. |
| **Asset** | A file next to the instance document that a block references (a recorded trace). |
| **Generated file** | Output of the package from the document and assets (drawings, keyframes, engine data). |

## The package contract

### The Rust trait

In `crates/gizmo-package`:

```rust
pub trait GizmoPackage: Send + Sync {
    /// What Studio needs: the blocks of an instance, their types, editors, adaptors, views.
    fn manifest(&self) -> Manifest;
    /// The instance a new session starts from.
    fn demo(&self) -> Option<Instance> { None }
    /// Problems in an instance, each at a JSON Pointer (`/network/neurons/1/name`).
    fn validate(&self, inst: &Instance) -> Vec<Issue>;
    /// The files derived from the instance, with their provenance.
    fn generate(&self, inst: &Instance) -> Result<Generated, Vec<Issue>>;
    /// What this instance provides and consumes.
    fn interface(&self, inst: &Instance) -> Result<Interface, Vec<Issue>>;
    /// Run it.
    fn create(&self, inst: &Instance) -> Result<Box<dyn Gizmo>, Vec<Issue>>;
    /// Run it on a WebGPU canvas (feature `gpu`; defaults to `create`).
    fn create_gpu(&self, inst: &Instance, gpu: &GpuContext) -> Result<Box<dyn Gizmo>, Vec<Issue>>;
    /// The document with every adapted block replaced by the adaptor's output.
    fn resolve(&self, inst: &Instance) -> Result<Instance, Vec<Issue>>;
}

fn packages() -> Packages { let mut p = Packages::new(); p.add(my_gizmo::package()); p }
gizmo_package::export!(packages);
```

`Instance` is the document plus its assets (path → bytes). `Packages` holds the packages of one
module (one for an uploaded gizmo, several for a Studio) and answers in JSON; `export!` turns it
into WASM functions: `package_contract`, `package_manifests`, `package_demo(id)`,
`package_validate(id, doc, assets)`, `package_generate` (a `Map` path → bytes, or throws the issues),
`package_interface`, `package_resolve` (the document with adapted blocks filled in),
`package_create` (a `GizmoHandle`) and `package_create_gpu(id, doc, assets, view, canvas)` (a
`Promise` of one, for engines with GPU views; the module must be built with gizmo-package's `gpu`
feature). The gizmo crate
needs no `wasm-bindgen` dependency of its own. A package compiled into a Studio and an uploaded one
are called the same way; the native `gizmo` calls `Packages` directly.

### Components keep packages small

Writing `manifest`/`validate`/`generate` by hand for every gizmo would repeat the same code. Each
component implements a smaller trait: the blocks it adds and their types, the names it provides
and consumes, its own validation, and its adaptors. A package mostly lists components and connects
them; a builder implements `GizmoPackage` from that:

```rust
pub fn package() -> Package {
    Package::new("dpc-replay", "DPC trace replay", env!("CARGO_PKG_VERSION"))
        .block(Block::typed::<Network>("/network", "dpc/network@1", "Network").main())
        .block(Block::typed::<KeyedSvg>("/views/neuron", "gizmo/keyed-svg@1", "Neuron").main())
        .adapt("/views/neuron", "/network", dpc::Layout)          // or drawn by hand
        .block(Block::form::<PlayerOptions>("/engine", "Player"))  // a sidebar form
        .component(SvgViewer::new("neuron", "/views/neuron"))
        .component(SvgViewer::new("raster", "/views/raster"))
        .component(BasicUi::play_pause("/controls"))
        .check(|inst, issues| { /* rules across blocks */ })
        .engine(|inst| Ok(Box::new(Replayer::new(&inst.typed::<PlayerOptions>("/engine")?)?)))
        // or, for WebGPU views: .gpu_engine(Replayer::capabilities, |inst, gpu| …)
        .with_demo(include_str!("../demo/replay.instance.json"))
}
```

`Block::typed`, `Block::form` and `Block::opaque` make blocks (`.main()`, `.optional()`,
`.suggest_editor(url)`, `.default_value(v)`); `adaptor(id, from, to, fn)` makes an adaptor from a
function; `Component` has `blocks`, `views`, `adaptors` (added to the package with the component,
so a domain crate can bring a block and the adaptor that fills a core block from it, as
`schem_gizmo::SchemDrawing` does), `interface`, `validate` and `generate`, each seeing
the instance with adapted blocks filled in; `validate` and `generate` also see the instance's whole
interface (the engine's plus every component's), so controls can be computed from it.
`ViewSlot::prop` gives a viewer settings shared by every instance (`aspect_ratio`, axis labels). Without a demo, a new instance gets the blocks'
default values. `Package` validates in this order: the `gizmo` field, every block (missing,
adaptor marker, the block's type), adaptors, then components and `check`s; later stages run only
when the earlier ones found no error.

Block data are Rust types with `serde` and `schemars::JsonSchema`; their JSON Schema (with doc
comments as descriptions, ranges, enums) is what Studio's forms are built from. Loading the
document into those types is the first stage of validation.

### The manifest

```json
{
  "contract": 1,
  "id": "dpc-replay", "label": "DPC trace replay", "version": "0.1.0",
  "blocks": [
    { "at": "/network", "type": "dpc/network@1", "label": "Network",
      "place": "main", "suggested_editors": ["https://…/dpc-gizmos/editors/network/"] },
    { "at": "/views/neuron", "type": "gizmo/keyed-svg@1", "label": "Neuron drawing",
      "place": "main", "adaptors": [{ "id": "dpc/layout@1", "from": "/network" }] },
    { "at": "/engine", "type": "gizmo/form@1", "schema": { … }, "label": "Player", "place": "sidebar" },
    { "at": "/engine/trace", "type": "gizmo/asset@1", "accepts": ["event-trace@1"], "place": "sidebar" },
    { "at": "/views/raster", "type": "gizmo/form@1", "schema": { … }, "label": "Raster", "place": "sidebar" },
    { "at": "/controls", "type": "gizmo/controls@1", "place": "sidebar" }
  ],
  "views": [
    { "slot": "neuron", "kind": "svg" },
    { "slot": "raster", "kind": "svg" },
    { "slot": "controls", "kind": "nav" }
  ],
  "bindings": { "provides": "/engine/trace", "consumes": ["/views/neuron", "/views/raster"] },
  "demo": "demo/replay.instance.json"
}
```

- `type` is always a type name; plain form blocks are `gizmo/form@1`. `schema` (JSON Schema,
  from the block's Rust type) is there whenever the package knows it, and Studio's fallback form
  is built from it.
- `place` is `main` (a tab in the main pane) or `sidebar` (a box).
- `adaptors` lists the ways this block can be produced from another block (below).
- `suggested_editors` are URLs for types Studio may not have an editor for.

## A gizmo's repository

```text
<repo>/Cargo.toml                                lib (cdylib + rlib) and a `gizmo` binary
<repo>/src/lib.rs                                pub fn packages() -> Packages; export!(packages)
<repo>/src/bin/gizmo.rs                          gizmo_cli::run_with_packages(my_gizmo::packages())
<repo>/instances/<slug>/instance.json            the instance document
<repo>/instances/<slug>/assets/…                 files it references
<repo>/instances/<slug>/generated/…              written by `gizmo generate` (+ provenance.json)
```

`gizmo-cli` is a native-only dependency
(`[target.'cfg(not(target_arch = "wasm32"))'.dependencies]`). Any `gizmo` run on such a
repository (`validate`, `generate`, `new`, `packages`) hands the command to the repository's own
(`cargo run --bin gizmo`), so the installed `gizmo` works there without knowing the package; a
Studio's `gizmo` (`run_with_packages` too) knows its preinstalled packages directly.

| Command | Does |
|---|---|
| `gizmo packages [--json]` | the packages this `gizmo` has (manifests as JSON) |
| `gizmo new <slug> [--gizmo <id>] [--dir <repo>]` | `instances/<slug>/instance.json` from the demo (or the blocks' defaults) |
| `gizmo validate [repo]` | every instance with its package; issues as `instance.json#/pointer: message`; missing or stale `generated/` as warnings |
| `gizmo generate [repo]` | rewrites each instance's `generated/` |
| `gizmo dev [repo]` | serves the bundle layout live (below) |
| `gizmo bundle [repo]` | the bundle as a `.tar` |
| `gizmo studio [--web <dir>]` | serves Studio (`web/studio.html` of the gizmos checkout `gizmo` was built from) |

## The instance document

One authored document per instance, `instances/<slug>/instance.json`:

```json
{
  "gizmo": "dpc-replay@0.1.0",
  "caption": "Two neurons replaying run 3",
  "network": { …dpc/network@1… },
  "views": {
    "neuron": { "adapted": { "by": "dpc/layout@1", "from": "/network" } },
    "raster": { "row_height": 4, "window_ms": 500 }
  },
  "engine": { "speed": 1.0, "trace": { "asset": "assets/run3.bin", "type": "event-trace@1" },
              "bind": { "n1.spike": "n1.soma", "n2.spike": "n2.soma" } },
  "controls": { "buttons": ["play", "pause", "reset"] },
  "values": {}
}
```

- **Assets** (`assets/…`) sit next to the document; blocks reference them. Large and binary inputs
  never go inside the document.
- **Generated files** (`generated/views/neuron/view.svg`, `keyframes.json`, …) are written by
  `generate`. Each records the document revision and adaptor version it came from, so Studio and
  `gizmo validate` see stale output. They are never edited.
- The instance stores data and provenance only; which editor was used is not recorded.
- **`layout`** (optional) is for the page, not the package: `columns` (the panels' grid columns)
  and `views: { <slot>: { aspect_ratio, … } }`, which override the view's settings from the
  manifest for this instance.

## Types and editors

- **Names** are namespaced and versioned: core types under `gizmo/` (`keyed-svg`, `controls`,
  `form`, `asset`), domain types under their crate (`schem/schematic`, `dpc/network`).
- **Editors declare** the types and version ranges they handle (`dpc/network@1.x`).
- **The editor dropdown** of a block lists, in order: Studio's own editors for its type, the
  editors its packages bring, the package's `suggested_editors`, editors the user added by URL
  (remembered by Studio). Each entry
  shows where it loads from. The schema form is always the last option.
- **The choice is a preference** (stored per project or in Studio), not instance data: the same
  instance opens in a Studio with other editors.
- **Placement**: `main` editors are tabs in the main pane, next to **Preview** (all views, live).
  `sidebar` editors are labelled boxes in the sidebar.

## Adaptors

A block requires a type; an instance may hold a different type in it when an adaptor connects them.
`gizmo/keyed-svg@1` for the neuron drawing can be:

- **held directly**: a drawing made by hand in a keyed-svg editor (the svg keyframe editor); or
- **adapted**: generated from `/network` by `dpc/layout@1`; the block then shows read-only output,
  and the network is edited with its own editors.

Rules:

- Adaptors are Rust, inside packages: `validate`, `gizmo generate` and publishing must regenerate
  without any editor open.
- One step only (no chains) until a case needs more.
- **Editing an adapted block converts it**: the block becomes a plain held value (a copy of the
  current output, from `package_resolve`) and stops following its source. Studio offers this as
  an explicit action (**Edit a copy**), and **Generate from…** turns a held block back into an
  adapted one. An
  overlay that keeps hand edits across regeneration (a patch keyed by element ids) can be added
  later as an optional field; it is not part of version 1.
- Adaptors must give output elements stable, meaningful ids (`n2-b3`), which keeps keyframes,
  bindings and a future overlay meaningful across regeneration.

## Interface and bindings

`interface(inst)` reports what this instance provides and consumes: the trace's signals, the
drawing's keyframe keys, the controls' actions. Bindings between them are instance data (the
`bind` table above). The sidebar box of a block that has bindings gets both lists to offer a mapping
UI; `validate` reports names bound to nothing. Controls are computed from the interface and the
controls block's rules (a button per action, a slider per input), so a network with more neurons
gets more controls without anyone editing them.

## Validation

After every change Studio sends the document to `validate`. Each `Issue` has a severity, a message
and a JSON Pointer. Studio gives each issue to the editor that owns the longest matching block
pointer (`/network/neurons/2` → the network editor); issues outside every block show in the
sidebar's problem list. The package is the only authority on validity; editors display what it
reports.

## Editors: the message protocol

Editors run in frames. Preinstalled editors are served from Studio's origin and may load Studio's
WASM module; URL editors are cross-origin, bring their own code, and can only talk to Studio by
messages. Version 1 of the protocol:

| Direction | Message | Content |
|---|---|---|
| editor → Studio | `ready` | protocol version, types handled |
| Studio → editor | `load` | block value, `blockType`, JSON Schema, label, issues for this block |
| Studio → editor | `issues` | updated issues for this block |
| Studio → editor | `context` | read-only: the whole document, the interface |
| editor → Studio | `change` | the new block value |
| editor → Studio | `request-context` | ask for `context` |

Studio applies a `change`, runs `generate` and `validate`, refreshes Preview and sends `issues`.
Undo and redo stay inside the editor for its block; Studio keeps the document history.

Every message is an object `{ gizmoEditor: 1, type, … }`; Studio only accepts messages from the
frame it opened (and its origin), and sends to that origin only. An editor uses
`web/studio/editors/protocol.js` (`connect({ types, load, issues, context })` → `change(value)`,
`requestContext()`), or the same few lines of its own. Issue pointers are relative to the block.
Studio's preinstalled editors: the svg keyframe editor (`gizmo/keyed-svg@1`), the state-machine
editor (`player/fsm@1`), a file picker (`gizmo/asset@1`) and the schema form (any type).

**Editors that come with packages.** Editors of domain types live with the crates that define
the types: a `gizmo_package::Editor` (`id`, `label`, `types`, `entry`, and its `files` embedded in
the crate), returned by a component's `editors()`. The module exports them
(`package_editors()`), and a Studio's build writes their files next to its module
(`gizmo editors web/engines/studio/editors`, in scripts/build-studio.sh). Studio opens
`editors/<id>/<entry>` with `?module=<its module's URL>`, so an editor that needs Rust uses the
module's exports: schem's editor (`schem/schematic@1`, schem-gizmo feature `editor`) runs its
layout session `SchemSession` from Studio's module. The dpc network editor (`dpc/network@1`,
gizmo-dpc feature `editor`) is plain JS. Neither is hosted anywhere else: Studio is the online
editor. Leave the `editor` features off in a published runtime module.

## Studio

- **Packages come from three places**, treated the same: compiled into the Studio crate
  (`studio/`), uploaded (`.tar`: module plus UI files), or loaded from a URL (a gizmo repository's
  CI publishes its package). An instance records the package id and version; a URL package also
  where it came from.
- **New instance**: from the package's demo, else from defaults of every block's type.
- **Main pane**: tabs for `main` editors, plus **Preview**. A package without `main` blocks has
  only Preview.
- **Sidebar**: one box per `sidebar` block, the instance's caption and values, the problem list,
  and the editor dropdowns.
- **Export**: instance documents, assets and generated files into a project, or a bundle with the
  package's runtime module and the generated files.

Implemented in `web/studio.html` (`web/studio/`):

| File | Does |
|---|---|
| `packages.js` | package sources: Studio's module (`studio/`, `gizmo_package::export!`), an uploaded wasm-pack folder (.tar), a URL (also `?package=<url>`) |
| `app.js` | instances, main-pane tabs and Preview, sidebar boxes, editor dropdowns (choice remembered per package and block), issue routing, session in IndexedDB, .tar import and export |
| `forms.js` | forms from JSON Schema (objects, maps, lists, options, enums, numbers with ranges); issues shown at their field |
| `frames.js` | editor frames, protocol v1 (cross-origin editors get a sandboxed frame) |
| `editors/` | the preinstalled editors (`keyed-svg.html`, `fsm/`) and `protocol.js` |
| `doc.js` | JSON Pointers, issue routing |

**Opening an instance from another page**: a page that opens Studio (`window.open`) gets
`{ gizmoStudio: 1, type: 'ready' }` and answers `{ gizmoStudio: 1, type: 'open', slug, doc,
assets? }`; Studio adds the document as a new instance (the version in `"gizmo"` may be left out;
required blocks left out get their defaults). Only the opener is listened to. schem's
"Open in Studio →" sends a `keyframe-inspector` instance whose drawing is adapted from the
schematic.

Packages run as WASM in the page, also under `gizmo studio`. The export is both a project and a
bundle (below). One session, one IndexedDB store; the session keeps uploaded packages and package
URLs.

## Publishing

A bundle (`gizmo bundle`, or Studio's export) is a static site:

```text
index.html                                  one <figure data-gizmo-src="instances/<slug>/"> each
gizmo-host.js, gizmo.css                    the page runtime
packages/<id>/package.js, package_bg.wasm   the package's module (wasm-pack --out-name package)
instances/<slug>/instance.json, assets/…    the instance
instances/<slug>/generated/…                its generated files (views/<slot>/view.svg, …)
```

The page runtime sees `instance.json` in a `data-gizmo-src` folder, loads the module (the
figure's `data-package`, else `../../packages/<id>/package.js`), creates the engine with
`package_create` from the document and the files it references, and builds the views from the
manifest and the generated files. `definePackageInstance(fig, { module, doc, assets, file, text })`
does the same from memory (Studio's Preview). A package instance with GPU views is created on the
first canvas (`package_create_gpu`); further GPU views attach to it.

`gizmo bundle` on package instances builds the module from the repository (`--module <dir>` takes
a built one, `--no-wasm` none). `gizmo dev` serves the same layout live: it rebuilds the module and
regenerates (through the repository's own `gizmo`) when the Rust code changes, and regenerates when
an instance changes.

A published gizmo loads the package's runtime module and each instance's generated files and
assets it reads at runtime. Editors, adaptors, schemas and Studio are not shipped. The runtime
module may be smaller than the Studio module (no adaptors, no validation), built from the same crate
with a feature.

## Versioning

- `contract` versions the package functions and the manifest format.
- The editor protocol has its own version, sent in `ready`.
- Every type is versioned; a package may migrate older blocks when it loads them
  (`.migrate(1, |old| …)`), or `validate` says why it cannot.
- An instance records the package version that last wrote it.

## Core components

`gizmo-components` has the parts most gizmos are built from:

| Component | Block (type) | View | Generates |
|---|---|---|---|
| `SvgView::new(slot)` | `/views/<slot>` (`gizmo/keyed-svg@1`: `svg` text or `{asset}`, `keyframes`) | `svg` | `views/<slot>/view.svg`, `keyframes.json` |
| `NavBar::new(slot).rules(Controls)` | `/views/<slot>` (`gizmo/controls@1`, optional: the instance's refinements) | `nav` | `views/<slot>/controls.json` |
| `FileInput::new(at, label).accepts(&[…])` | `at` (`gizmo/asset@1`: `{asset, type}`) | — | — |
| `timeline(slot)`, `gpu(slot)` | — (the engine draws them) | `timeline`, `gpu` | — |

- **keyed-svg** checks what `gizmo validate` checked for svg views (well-formed SVG, unique ids,
  every keyframe target an element or annotation, annotations complete), now with pointers such as
  `/views/neuron/keyframes/keys/v/1/values/axon.opacity`. The drawing consumes its keyframes' keys.
- **controls**: `show` (ordered patterns, `*` matches anything; empty means everything), `hide`,
  `labels`, or `html` markup. The package's rules apply to every instance; an instance's block
  refines them (its `show` replaces, `hide` adds, `labels` and `html` override). The items come
  from the instance's interface, so a network with more neurons gets more controls. Inputs an
  engine keeps out of automatic bars (`auto_nav: false`) appear only when `show` names them.
- **asset**: the file must be under `assets/` and present, and of an accepted format; the
  manifest lists the formats (`accepts`) so Studio can filter uploads.

## The ported gizmos

| Package | Where | Blocks |
|---|---|---|
| `keyframe-inspector`, `fsm`, `trace-player` | `gizmo_player::package` (feature `package`) | a drawing, a nav bar; `fsm`: the machine (`player/fsm@1`); `trace-player`: a recording (asset, imported into `/trace` by an adaptor), the trace, player settings |
| `arm2d`, `domain-color`, `scatter`, `wave2d` | `examples/` | GPU views (`gpu_engine`), a nav bar; `arm2d` also a drawing |
| `dpc-svg` | dpc-gizmos, `gizmo_dpc::package` | the network (`dpc/network@1`, with the network editor), a drawing, the activity timeline, a nav bar |
| `circuit-fsm` | cmos-gizmos, `schem_gizmo::circuit_fsm` (feature `packages`) | a schematic (`schem/schematic@1`, with schem's editor), the drawing generated from it, the machine (`player/fsm@1`), a nav bar |
| `dpc` (explorer) | dpc-gizmos, `explorer/` | GPU view |

`schem_gizmo` (cmos-gizmos, `crates/schem-gizmo`) also has a component:
`SchemDrawing::new(slot)` adds an optional `/schematics/<slot>` block (`schem/schematic@1`,
`.required()` for a package that always draws from one; schem's editor comes with it) and the
adaptor `schem/keyed-svg@1` that makes `/views/<slot>` from it. The Studio crate adds it to each
of its packages; `circuit-fsm` is the player's `fsm` (`gizmo_player::package::state_machine`) with
a required schematic. dpc drawings are still made by hand (no network → drawing
adaptor yet).

## Work plan

1. ✓ **`gizmo-package` crate**: the trait, `Manifest`, `Issue` with pointers, the component trait
   and builder, `export!` for WASM (the native `gizmo` uses `Packages` directly). Instance document
   types; assets; generated-file provenance (`Instance::fingerprint`). Tested natively and through
   WASM (a gizmo crate without its own `wasm-bindgen` dependency, called from JS).
2. ✓ **CLI** on package instances: `validate`, `generate`, `new`, `packages`; a gizmo
   repository's own `gizmo` (`run_with_packages`), used by any `gizmo` run there. `bundle` and `dev`
   move to step 4 (pages must first load package instances), the migration of existing projects to
   step 5 (it needs their packages).
3. ✓ **Core components** (`gizmo-components`): `SvgView` (`gizmo/keyed-svg@1`), `NavBar`
   (`gizmo/controls@1`, computed from the interface), `timeline`, `gpu`, `FileInput`
   (`gizmo/asset@1`). The svg keyframe editor moves to step 4 (it is a frame editor).
4. ✓ **Studio** (`web/package-studio.html`): packages from the Studio crate, upload and URL;
   manifest-driven UI (main-pane tabs plus Preview, sidebar boxes, schema forms); editor frames
   with protocol v1; issue routing; editor dropdowns; the svg keyframe editor. The page runtime
   loads package instances, and `gizmo bundle` / `gizmo dev` work on them. The keyframe inspector
   is the first package (`gizmo_player::package::inspector`, feature `package`), compiled into
   Studio. Loose ends:
   - `gizmo studio <repo>` on package instances (open and save them on disk; today it only serves
     Studio, and projects move in and out as `.tar`);
   - ✓ converting an adapted block into a held value (`package_resolve`);
   - ✓ GPU views of package instances (`package_create_gpu`).
5. ✓ **Port the existing gizmos** (above): the player engines as packages, with the state-machine
   editor; schem as `schem/schematic@1` with its editor and the adaptor to keyed-svg;
   dpc-svg with `dpc/network@1` and the network editor (both editors embedded in their crates
   and served by Studio). gizmos' gallery and examples,
   dpc-gizmos and the blog's figures are instance documents. `gizmo.json`, the plugin crates, the
   old Studio and its engine editors are gone; `package-studio.html` is `studio.html`. schem's
   "Open in Studio →" hands its schematic over as an instance (Studio, above).
6. **Acceptance test**: the multi-neuron trace replay (network editor or hand-drawn neuron, trace
   asset with bindings, raster settings, play/pause), built as a package outside gizmos, uploaded
   to the hosted Studio, published to the blog.
7. **The neuron editor** in dpc-gizmos on top.

## Open questions

- **Type registry**: where core and domain type names are listed, and how version ranges match.
- **Bindings**: whether every package declares them in the manifest, or components infer them
  from `interface`.
- **URL editors**: frame sandbox flags; whether Studio asks before loading code from a new origin.
- **Overlay** for editing adapted blocks (after version 1).
- **Runtime module size**: whether one feature flag is enough to keep adaptors and validation out
  of published modules.

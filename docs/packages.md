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
  crate serves the editor itself. Editors come only in packages.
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
| **Editor** | A UI that edits blocks of the types it declares: a JS module whose views Studio mounts in its page. |
| **Panel** | One view of an editor, placed by the package as a main-pane tab or a sidebar box. |
| **Asset** | A file next to the instance document that a block references (a recorded trace). |
| **Generated file** | Output of the package from the document and assets (drawings, keyframes, engine data). |

## The package contract

### The Rust trait

In `crates/gizmo-package`:

```rust
pub trait GizmoPackage: Send + Sync {
    /// What Studio needs: the blocks of an instance, their types, editors, adaptors, views.
    fn manifest(&self) -> Manifest;
    /// Example `id` (the manifest's `examples` name them; `demo()` is the first).
    fn example(&self, id: &str) -> Option<Instance> { None }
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
into WASM functions: `package_contract`, `package_manifests`, `package_views(id)` (what a page
lays out), `package_example(id, example)`,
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
        .with_example("replay", "A replay", serde_json::from_str(include_str!("../demo/replay.instance.json")).unwrap())
}
```

`Block::typed`, `Block::form` and `Block::opaque` make blocks (`.main()`, `.optional()`,
`.default_value(v)`); `adaptor(id, from, to, fn)` makes an adaptor from a
function; `Component` has `blocks`, `views`, `adaptors` (added to the package with the component,
so a domain crate can bring a block and the adaptor that fills a core block from it, as
`schem_gizmo::SchemDrawing` does), `examples` (offered as the package's, after its own),
`interface`, `validate` and `generate`, each seeing
the instance with adapted blocks filled in; `validate` and `generate` also see the instance's whole
interface (the engine's plus every component's), so controls can be computed from it.
`ViewSlot::prop` gives a viewer settings shared by every instance (`aspect_ratio`, axis labels). A new instance is empty: its required
blocks hold their default values (`GizmoPackage::blank`), or it starts from one of the package's
examples (`with_example(id, label, doc)`, and its components'; the manifest lists them).
An adaptor can be live (`live_adaptor`): a reader's edit of what it made (moved input spikes)
and its knobs (sliders it offers readers, a simulation's parameters) go back into its source
(`feedback`), and the engine makes the block again in the page (`Gizmo::set_regenerate`); the
generated instance names such blocks (`"live"`). `Package` validates in this order: the `gizmo` field, every block (missing,
adaptor marker, the block's type), adaptors, then components and `check`s; later stages run only
when the earlier ones found no error.

Block data are Rust types with `serde` and `schemars::JsonSchema`; their JSON Schema (with doc
comments as descriptions, ranges, enums) is what Studio's forms are built from. Loading the
document into those types is the first stage of validation.

### The manifest

```json
{
  "contract": 2,
  "id": "dpc-replay", "label": "DPC trace replay", "version": "0.1.0",
  "description": "A recorded run of a dendritic-plateau network, replayed on its drawing.",
  "blocks": [
    { "at": "/network", "type": "dpc/network@1", "label": "Network",
      "place": "main" },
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
  "examples": [{ "id": "replay", "label": "A replay" }]
}
```

- `type` is always a type name; plain form blocks are `gizmo/form@1`. `schema` (JSON Schema,
  from the block's Rust type) is there whenever the package knows it, and Studio's fallback form
  is built from it.
- `place` is `main` (a tab in the main pane), `sidebar` (a box) or `hidden` (no editor: the
  package sets the block, or it is generated). A package can move any block's editor
  (`Package::place`, `Package::hide`), whichever component defined the block.
- `panels` (optional) place views of in-page editors (below): `{ editor, view, block, place,
  label }`, in order. A block with panels is edited only through them.
- `adaptors` lists the ways this block can be produced from another block (below).
- `default` (optional) is the value the block starts with: in a new instance, and in Studio when
  the user sets an optional block or generates another block from it (`Block::default_value`).
  Without one, Studio builds a value from the schema.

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
| `gizmo new <slug> [--gizmo <id>] [--dir <repo>] [--example[=<id>]]` | `instances/<slug>/instance.json`, empty (the blocks' defaults) or one of the package's examples (the first, or `<id>`) |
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
- **The editor dropdown** of a block lists, in order: Studio's own editors for its type and the
  editors its packages bring. Each entry shows where it comes from. The schema form is always the
  last option. Editors only come in packages (compiled into Studio, uploaded, or a package loaded
  by URL): there are no editors by URL of their own.
- **The choice is a preference** (stored per project or in Studio), not instance data: the same
  instance opens in a Studio with other editors.
- **Placement**: `main` editors are tabs in the main pane, next to **Preview** (all views, live).
  `sidebar` editors are labelled boxes in the sidebar. An in-page editor's views are panels: where
  the package puts them, or, for a block it left to Studio, where each view asks to go.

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
  an explicit action (**Edit a copy**), and **Generate from …** turns a held block back into an
  adapted one (setting the source to its `default` if it is unset). Studio keeps what the block
  held before (with the instance) and offers **Hold the earlier one again**, which undoes it: the
  held value comes back, and a source that Generate from… set and nobody changed is unset again. An optional block that only
  feeds adaptors (a schematic that can draw the drawing) has no tab while it is unset and nothing
  is generated from it; it appears once something is. An
  overlay that keeps hand edits across regeneration (a patch keyed by element ids) can be added
  later as an optional field; it is not part of version 1.
- **The block menu**: every block has one menu, in its tab's header (or its sidebar box's), whose
  closed label says where the block stands ("Held here", "Generated from Schematic", "Not set").
  It offers "Edit with" (the editors, when there is a choice) and "Get it from" (the editor's
  `sources`, Generate from …, Edit a copy, Hold the earlier one again). Type names and pointers stay
  out of the way, behind the block's ⓘ (type, place in the document, editor, adaptors, package).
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

## Editors

An editor is a JS module that Studio imports and runs in its own page, so its pieces can go
anywhere in Studio's layout. The module exports

- `types`: the block types it edits;
- `views`: `[{ id, label, place, with? }]`, the pieces of its UI (`place`, `main` or `sidebar`, is
  where a view goes unless the package says otherwise; a sidebar view `with: 'preview'` shows with
  the Preview tab);
- `open({ value, onChange, wasm, context, show })` → a session editing one block:
  `mount(view, element)` (returns what unmounts it), `update(value)` (the block or its context
  changed), optionally `issues(list)` (the block's issues, pointers relative to it), `tools(view)` (controls for the header of that view's tab, after the block menu), `sources(view)` (ways to fill the block, `[{ label, title?, run() }]`, offered under "Get it from" in the block menu, e.g. Load SVG…), and `close()`. `wasm` is the package module that brought the editor, so the editor can
  use its exports. `context()` returns `{ interface, generated }`: the instance's actions and its
  generated files (read-only). `show(view, visible)` hides or shows one of its sidebar panels, so
  an editor offers what fits what the user is doing (fsm's State panel only while a state is
  selected).

Studio opens one session per block, the first time one of its panels is shown, mounts the views
as tabs and sidebar boxes, writes every `onChange` into the instance, and closes the sessions when
it switches instances. Views keep their state while unmounted (a tab that is not shown).

**Studio's own view.** Preview is a view of a built-in editor `studio` over the whole instance
(block `""`), placed like any view: the last tab (`rank` 1; views may ask to come before,
negative, or after, positive, the package's panels and blocks). A package may move or hide it
(`.panel(Panel::studio("preview").hidden())`). Preview shows the figure as a page would: a figure
fills its container's width, so by default it is shown at the largest size that fits the view
("Fit to view"), or at the view's full width ("Full width", scrolling). Everything else Studio shows sits where it is used,
so the sidebar holds only editors' panels and sidebar blocks' forms (and disappears when there are
none):

- an instance's **name** and **removal** are on its chip in the top bar (double-click renames, ×
  removes);
- the **caption** is edited in place under the figure on the Preview tab;
- **files** are added in the file fields that use them ("Delete file" there removes the file and
  unsets the field); a file nothing uses is a warning, left out of the export, with a Delete
  button in the problem list;
- an **optional block** shown as a form can be set back to unset ("Unset");
- **problems** are counted on each tab, shown at their field, and listed by clicking the status
  line (click one to go to its tab).

**The sidebar follows the open tab.** An editor's sidebar panels show only while its main panel is
the open tab (on Preview or another editor's tab they are hidden), and only those the editor has
not hidden with `show`. Panels of an editor without a main panel show whatever the tab, as do the
forms of sidebar blocks.

schem's editor is the first (`web/editor/schem.js` in cmos-gizmos): `canvas` (the drawing and
its toolbar) and the sidebar sections `selection`, `probes`, `nets` and `components`. Its own page,
`schem-editor.html`, mounts the same views in its old layout. In Studio, a gizmo whose drawing
comes from a schematic shows the canvas as a tab and the sections in the sidebar.
An unset schematic block opens blank; the editor's animation loop runs only while the canvas is on
the page. One schem session at a time per page: its state is module-wide, so opening a second
closes the first (no package has two schematic blocks yet).

Studio's state-machine editor is the second (`web/studio/editors/fsm/editor.js`): `graph` (main;
click a state to select it) and the sidebar panels `machine` (initial state, slide time, step
order), `state` (the selected state; hidden while none is) and `variables`.

The svg keyframe editor is the third (`web/studio/editors/keyed-svg/editor.js`): `drawing` (main;
its Load SVG… and Load keyframes… are sources in the block menu; click an element to select it)
and the sidebar panels `element` (the selected element: the keys that drive it, "+ key for" it;
hidden while none is selected), `keys` (each key with a slider over its stops, its stops as ticks
under it, and a 👁 that shows the key on the drawing where its slider is, several keys at once;
each stop's values as rows of element, attribute and value; the slider interpolates as the engine
does) and `advanced` (base values and all
keyframes as JSON). A key added here is at once a picture key the state machine can set.

The controls editor is the fourth (`web/studio/editors/controls/editor.js`, for
`gizmo/controls@1`): one sidebar panel, shown with the Preview tab, listing the figure's actual
controls (from the interface; an id used by an input and a readout is one row, the one the bar
shows). Each row has a tick (shown or not), its kind and a label field (placeholder: the
interface's label); rows are dragged to reorder. Edits write `show` (the ticked ids, in order)
and `labels` (only those that differ); "Use defaults" unsets the block, and custom HTML sits
behind a disclosure. The page runtime keeps a label the bar sets instead of replacing it with the
engine's.

**The editor menu** on a block appears only when there is a choice: the form is offered for blocks
with a schema, and a block with one editor shows none.

dpc's network editor is the fifth (`editors/network/editor.js` in dpc-gizmos, for
`dpc/network@1`): one main view, `network` (name, duration, lanes; tables of inputs, compartments
and synapses; what readers may drag), with the block's issues under it.

Studio's own editors besides these: a file picker (`gizmo/asset@1`) and the schema form (any type
with a schema).

**Editors that come with packages.** Editors of domain types live with the crates that define
the types: a `gizmo_package::Editor` (`id`, `label`, `types`, `module`), returned by a
component's `editors()` (when the crate's `editor` feature is on) and exported by the package
module (`package_editors()`). Its files are a plain folder in the crate's repository, declared in
the crate's Cargo.toml:

```toml
[package.metadata.gizmo.editors.dpc-network]
path = "../../editors/network"   # relative to the Cargo.toml
exclude = ["pkg"]                # optional: top-level entries to leave out
```

A Studio's build copies each declared folder next to its module
(`web/engines/studio/editors/<id>/`; gizmo-studio's scripts/copy-web.py). It finds the folders
with `cargo metadata`, so they come from where Cargo takes the crate: a local checkout while the
Studio's `.cargo/config.toml` patches it there, else Cargo's git checkout at the locked revision.
Studio's page itself comes the same way, from gizmo-package (`[package.metadata.gizmo.studio]`:
`studio.html`, `studio/`, `gizmo-host.js`, `gizmo.css`, relative to its Cargo.toml). An editor thus always matches the Rust code it is built with, and neither
Studio's module nor `gizmo` carries editor files. Studio imports `editors/<id>/<module>` and
hands the session its package module (`wasm`), so an editor that needs
Rust uses the module's exports: schem's editor (`schem/schematic@1`, schem-gizmo feature
`editor`) runs its layout session `SchemSession` from Studio's module. The dpc network editor
(`dpc/network@1`, gizmo-dpc feature `editor`) is plain JS. Neither is hosted anywhere else: Studio
is the online editor. Leave the `editor` features off in a published runtime module. (Editors by
URL, `suggested_editors` and the frame protocol are gone: an outside editor comes in a package.)

## Studio

- **A Studio is a repository of its own**: a crate naming its packages (compiled into Studio's
  module and into its `gizmo`, whose `gizmo studio` serves the built site: `gizmo_cli::run_studio`),
  Studio's page and the packages' editors copied from the crates, and its deployment. Its
  `Cargo.lock` pins gizmos and every package repository, so pushing one of them changes the
  hosted Studio only when the lock moves; its CI deploys after the smoke test passes. The hosted
  one is [gizmo-studio](https://github.com/jleugeri/gizmo-studio); gizmos' own Pages is the
  gallery.
- **Packages come from three places**, treated the same: compiled into the Studio's crate,
  uploaded (`.tar`: module plus UI files), or loaded from a URL (a gizmo repository's
  CI publishes its package). An instance records the package id and version; a URL package also
  where it came from.
- **One list of instances**: the top bar lists every instance with its gizmo; “+ New instance”
  asks for the gizmo, and an instance's gizmo can be changed (blocks both have stay).
- **New instance**: empty (the required blocks' defaults; what is missing shows as problems), one of the package's examples, or generated from a source (an optional block with a start value that other blocks can be made from: that source at its start value, the blocks it makes made from it). Studio starts with no instances.
- **A generated block belongs to its source**: kept as a plain copy, the source stays, and the block's menu (and the source's) makes it from there again. Making it from another source is “Switch to …”, asked first; the old source goes unless it still makes another block.
- **Main pane**: tabs for `main` editors, plus **Preview**. A package without `main` blocks has
  only Preview.
- **Sidebar**: the open tab's editor panels and the `sidebar` blocks' boxes (Editors, above).
- **Export**: instance documents, assets and generated files into a project, or a bundle with the
  package's runtime module and the generated files.

Implemented in `web/studio.html` (`web/studio/`):

| File | Does |
|---|---|
| `packages.js` | package sources: Studio's module (the Studio's crate, `gizmo_package::export!`), an uploaded wasm-pack folder (.tar), a URL (also `?package=<url>`) |
| `app.js` | instances, main-pane tabs and Preview, sidebar boxes, editor dropdowns (choice remembered per package and block), issue routing, session in IndexedDB, .tar import and export |
| `forms.js` | forms from JSON Schema (objects, maps, lists, options, enums, numbers with ranges); issues shown at their field |
| `editors/` | Studio's editors (`keyed-svg/editor.js`, `fsm/editor.js`, `controls/editor.js`) |
| `doc.js` | JSON Pointers, issue routing |

**Opening an instance from another page**: a page that opens Studio (`window.open`) gets
`{ gizmoStudio: 1, type: 'ready' }` and answers `{ gizmoStudio: 1, type: 'open', slug, doc,
assets? }`; Studio adds the document as a new instance (the version in `"gizmo"` may be left out;
required blocks left out get their defaults). Only the opener is listened to. schem's
"Open in Studio →" sends a `keyframe-inspector` instance whose drawing is adapted from the
schematic.

Packages run as WASM in the page, also under `gizmo studio`. The export (`<id>.tar`) is the
gizmo Studio is working on, as both a project and a bundle (below): its module once, and every
instance. Importing a .tar opens its gizmo and adds its instances. One IndexedDB store: `current`
(the gizmo, uploaded packages and package URLs) and `gizmo:<id>` (that gizmo's instances).

### Studio on a folder, and agents (`gizmo mcp`)

`gizmo studio <project>` serves Studio on a project's instances (`instances/<slug>/`, or one
instance folder): the page opens with `?workspace=1` and loads them from the server
(`/api/workspace`) instead of IndexedDB; every edit is sent back (`PUT
/api/workspace/instance?slug=`), saved to `instance.json` and `assets/`, and `generated/` is
rewritten. Changes made elsewhere come in while the page is open (`/api/workspace/wait`): from an
agent, and from the folders themselves (an editor, a script, git), which are looked at before each
use and once a second while the page waits; a changed folder is reloaded as one undo step. A new
instance made in the page is a new folder; renaming and removing are done on disk.

`gizmo mcp <project>` is an MCP server (stdio) on the same instances, in one process with that
page: Studio's own tools — `list_instances` (instances, gizmos, their blocks and views),
`new_instance`, `get_instance`, `set_block` (any JSON Pointer), `add_file` (a file from this
computer into `assets/`, and a file block pointing at it: a recording), `validate`, `render_png` (a view
as the page draws it, keys at `values`: gizmo-components `render_frame`, then `rsvg-convert`),
`undo`/`redo` (per instance, also of the page's edits), `open_studio` (the page above, live) —
and every package's. A package (or component) offers **tools** for its block types as it offers
editors and drawings (`Component::tools`, `gizmo_package::Tool`): a tool gets the block's value
and its arguments, and says whether it changed the block (`ToolResult`; a picture as SVG, shown
as PNG). A call names `instance` and, when the gizmo has several blocks of that type, `at`. Each
change is one undo step, saved and validated; its result carries the instance's problems.
schem-gizmo's tools (feature `tools`, native builds only) are schem's former MCP tools on any
schematic block: `build_circuit`, `import_circuit`, `edit_circuit`, `autoplace_circuit`,
`get_circuit`, `check_layout`, `get_routes`, `inspect_point`, `get_labels`, `render_schematic`,
`export_spice`, `list_symbols`, and the notes pinned to the drawing (`get_notes`, `add_note`,
`resolve_note`, `clear_notes`).

## Publishing

A bundle (`gizmo bundle`, or Studio's export) is a static site:

```text
index.html                                  one <figure data-gizmo-src="instances/<slug>/"> each
gizmo-host.js, gizmo.css                    the page runtime
modules/<name>/<name>.js, <name>_bg.wasm     the package module, once
packages/<id>/package.js                    re-exports it, for each package of the bundle
instances/<slug>/instance.json, assets/…    the instance
instances/<slug>/generated/…                its generated files (views/<slot>/view.svg, …)
```

The page runtime sees `generated/instance.json` in a `data-gizmo-src` folder (the instance as
generated: adapted blocks filled in), loads the module (the figure's `data-package`, else
`../../packages/<id>/package.js`), creates the engine with `package_create` from that document and
the files it references, and builds the views from `package_views` and the generated files. `definePackageInstance(fig, { module, doc, assets, file, text })`
does the same from memory (Studio's Preview). A package instance with GPU views is created on the
first canvas (`package_create_gpu`); further GPU views attach to it.

`gizmo bundle` on package instances builds the module from the repository (`--module <dir>` takes
a built one, `--no-wasm` none). Studio exports a gizmo with that gizmo's own runtime module
(`web/engines/studio/runtime/<id>/`, from the Studio's build), never its own module. `gizmo dev` serves the same layout live: it rebuilds the module and
regenerates (through the repository's own `gizmo`) when the Rust code changes, and regenerates when
an instance changes.

A published gizmo loads the package's runtime module and each instance's generated files and
assets it reads at runtime. Editors, adaptors, schemas and Studio are not shipped. The runtime
module is built from the same crate: `export!(packages, runtime)` exports only `package_contract`,
`package_views`, `package_create` and `package_create_gpu`, and the crate's features leave out the
other gizmos and the adaptors (gizmo-studio: `--no-default-features --features fsm`). An exported
gizmo is about 0.4–0.6 MB (0.2–0.26 MB as served compressed), against 1.3 MB before.

## Versioning

- `contract` versions the package functions and the manifest format.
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
- **Keyframes are evaluated in one place**, gizmo-keyframes: the running gizmo's patches
  (`KeyframeView`), the package's drawing `frame` (editors: the keyed-SVG editor's key sliders,
  schem's editor in Studio) and `render_frame` (pictures without a page: `gizmo mcp`'s
  `render_png`, schem's `render_schematic`). It also writes the attribute text (`rgba(…)`,
  transforms, numbers with three decimals or the keyframes' `format` template, where `{}` is a
  rounded number and `{:.2}` one with two decimals); the page only sets it. A key at `NaN` (`null`
  or `"Z"` where values are given as JSON) is **floating**: it shows what the keyframes'
  `floating` table gives for it (`{ "<key>": { "<id>.<attr>": value } }`; schem's voltage keys:
  grey dashed wires, readout "Z"), or nothing. Values may be text (`"5 4"`, `"Z"`); text changes
  halfway between two stops. There is no other evaluator (schem's own went with schem-cli's page).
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
| `keyframe-inspector`, `fsm`, `trace-player` | `gizmo_player::package` (feature `package`) | a drawing, a nav bar; `fsm`: the machine (`player/fsm@1`); `trace-player`: a recording (asset, imported into `/trace` by an adaptor), the trace, player settings (which event channels readers drag, a Reverse button) |
| `arm2d`, `domain-color`, `scatter`, `wave2d` | `examples/` | GPU views (`gpu_engine`), a nav bar; `arm2d` also a drawing |
| (a component) `DpcNetwork` | dpc-gizmos, `gizmo_dpc::package` | the network (`dpc/network@1`, optional, with the network editor), from which a gizmo's drawing is made (`dpc/neuron@1`) and a trace player's trace (`dpc/simulate@1`, live: simulated again in the page; knobs Plateau and PSP); the blog's four figures as the trace player's examples |
| `dpc` (explorer) | dpc-gizmos, `explorer/` | GPU view |

`schem_gizmo` (cmos-gizmos, `crates/schem-gizmo`) also has a component:
`SchemDrawing::new(slot)` adds an optional `/schematics/<slot>` block (`schem/schematic@1`,
`.required()` for a package that always draws from one; schem's editor comes with it) and the
adaptor `schem/keyed-svg@1` that makes `/views/<slot>` from it. gizmo-studio adds it to each
of its packages, so any of their drawings can come from a schematic. dpc drawings are still made by hand (no network → drawing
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
6. ✓ **Packages lay out Studio**: in-page editors whose views are panels; packages place panels
   and blocks (`main`, `sidebar`, `hidden`); the sidebar follows the open tab; editors' files are
   folders the crates declare; one gizmo menu with descriptions; readable form labels; a smoke test
   with export in gizmo-studio's CI; Studio assembled and deployed from its own repository.

### Version 1

Done when, in the hosted Studio and without writing JSON or code, one can make each of the three
figures the blog needs (a circuit animated from a schematic, a state-machine walkthrough, a
recorded trace replay) and publish it as a small figure (step 15). One rule throughout: each big
capability has one implementation, in one crate, used wherever it is needed: drawing a
schematic, a state machine or a dpc neuron happens in the same Rust code in the editor, in
generated views and on the published page.

Major:

7. ✓ **Cuts** (first, so nothing new builds on them):
   - the `circuit-fsm` package: a circuit is animated by any gizmo whose drawing comes from a
     schematic (step 9);
   - the state machine's several ways to change things: a state's `set` is the only one
     (transitions only choose the next state; one without `to` enters its state again);
     `values`, `on_enter`/`on_exit`, transition effects, the `steps` shorthand, string forms of
     `set`, guards' `var2` and the `KeyframeStepperGizmo` alias go; the gallery's two machines are
     converted;
   - old formats: views as plain strings in gizmo-core;
   - CLI commands nothing uses: `init` (and `--example`), `inspect`, `eval`, `render-svg`,
     `convert-trace` (Studio converts traces when they are added). What
     stays: `new`, `packages`, `validate`, `generate`, `bundle`, `dev`, `studio`. With them went
     gizmo-author's keyframe evaluator, SVG inspector, Inkscape layer compiler and snapshot
     renderer, which nothing else used (in git history if the keyframe editor wants layers).
   Annotations stay.
8. ✓ **One renderer per domain**, in Rust, shared by editor, gizmo and page. A package offers
   drawings by name (`Package::drawing`, or a component's `Component::drawings`), exported as
   `package_draw(id, name, value)`; Studio gives editors `draw(name, value)`.
   - schematics: ✓ schem-layout draws schem's canvas, the generated view, and now the symbol
     gallery and the component being placed (`symbol_preview_svg`); what the editor draws in JS
     on top (selection, wires being drawn) is an overlay, never a second drawing;
   - state machines: ✓ the graph is drawn by gizmo-player (`fsm_graph::graph_svg`), offered
     as the package's drawing `graph` (`Package::drawing`, `package_draw(id, name, value)`,
     an editor's `draw(name, value)`); the editor draws through it. Still to do: positions an
     instance may store (draggable states, step 11), and the `fsm` gizmo showing it as a view;
   - dpc neurons: ✓ gizmo-dpc's `drawing::neuron` draws the neuron from its network (the
     compartment tree, input synapses, one key per lane): the network editor shows it (drawing
     `neuron`), and `dpc-svg`'s drawing comes from it (adaptor `dpc/neuron@1`, `/network` →
     `/views/schema`; the demo uses it). The hand-drawn neuron assets are gone;
   - keyframes: ✓ the keyed-SVG editor shows a drawing's looks through `SvgView`'s drawing
     `frame` (gizmo-keyframes, as the engine evaluates), no longer its own `keyAt`.
   Whether schematic routing and graph layout share code is decided while doing this: they share
   a grid and obstacles, not much else; a common crate only if real code turns out shared.
9. ✓ **Animate a circuit drawn in Studio** (replaces `circuit-fsm`): any gizmo's drawing can come
   from a schematic ("Generate from → Schematic", starting from an empty schematic); the drawing
   carries the circuit's probed quantities as keys (`v(out)`, `i(Mp:d)`, …) **in volts and
   amperes**: a voltage probe's drawing spans 0 to the schematic's supply (`options.supply_v`, the
   probe list's "Supply" field) or the probe's own `range`, a current probe its `range` (default
   ±1 A); labels show the unit. The keyframes say what each key is (`quantities`: unit, range,
   label). What drives them:
   - ✓ a state machine: its states set the quantities; the Set rows name them (`V_x · v(x) (V)`)
     and show their range (tested end to end in gizmo-studio: a state sets `v(x)` = 1.8 V);
   - ✓ a recording: trace-player with a SPICE trace (`.raw`, or CSV) whose signals match the keys
     by name (renames in Import), in the units the simulator writes;
   - later, a simulation run in the page (ngspice in WASM), and a circuit example in Studio.
10. ✓ **Studio is the one server**: `gizmo mcp <project>` and `gizmo studio <project>` (Studio
    on a folder, and agents, above). schem-cli's editor server, its standalone editor page, its
    inline widget and schem's MCP are removed; schem-cli keeps its commands on files (build, edit,
    check, render, bench, …). Notes are schematic edits (`add_note`, `move_note`, `delete_note`),
    so the user's notes reach an agent (`get_notes`) through the instance. Not carried over: live
    key values from an agent to the open page (schem's `set_values`; `render_schematic` takes
    `values` instead).
11. ✓ **State-machine editor, redesigned**: states drag (their `pos` is stored in the
    instance); text in the graph is not selectable; transitions are objects in one list
    (`transitions: [{ from, to, on | after | always, if, label }]`), clicked to open a
    "Transition" panel and drawn by dragging from a state's handle onto a state (onto empty
    space: a new state). Conditions are trees (`{ op, a, b }`, nesting) built from drop-downs:
    an operator, and for each side a memory, a number or a nested condition. Memories are a
    table beside the graph (name, start value, what the selected state does to each); faint
    lines link the selected state to the memories it sets and the selected transition to those
    its condition reads. Drawn by gizmo-player's `fsm_graph` (edges bend around states in the
    way).
12. ✓ **One runtime module per gizmo** instead of one with every package: 0.4–0.6 MB per export
    instead of 1.3 MB. Further: block schemas are built when a package is made, so they still ship.

Minor:

13. ✓ **Studio starts empty**: no demo instances (a gizmo without instances shows how to make one); a new
    instance is empty (an fsm with one state, an empty schematic, no drawing); the gallery's
    instances are the examples, opened from their `.tar`, and a package's demo is offered as its
    example in the New instance dialog. The smoke test makes what it tests.
14. ✓ **schem editor**: icons for actions (drawn for the editor, in the undo/redo icons' style);
    the "add" dialog a gallery of symbols with their names; a faint component following the mouse
    while placing; new schematics empty. Gallery and ghost are drawn by schem-layout's
    `symbol_preview_svg` (the renderer the schematic uses), through the session's `symbol_svg`.
15. **Acceptance test**: the three figures above, made in Studio and published to the blog;
    whatever breaks on the way is fixed here. Made (2026-12-10, with `gizmo mcp` and Studio on a
    folder, cerebellum_hardware's `instances/`): `inverter` (a circuit animated from a schematic),
    `inverter-walkthrough` (a state machine stepping through it), `inverter-trace` (an ngspice
    run replayed, testbench in `sim/inverter_tb.cir`). Fixed on the way: an agent could not
    attach a recording (`add_file`); imported channels lost their simulator names (`v(in)` became
    `v_in`, matching no drawing key); `set_label`/`set_label_offset` ignored probes; the
    inspector's sliders missed 0 (and tiny ranges had one step); `gizmo mcp` read the folder
    once (changes on disk were overwritten). A current's positive direction is per pin, as
    ngspice's device currents (`@mp[id]`, `@mn[id]`) count it; sources count what they deliver,
    where SPICE's `i(Vx)` counts into `+`; the tool summaries list it per key (`currents`).
    Still open: publishing them on the blog (a post to put them in).
16. ✓ **Loose ends**: the gallery's direct-input figure is a new inverter (no separate `x`
    port; V_in drives the gates, the output is a port; made with `gizmo mcp` from a schematic,
    held in the gallery); dpc-gizmos' lock pinned to pushed gizmos; links to `leugering.science`;
    v0.7.0 tagged in gizmos, cmos-gizmos (schem-gizmo), dpc-gizmos and gizmo-studio.

### Before 1.0: from testing Studio (2026-12-10)

In this order: the editor's bugs first, then what changes Studio's shape, then DPC (which needs the
trace player's new options).

17. **State-machine editor fixes** ✓:
    - *Clicking a state selects it.* Pressing a state captures the pointer on the graph's box,
      so the browser sends the click to the box, which reads as "empty space" and clears the
      selection. Select on `pointerup` when the state did not move, and ignore that click. The
      smoke test dispatches synthetic events, which have no capture, so it missed this: drive
      it with real pointer input (DevTools `Input.dispatchMouseEvent`).
    - *The graph uses the whole editor area*, not a small clipped box; the memory table sits
      beside it (or below, when narrow) at full height, and the graph's view fits the space.
    - *One memory table*: label, unit and "show" become its columns; the sidebar's Memory panel
      goes.
    - *Drop-downs in plain text*: an `<option>` can't show KaTeX, so a picture key with a TeX
      label shows as raw TeX (`V_{\mathrm{in}} · v(in) (V)`). Options show the label as text
      (`V_in · v(in) (V)`), with TeX rendered only outside drop-downs.
    - A new transition is labelled by its event's label, not its id.
18. **A generated block has no editor tab** ✓: while a drawing is generated (from a schematic, a
    network), its Drawing tab is hidden, in every gizmo (direct input, state machine, trace
    player). The source's tab, or the block menu, offers "Keep the drawing as plain SVG", which
    holds a copy and brings the Drawing tab back; "Generate from…" hides it again.
19. **One instance list** ✓: the top bar lists every instance of the project, each with its gizmo
    type as a small badge; the gizmo switcher goes. "+ New instance" asks for the type (and
    whether to start from its example). An instance's menu has "Change type…": blocks both
    types have (same place, same type: the drawing, the schematic, the controls) are kept,
    and Studio asks before dropping the rest. Deleting an instance works in Studio on a folder
    too: its folder moves to the system Trash.
20. **The state-machine example uses a memory** ✓: the traffic light counts crossings (a memory
    the caption shows) and a condition reads it, so the example shows memory, `set` on a memory,
    and `if`.
21. **The trace player, editable** ✓: options to let readers drag events on chosen event channels
    and reverse their order; and live regeneration: when the trace is generated by an adaptor
    that takes inputs from it (step 22's simulation: the input spikes), the page re-runs that
    adaptor on the edited inputs, so its runtime module carries the adaptor. Any trace gets
    this, not only DPC's.
22. **DPC as a generator** ✓: a `dpc/network@1` block becomes a source any gizmo can
    generate from,
    like a schematic: the neuron drawing (`dpc/neuron@1`, exists) and a simulated trace (a new
    `dpc/simulate@1`: input spikes, plateaus, spikes). The `dpc-svg` gizmo goes; its example
    becomes a trace player with both generated from one network, and dragging input spikes
    re-simulates it (step 21). Done: the generator (`gizmo_dpc::package::DpcNetwork`, the trace
    in `gizmo_dpc::trace`) with knobs (plateau, PSP: sliders a live adaptor offers, re-simulated
    when moved), which Studio adds to every gizmo; `dpc-svg` and its engine are gone; packages
    have named examples (a component brings its own), so the blog's four figures, now trace
    players (dpc-gizmos' project), are the trace player's examples. Time warp went (dragging
    a channel does it).
23. **Acceptance again**: step 15's three figures (and a DPC one) made in the hosted Studio once
    17–22 are in, and published.

### Later

The four big redesigns after 1.0 (the trace editor, the network editor split into two
generators, gizmos with several views, the keyframe editor) are planned in
[backlog.md (After 1.0)](backlog.md). Items 24, 25 and 27 are the start of three of them.

24. **Keyframe editor, redesigned**: each key a slider with stops, as gradients are edited in
    Inkscape; click an element to pick which of its properties a stop sets.
25. **The DPC editor, overhauled** (the network editor in dpc-gizmos, on step 8's renderer;
    replaces "the neuron editor").
26. **The state-machine editor, improved** beyond step 17 (what testing shows next).
27. **A trace editor**: a recorded or generated trace edited in Studio (channels, markers, pause
    frames, which channels readers may drag), beyond the Import form.
28. **More from packages**: editors carried by uploaded packages (an `editors/` folder in the
    .tar); schem with more than one session per page.
29. **GPU line frozen**: the gpu viewer, `gizmo-plot`, the examples and dpc's explorer keep
    working; no new work until after version 1.
30. **Notes on any SVG drawing**: annotations (docs/annotations.md) become part of the SVG
    drawing type (`gizmo/keyed-svg@1`), Studio's preview of any SVG view gets the Notes tool, and
    `gizmo mcp` reads and answers them on any drawing (an agent sees the user's notes). A note
    lives in the block a drawing is generated from (schem: the schematic), else in the drawing;
    other packages decide whether and how to support them.
31. **Pointing at things in Studio** ("look here, on the monitor"), between the user and an
    agent: a Studio feature, not a drawing's; not before it is needed. Agents do not steer
    previews or set live values: to explain something interactively they show a gizmo.

## Open questions

- **Type registry**: where core and domain type names are listed, and how version ranges match.
- **Bindings**: whether every package declares them in the manifest, or components infer them
  from `interface`.
- **Editors from uploaded and URL packages**: Studio imports a URL package's editors from
  `../editors/<id>/` next to its module, so its published folder needs them there; an uploaded
  `.tar` brings none yet. An editor is code running in Studio's page: whether Studio asks before
  importing one from a new origin.
- **Overlay** for editing adapted blocks (after version 1).
- **Runtime module size**: whether one feature flag is enough to keep adaptors and validation out
  of published modules.

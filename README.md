# gizmos

Interactive figures in Rust: SVG drawings with keyframes, timelines and WebGPU views, compiled to
WebAssembly and embedded in static sites or Astro blogs, plus **Gizmo Studio** to author them in
the browser.

## Architecture

A **gizmo is one Rust crate** whose compiled form is a **package**: one WASM module that describes
the instances it can run (typed blocks, their editors and adaptors, views), checks them, generates
their files and runs them. An **instance** is one document (`instances/<slug>/instance.json`) plus
the assets it references and the files generated from it. Studio and the page runtime know no
domain; they ask the package. The design: [docs/packages.md](docs/packages.md).

| Crate / Path | Role |
| :--- | :--- |
| `crates/gizmo-core` | Open View Protocol (`Gizmo` trait: `configure_view`, `poll_view`, `view_input`, `capabilities_json`, `view_buffer_f32`), `ViewBounds`, `GpuOverlay`, `GizmoHandle` WASM bridge, WebGPU helpers. |
| `crates/gizmo-keyframes` | `Keyframes`, `State`, `Frame`, and the `KeyframeView` controller for keyed SVG drawings. |
| `crates/gizmo-timeline` | `Playhead`, `StopMarker`, `TimelineScene`, `TimelineView` and `TraceSet` for timelines and waveforms. |
| `crates/gizmo-package` | The package contract: `GizmoPackage`, the `Package` builder, components, adaptors, `Packages` and `export!` (the WASM functions Studio and pages call). |
| `crates/gizmo-components` | Core components: keyed SVG views (`gizmo/keyed-svg@1`), nav bars computed from the interface (`gizmo/controls@1`), file inputs (`gizmo/asset@1`), timeline and GPU views. |
| `crates/gizmo-player` | Data-driven engines and, with feature `package`, their packages: `keyframe-inspector` (sliders for a drawing's keys), `fsm` (state machines and walkthroughs, `player/fsm@1`) and `trace-player` (recorded SPICE/CSV traces with pause frames). |
| `crates/gizmo-author` | Pure-Rust SVG keyframe compiler, evaluator and trace converter. |
| `crates/gizmo-plot` | Instanced WebGPU scatter and segment plotting (`InstancedPlotPass`). |
| `crates/gizmo-cli` | The native `gizmo` CLI (`new`, `packages`, `validate`, `generate`, `dev`, `bundle`, `studio`), also a library: a gizmo's repository builds its own `gizmo` with `gizmo_cli::run_with_packages`. |
| `crates/site-wasm` | The player packages' module for the gallery (`web/packages/player/`), and `gizmo-site`, `gizmo` with them (generates the gallery's instances). |
| `examples/` | Gizmos with engines of their own: `arm2d`, `domain-color`, `wave2d`, `scatter` (WebGPU). See [examples/README.md](examples/README.md). |
| `integrations/astro/` | `<Gizmo instance=… />` (`Gizmo.astro`), a one-line `data-gizmo-src` figure. |
| `web/` | `gizmo-host.js` (the page runtime: package instances, the `svg`, `timeline`, `gpu` and `nav` viewers, annotations, see [docs/annotations.md](docs/annotations.md)), `gizmo.css`, `studio.html` (Gizmo Studio's page, `web/studio/`: a Studio assembles it with its packages), the gallery (`index.html`). |

Domain gizmos live in their own repositories: dendritic plateau computation in
[dpc-gizmos](../dpc-gizmos), schematics (schem) in [cmos-gizmos](../cmos-gizmos). gizmos' base
crates name neither. A Studio is assembled in a repository of its own, which names the packages
it includes and copies Studio's page from gizmos (gizmo-package declares it in its Cargo.toml,
`[package.metadata.gizmo.studio]`): the hosted one is
[gizmo-studio](https://github.com/jleugeri/gizmo-studio), at
[leugering.science/gizmo-studio](https://leugering.science/gizmo-studio/).

---

## Figures without Rust

The player packages are compiled into [Gizmo Studio](web/studio.html): make an instance, draw or
import its drawing (by hand, from Inkscape layers, or as a schem schematic), add a state machine
or a recorded trace, and download a `.tar`. Step by step: [docs/tutorial.md](docs/tutorial.md).

## A gizmo of your own

Prerequisites: `rustup target add wasm32-unknown-unknown`, `wasm-pack`, `binaryen` (`wasm-opt`).

Start from a copy of one of the examples (`examples/<name>/`) and point its gizmos dependencies
at `https://github.com/jleugeri/gizmos` (by git) instead of the paths:

```bash
cargo install --path crates/gizmo-cli
cp -r examples/arm2d my-arm
cd my-arm
```

A gizmo's repository:

```text
Cargo.toml                       lib (cdylib + rlib) and a `gizmo` binary
src/lib.rs                       the engine; pub fn package() -> Package; packages(); export!(packages)
src/bin/gizmo.rs                 gizmo_cli::run_with_packages(my_gizmo::packages())
instances/<slug>/instance.json   an instance (`gizmo new <slug>` makes an empty one, `--example[=<id>]` one of the package's examples)
instances/<slug>/assets/…        files it references
instances/<slug>/generated/…     written by `gizmo generate`
```

The package lists its components and its engine:

```rust
pub fn package() -> Package {
    Package::new("my-gizmo", "My gizmo", env!("CARGO_PKG_VERSION"))
        .component(SvgView::new("main"))                 // a keyed SVG drawing
        .component(NavBar::new("nav"))                   // controls from the engine's capabilities
        .engine(|inst| Ok(Box::new(MyGizmo::new())))     // or .gpu_engine(caps, create) for WebGPU
        .with_example("demo", "A demo", serde_json::from_str(include_str!("../demo.instance.json")).unwrap())
}
```

Any `gizmo` run in the repository hands `new`, `packages`, `validate`, `generate`, `dev` and
`bundle` to the repository's own:

```bash
gizmo dev                  # http://127.0.0.1:4173/, rebuilt and regenerated on every change
gizmo validate             # every instance, issues at JSON Pointers
gizmo bundle               # my-gizmo.tar: a static site
```

The `.tar` (the same layout Studio exports) unpacks to `gizmo-host.js`, `gizmo.css`,
`packages/<id>/package.js` + `package_bg.wasm`, and `instances/<slug>/`. A page loads the runtime
once and points figures at instances:

```html
<link rel="stylesheet" href="/assets/gizmos/gizmo.css">
<script type="module" src="/assets/gizmos/gizmo-host.js"></script>

<figure class="gizmo" data-gizmo-src="/assets/gizmos/instances/my-gizmo/"></figure>
```

On GitHub Pages, a top-level folder must not share its name with another of your repositories
that has Pages enabled (GitHub serves that repository there); nesting it, as in `/assets/gizmos/`,
avoids that.

---

## Developing this repository

```bash
cargo test --workspace
cargo check -p gizmo-core --no-default-features   # pure-SVG builds (no wgpu)
./scripts/build-gallery.sh                         # player module, gallery instances, examples, Studio
gizmo studio                                       # Studio and the gallery at http://127.0.0.1:4174/
```

## Gallery

[The live gallery](https://leugering.science/gizmos/) shows the player packages (a CMOS inverter
with sliders, a protocol state machine, a recorded transient with pause frames, a walkthrough) and
the examples, each a bundle under `web/examples/<name>/`.

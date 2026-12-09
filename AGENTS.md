# Agent Instructions for `gizmos`

When creating, editing, validating, or bundling gizmos in or with this repository:

1. **Use the `gizmo` CLI (`crates/gizmo-cli`)** — do not hand-write scaffolding boilerplate, guess SVG element IDs, or manually assemble blog bundles.
2. **Use the sibling crate architecture**:
   - `gizmo-core`: open View Protocol (`Gizmo` trait: `configure_view`, `poll_view`, `view_input`, `view_buffer_f32`), `ViewBounds`, `GpuOverlay`, `GizmoHandle`, WebGPU helpers.
   - `gizmo-keyframes`: `Keyframes`, `State`, `Frame`, and `KeyframeView`.
   - `gizmo-timeline`: `Playhead`, `StopMarker`, `TimelineScene`, `TimelineView`, and `TraceSet`.
   - `gizmo-plot`: optional WebGPU `InstancedPlotPass`.
   - `gizmo-package` / `gizmo-components`: the package contract and builder; keyed SVG views, nav bars, file inputs.
3. **Read `skills/create-gizmo/SKILL.md`** before creating or modifying a gizmo. A gizmo is a crate whose `package()` (`gizmo-package`, `gizmo-components`) describes its instances (`instances/<slug>/instance.json`); see `docs/packages.md`. The tool-first pipeline:
   - `gizmo inspect <file.svg>` to read verified element IDs, layers, and filters.
   - `gizmo init --example <name> [--dir <path>]` to start from one of gizmos' examples (`--core-path <gizmos/crates/gizmo-core>` for local testing); `gizmo new <slug>` for another instance.
   - `gizmo generate [project-dir]` to rewrite each instance's `generated/` from its document.
   - `gizmo convert-trace <input.{raw,csv,psf}> -o <out.trace.json>` to convert SPICE/CSV/PSF waveforms into `TraceSet` assets.
   - `gizmo dev [project-dir] [--port 4173]` for live-reload development.
   - `gizmo eval` and `gizmo render-svg` to check interpolated values headlessly.
   - `gizmo validate` to check every instance with its package (must pass before bundling), and `cargo test`.
   - `gizmo bundle [--tar <out.tar>] [--no-wasm]` to build a static-site archive.
4. **Never bake `gizmo-cli` into gizmo crates or WASM builds.** `gizmo-cli` is a native-only authoring/tooling binary.
5. **Never pass `--all-features` to `wasm-opt`.** Use only browser-supported flags (`--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue`), which `gizmo bundle` applies automatically.

# Agent Instructions for `gizmos`

When creating, editing, validating, or bundling gizmos in or with this repository:

1. **Use the `gizmo` CLI (`crates/gizmo-cli`)** — do not hand-write scaffolding boilerplate, guess SVG element IDs, or manually assemble blog bundles.
2. **Use the sibling crate architecture**:
   - `gizmo-core`: open View Protocol (`Gizmo` trait: `configure_view`, `poll_view`, `view_input`, `view_buffer_f32`), `ViewBounds`, `GpuOverlay`, `GizmoHandle`, WebGPU helpers.
   - `gizmo-keyframes`: `Keyframes`, `State`, `Frame`, and `KeyframeView`.
   - `gizmo-timeline`: `Playhead`, `StopMarker`, `TimelineScene`, `TimelineView`, and `TraceSet`.
   - `gizmo-plot`: optional WebGPU `InstancedPlotPass`.
3. **Read `skills/create-gizmo/SKILL.md`** before creating or modifying a gizmo. It documents the required tool-first pipeline:
   - `gizmo inspect <file.svg>` to read verified element IDs, layers, and filters.
   - `gizmo init <slug> [--mode svg|gpu|hybrid] [--svg <file.svg>]` to scaffold a standalone gizmo (`--core-path` for local workspace testing).
   - `gizmo compile-svg <src.svg> -o <stem>` for multi-layer Inkscape SVGs.
   - `gizmo convert-trace <input.{raw,csv,psf}> -o <out.trace.json>` to convert SPICE/CSV/PSF waveforms into `TraceSet` assets.
   - `gizmo dev [project-dir] [--port 4173]` for live-reload WASM/SVG development.
   - `gizmo eval`, `gizmo render-svg`, and `gizmo probe` to check interpolated values and simulation states headlessly without needing a browser.
   - `gizmo validate --test` to verify SVG ↔ Keyframes ↔ Manifest integrity and Rust unit tests (must pass before bundling).
   - `gizmo bundle --tar <out.tar> [--astro] [--instance <name>] [--engine <name>] [--no-runtime] [--no-wasm]` (or `--zip <out.zip> --base-url <prefix>`) to build and package a mergeable archive.
4. **Never bake `gizmo-cli` into gizmo crates or WASM builds.** `gizmo-cli` is a native-only authoring/tooling binary.
5. **Never pass `--all-features` to `wasm-opt`.** Use only browser-supported flags (`--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue`), which `gizmo bundle` applies automatically.
6. **Run Python commands via `uv`** (`uv run ...`) if touching legacy scripts in `tools/`.

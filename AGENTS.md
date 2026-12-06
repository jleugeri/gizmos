# Agent Instructions for `gizmos`

When creating, editing, validating, or bundling gizmos in or with this repository:

1. **Use the `gizmo` CLI (`crates/gizmo-cli`)** — do not hand-write scaffolding boilerplate, guess SVG element IDs, or manually assemble blog bundles.
2. **Read `skills/create-gizmo/SKILL.md`** before creating or modifying a gizmo. It documents the required tool-first pipeline:
   - `gizmo inspect <file.svg>` to read verified element IDs, layers, and filters.
   - `gizmo init <slug> [--mode svg|gpu|hybrid] [--svg <file.svg>]` to scaffold a standalone gizmo (defaults to `gizmo-core` via Git URL; use `--core-path` for local workspace testing).
   - `gizmo compile-svg <src.svg> -o <stem>` for multi-layer Inkscape SVGs.
   - `gizmo eval`, `gizmo render-svg`, and `gizmo probe` to check interpolated values and simulation states headlessly without needing a browser.
   - `gizmo validate --test` to verify SVG ↔ Keyframes ↔ Manifest integrity and Rust unit tests (must pass before bundling).
   - `gizmo bundle --zip <out.zip> --base-url <prefix>` to build and package a drop-in archive.
3. **Never bake `gizmo-cli` into gizmo crates or WASM builds.** `gizmo-cli` is a native-only authoring/tooling binary.
4. **Never pass `--all-features` to `wasm-opt`.** Use only browser-supported flags (`--enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue`), which `gizmo bundle` applies automatically.
5. **Run Python commands via `uv`** (`uv run ...`) if touching legacy scripts in `tools/`.

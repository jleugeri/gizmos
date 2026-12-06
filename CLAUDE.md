# Claude Code Instructions for `gizmos`

See `AGENTS.md` and `skills/create-gizmo/SKILL.md` for the full authoring workflow.

Summary:
- Always use the `gizmo` CLI (`crates/gizmo-cli`; run `gizmo ...` or `cargo run -p gizmo-cli -- ...`) rather than improvising gizmo boilerplate or guessing SVG IDs.
- Workflow: `gizmo inspect` → `gizmo init` → `gizmo compile-svg` (if Inkscape layers) → implement `Gizmo` trait → verify headlessly with `gizmo eval` / `gizmo render-svg` / `gizmo probe` → `gizmo validate --test` → `gizmo bundle --zip ...`.
- Keep `gizmo-cli` strictly out of WASM gizmo crates, and never pass `--all-features` to `wasm-opt`.

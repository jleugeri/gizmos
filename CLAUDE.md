# Claude Code Instructions for `gizmos`

See `AGENTS.md` and `skills/create-gizmo/SKILL.md` for the full authoring workflow.

Summary:
- Always use the `gizmo` CLI (`crates/gizmo-cli`; run `gizmo ...` or `cargo run -p gizmo-cli -- ...`) rather than improvising gizmo boilerplate or guessing SVG IDs.
- Crates: `gizmo-core` (open View Protocol), `gizmo-keyframes` (`Keyframes`, `KeyframeView`), `gizmo-timeline` (`Playhead`, `TimelineView`, `TraceSet`), `gizmo-plot`.
- Workflow: `gizmo inspect` → `gizmo init` → `gizmo compile-svg` / `gizmo convert-trace` → implement `Gizmo` trait (`configure_view`, `poll_view`, `view_input`) → `gizmo dev` → verify headlessly with `gizmo eval` / `gizmo render-svg` / `gizmo probe` → `gizmo validate --test` → `gizmo bundle --tar ... [--astro]` (or `--zip ...`).
- Keep `gizmo-cli` strictly out of WASM gizmo crates, and never pass `--all-features` to `wasm-opt`.

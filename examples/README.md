# Example gizmo projects

Each folder is a complete gizmo project with an engine of its own (a `cdylib` crate exporting
`gizmo_types`, `gizmo_capabilities` and `create_gizmo`) and its instances in `instances/<slug>/`:

| Example | Engine | Views |
|---|---|---|
| `arm2d` | two-segment PID robot arm | `arm` (svg + keyframes), `plot` (gpu), `nav` |
| `domain-color` | complex domain coloring (pixel shader) | `main` (gpu), `nav` |
| `wave2d` | damped 2D wave equation (compute + pixel shader) | `main` (gpu), `nav` |
| `scatter` | 50,000-particle dynamical flows (compute + instanced plot) | `main` (gpu), `nav` |

They are not part of the gizmos workspace (each has its own `[workspace]`) and depend on gizmos'
crates by path. Run one with `gizmo dev examples/<name>` or `gizmo studio examples/<name>`.

To start a project of your own from one, install `gizmo` with the examples embedded and scaffold
a copy, which depends on gizmos by git:

```bash
cargo install --path crates/gizmo-cli --features examples
gizmo init --example arm2d --dir my-arm
```

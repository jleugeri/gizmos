# Example gizmos

Each folder is a gizmo's repository with an engine of its own: a crate whose `package()` builds
the gizmo package (here with WebGPU views, `gpu_engine`), its own `gizmo` (`src/bin/gizmo.rs`)
and its instances in `instances/<slug>/instance.json`:

| Example | Engine | Views |
|---|---|---|
| `arm2d` | two-segment PID robot arm | `arm` (keyed SVG), `plot` (gpu), `nav` |
| `domain-color` | complex domain coloring (pixel shader) | `main` (gpu), `nav` |
| `wave2d` | damped 2D wave equation (compute + pixel shader) | `main` (gpu), `nav` |
| `scatter` | 50,000-particle dynamical flows (compute + instanced plot) | `main` (gpu), `nav` |

They are not part of the gizmos workspace (each has its own `[workspace]`) and depend on gizmos'
crates by path. Run one with `gizmo dev examples/<name>`.

To start a gizmo of your own from one, copy its folder and point its gizmos dependencies at
`https://github.com/jleugeri/gizmos` (by git) instead of the paths.

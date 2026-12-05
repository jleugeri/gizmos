# WebGPU Scientific Gizmos

A lean, framework-free toolkit for GPU-accelerated interactive scientific and engineering visualizations ("gizmos") built in **Rust + WGSL (`wgpu`)**, compiled to a single shared WebAssembly bundle (`wasm-pack`), and embedded into static websites or HTML presentations with plain HTML5 + CSS + aligned SVG overlays.

## Workspace Layout

```text
gizmos/
├── Cargo.toml                  # Workspace root & size-optimized [profile.release]
├── PLAN.md                     # Architecture plan, learnings, and future gizmo backlog
├── crates/
│   ├── gizmo-core/             # SHIPPABLE FRAMEWORK CRATE (zero demos!):
│   │                           #   GpuRuntime/GpuContext, Gizmo trait, FullscreenPass,
│   │                           #   ComputePass/PingPongStorage, InstancedPlotPass,
│   │                           #   and optional `wasm` feature (GizmoHandle + create_gizmo_with)
│   ├── gizmo-dpc/              # DPC / TickTockTokens interactive neuron & network explorer
│   ├── gizmo-domain-color/     # Demo: complex-plane domain coloring (pixel shader)
│   ├── gizmo-wave2d/           # Demo: 2D damped wave equation (compute + pixel shader)
│   ├── gizmo-scatter/          # Demo: 50k-particle RK2 dynamical flow (compute + SDF scatter)
│   └── site-wasm/              # Thin (~28-line) feature-gated site bundle wiring chosen gizmos
└── web/
    ├── gizmo.css               # SHIPPABLE FRAMEWORK CSS (responsive, light/dark, print-ready)
    ├── gizmo-host.js           # SHIPPABLE FRAMEWORK JS (100% demo-free host runtime)
    ├── index.html              # Interactive gallery of all gizmos
    └── dpc.html                # Multi-embed DPC essay demo (4 preset instances on one page)
```

## Shipping the Framework Without the Demos

The framework itself consists solely of:
- **`crates/gizmo-core`** (enable `features = ["wasm"]` in your site's WASM crate)
- **`web/gizmo-host.js`** and **`web/gizmo.css`** (zero hardcoded gizmo names)

To build a bundle containing **only specific gizmos** (excluding all other demos):

```bash
wasm-pack build crates/site-wasm --target web --release --out-dir ../../web/pkg -- --no-default-features --features dpc
```

Or in a separate downstream repository, depend on `gizmo-core = { ..., features = ["wasm"] }` and register your own gizmos in ~15 lines using `gizmo_core::wasm::create_gizmo_with`.

## Build & Run Locally

Prerequisites: `rustup target add wasm32-unknown-unknown`, `wasm-pack`, and `binaryen` (`wasm-opt`).

```bash
# 1. Typecheck & unit-test the workspace
cargo test --workspace

# 2. Build the single release WASM bundle into web/pkg
wasm-pack build crates/site-wasm --target web --release --out-dir ../../web/pkg

# 3. Shrink WASM binary with wasm-opt (standard browser-supported features only)
wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue -o web/pkg/site_wasm_bg.wasm web/pkg/site_wasm_bg.wasm

# 4. Serve over HTTP (ES modules + WASM require HTTP, not file://)
python3 -m http.server 8080 --directory web
```

Open `http://localhost:8080/` in a WebGPU-capable browser (Chrome, Edge, or Safari).

### Measured Bundle Size (`wgpu` 30, WebGPU-only feature set)

Includes `gizmo-core`, `gizmo-dpc`, `gizmo-domain-color`, `gizmo-wave2d`, and `gizmo-scatter`:

| Artifact | Raw size | Gzipped transfer |
| :--- | :--- | :--- |
| `web/pkg/site_wasm_bg.wasm` (post `wasm-opt -Oz`) | 235 KB | 103.6 KB |
| `web/pkg/site_wasm.js` | 64 KB | 12.4 KB |
| **Total WASM + JS glue** | **299 KB** | **~116.0 KB** |

## Embedding in Any Static Site (Astro, Hugo, Quarto, Reveal.js)

Copy `web/gizmo.css`, `web/gizmo-host.js`, and `web/pkg/` into your site's static assets, load the stylesheet and module script once, and declare gizmos with plain HTML:

```html
<link rel="stylesheet" href="/gizmos/gizmo.css">
<script type="module" src="/gizmos/gizmo-host.js"></script>

<figure
  class="gizmo"
  data-gizmo="wave2d"
  data-x-label="x"
  data-y-label="y"
  data-poster="/images/wave2d-fallback.png"
  data-export="true"
>
  <div class="gizmo-stage">
    <canvas class="gizmo-canvas"></canvas>
    <svg class="gizmo-overlay" aria-hidden="true"></svg>
  </div>
  <div class="gizmo-metrics"></div>
  <div class="gizmo-controls">
    <label>Speed <input type="range" data-param="c" min="0.2" max="1.5" step="0.05" value="1.0"></label>
    <label>Damping <input type="range" data-param="damping" min="0" max="0.15" step="0.005" value="0.012"></label>
    <button type="button" data-action="pause">Pause</button>
    <button type="button" data-action="reset">Clear</button>
  </div>
  <figcaption>2D damped wave equation on WebGPU.</figcaption>
</figure>
```

### Supported Declarative Attributes
- `data-gizmo="<name>"`: selects the registered Rust gizmo (`domain-color`, `wave2d`, `scatter`, `demo`).
- `data-param="<name>"`: binds `<input type="range|number|checkbox">` or `<select>` to `Gizmo::set_param`.
- `data-action="<name>"`: binds `<button>` to `Gizmo::action` (with `data-action="pause"` handled built-in).
- `data-config="preset.json"` or `<script type="application/json" class="gizmo-config">`: passes structured per-instance JSON to `Gizmo::load_config`.
- `data-x-label`, `data-y-label`, `data-x-unit`, `data-y-unit`, `data-x-log="true"`, `data-y-log="true"`: configures the aligned SVG overlay axes, SI formatting, and hover coordinate crosshair.
- `data-zoom="true"`: enables scroll-wheel zooming (`Gizmo::wheel`) without hijacking page scroll on non-zooming gizmos.
- `data-poster="fallback.png"`: displays a static fallback figure if `navigator.gpu` is unavailable.
- `data-export="true"`: adds **PNG** (canvas + SVG overlay composite) and **5s WebM** (fixed-`dt` 60 fps loop) export buttons. Printing (`Cmd+P`) automatically snapshots WebGPU canvases so PDF exports never render blank.

## Adding a New Gizmo

1. Create `crates/gizmo-<name>/` depending on `gizmo-core`, `wgpu`, and `bytemuck`.
2. Implement `gizmo_core::Gizmo` using `FullscreenPass`, `ComputePass` / `PingPongStorage`, and/or `InstancedPlotPass` (keep uniform structs `#[repr(C)]` and assert `size_of::<U>() % 16 == 0`).
3. Add the crate to `crates/site-wasm/Cargo.toml` and register its name in `instantiate_gizmo` inside `crates/site-wasm/src/lib.rs`.
4. Rebuild `web/pkg` with `wasm-pack` + `wasm-opt -Oz`.

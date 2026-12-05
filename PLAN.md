# Implementation Plan: Lean Rust + WebGPU (`wgpu`) Scientific Gizmos

## 1. Overview, Goals & Non-Goals

This repository will house a lean, future-proof, framework-free toolkit for building GPU-accelerated interactive scientific/engineering visualizations ("gizmos") in **Rust + WGSL (`wgpu`)**, compiled to WebAssembly (`wasm-pack`) for static websites and reusable in presentations.

### Goals
* **Zero framework lock-in:** No Rust web UI frameworks (`Leptos`, `egui`), no JS frameworks (`React`, `Vite` required). Standard HTML5 DOM elements handle controls, a `<canvas>` hosts `wgpu` pixel/compute shaders, and an aligned transparent `<svg>` overlay renders crisp, CSS-styled axes, ticks, and labels.
* **CSS-first layout & theming:** Placement, sizing, dark/light mode, and typography are controlled entirely by the host site's CSS.
* **Shared core crate, single site bundle:** Avoid experimental WASM dynamic linking (`.dll`/`.so`). Use a Cargo workspace with a shared library crate (`gizmo-core`) and a single `wasm-pack` entry crate (`site-wasm`) so visitors download `wgpu` **once** (~400–700 KB gzipped) and each new gizmo adds only a few kilobytes.
* **First-class compute + pixel shaders:** Support standalone WGSL fragment shaders, ping-pong GPU compute passes, and instanced GPU scatter/line rendering directly from compute storage buffers (zero CPU readback).
* **Presentation-friendly exports:** Include browser-side PNG snapshot and WebM/MP4 loop recording (`canvas.captureStream()`) for reliable PowerPoint embedding, alongside live browser/HTML-slide execution.

### Non-Goals
* Do **not** use `plotters` or `vello` for GPU rendering.
* Do **not** couple gizmos to any specific static-site generator (Hugo/Astro/Quarto); integration must be a single ES module script + declarative HTML attributes.

---

## 2. Prerequisites & Toolchain Verification

Observed on host: `rustc 1.98.1` and `cargo` are installed. Before Milestone 1, the implementing agent should verify/install:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-pack
# Optional but recommended for final binary shrinking & size auditing:
brew install binaryen        # provides wasm-opt
cargo install twiggy         # WASM size profiler
```

---

## 3. Cargo Workspace & File Structure

```text
gizmos/
├── PLAN.md
├── Cargo.toml                      # Workspace root + size-optimized [profile.release]
├── crates/
│   ├── gizmo-core/                 # Shared library crate (trait, wgpu setup, passes)
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── gpu.rs              # GpuContext (WebGPU surface, device, queue, resize)
│   │       ├── fullscreen.rs       # FullscreenPass (vertex-less triangle + Uniforms)
│   │       ├── compute.rs          # ComputePass + PingPongStorage<T>
│   │       └── plot_pass.rs        # InstancedPlotPass (SDF circles/lines from GPU buffer)
│   ├── gizmo-domain-color/         # M2: Pixel shader demo (complex function domain coloring)
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       └── shader.wgsl
│   ├── gizmo-wave2d/               # M3: Compute + pixel shader demo (2D wave / reaction-diffusion)
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── step.wgsl
│   │       └── render.wgsl
│   ├── gizmo-scatter/              # M4: Compute + InstancedPlotPass + SVG axes demo
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── sim.wgsl
│   │       └── scatter.wgsl
│   └── site-wasm/                  # Single wasm-pack cdylib exposing all gizmos by name
│       ├── Cargo.toml
│       └── src/lib.rs
└── web/
    ├── index.html                  # Demo gallery showcasing all gizmos
    ├── gizmo.css                   # Clean default layout/theming (easily overridden by host)
    └── gizmo-host.js               # ~80-120 lines: discovery, Resize/IntersectionObserver, SVG axes, capture
```

### Recommended Root `Cargo.toml` Release Profile

```toml
[workspace]
members = ["crates/*"]
resolver = "2"

[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

In `crates/*/Cargo.toml`, enable **`wgpu` with `default-features = false` and only the `webgpu` feature** (plus `wgsl`) when targeting compute-capable WebGPU, avoiding unused native/WebGL backend bloat.

---

## 4. Core Abstractions & HTML/CSS Contract

### 4.1 Rust `Gizmo` Trait (`gizmo-core`)

Keep the trait minimal so adding a new gizmo takes ~30–60 lines of Rust + `.wgsl`:

```rust
pub struct ViewBounds {
    pub x_min: f32,
    pub x_max: f32,
    pub y_min: f32,
    pub y_max: f32,
}

pub trait Gizmo {
    fn new(gpu: &GpuContext) -> Self where Self: Sized;
    fn set_param(&mut self, name: &str, value: f32);
    fn load_config(&mut self, _json: &str) -> Result<(), String> { Ok(()) } // Per-instance JSON presets
    fn action(&mut self, _name: &str) {}                                   // Reset, Play/Pause, Step, Inject
    fn pointer(&mut self, _norm_x: f32, _norm_y: f32, _pressed: bool) {}
    fn wheel(&mut self, _norm_x: f32, _norm_y: f32, _delta_y: f32) {}
    fn resize(&mut self, _gpu: &GpuContext, _width: u32, _height: u32) {}
    fn bounds(&self) -> Option<ViewBounds> { None }                        // Used by JS to sync SVG axes
    fn metrics(&self) -> Option<String> { None }                           // Optional JSON KPIs for .gizmo-metrics
    fn frame(&mut self, gpu: &GpuContext, view: &wgpu::TextureView, dt: f32);
}
```

### 4.2 `gizmo-core` Reusable Helpers

1. **Shared `GpuRuntime` + per-canvas `GpuContext` (`gpu.rs`):**
   * Keeps a **single shared `wgpu::Instance` + `Adapter` + `Device` + `Queue`** (`Arc<GpuRuntime>`) across all gizmos on a page so multi-figure essays (e.g., 4+ embeds on one post) do not allocate multiple WebGPU devices.
   * Each gizmo receives a lightweight `GpuContext` holding a clone of the shared runtime plus its own `wgpu::Surface`, format, and dimensions, exposing `resize(width, height)` with a guard ignoring `width == 0 || height == 0`.
2. **`FullscreenPass` (`fullscreen.rs`):**
   * Compiles a WGSL shader containing a vertex-less fullscreen triangle (`@vertex fn vs_main(@builtin(vertex_index) i: u32)`) and user-supplied `@fragment fn fs_main`.
   * Manages a 16-byte-aligned `Uniforms` buffer (`bytemuck::Pod + Zeroable`) and optional read-only storage/texture bindings.
3. **`ComputePass` / `PingPongStorage` (`compute.rs`):**
   * Double-buffered `wgpu::Buffer` or `wgpu::Texture` pair with `.swap()` so each simulation step reads `A` and writes `B` without CPU readback.
   * Keep the abstraction open to `atomic<u32>`/`atomic<i32>` storage buffers and `dispatch_workgroups_indirect` for future sparse/event-driven GPU simulations (e.g., porting `TTT/metal_shader`).
4. **`InstancedPlotPass` (`plot_pass.rs`):**
   * ~40-line WGSL instanced shader drawing anti-aliased SDF circles (scatter points) or line segments directly from a `storage<read>` GPU buffer, transformed by `ViewBounds` `[x_min, x_max, y_min, y_max]`.

### 4.3 Declarative HTML/CSS Embed Contract

Any webpage embeds a gizmo with plain HTML and CSS (responsive `width: 100%` to fit narrow article columns like `jleugeri.github.io`'s 800 px layout, zero external CDNs or cookies):

```html
<figure class="gizmo" data-gizmo="wave2d" data-poster="fallback.png" data-export="true">
  <div class="gizmo-stage">
    <canvas class="gizmo-canvas"></canvas>
    <svg class="gizmo-overlay" aria-hidden="true"></svg>
  </div>
  <div class="gizmo-metrics"></div>
  <div class="gizmo-controls">
    <label>Damping <input type="range" data-param="damping" min="0" max="0.2" step="0.005" value="0.02"></label>
    <label>Speed   <input type="range" data-param="c"       min="0.2" max="1.5" step="0.05"  value="1.0"></label>
    <button type="button" data-action="reset">Reset</button>
  </div>
  <!-- Optional per-instance JSON preset (or data-config="preset.json" on <figure>): -->
  <!-- <script type="application/json" class="gizmo-config">{ ... }</script> -->
  <figcaption>2D Damped Wave Equation (WebGPU Compute + Pixel Shader)</figcaption>
</figure>
```

### 4.4 `web/gizmo-host.js` Responsibilities

1. **Feature Detection & Graceful Fallback:** Check `navigator.gpu` and `await navigator.gpu.requestAdapter()`. If unavailable, render `data-poster` (when provided) or a clean, CSS-styled fallback notice inside `.gizmo-stage` instead of throwing an uncaught WASM panic.
2. **Auto-Discovery, Presets & Controls:** Query all `[data-gizmo]`, instantiate the matching Rust gizmo handle from the shared `site_wasm` runtime, load any `data-config` URL or inline `.gizmo-config` JSON via `handle.load_config()`, wire all `[data-param]` inputs (`range`, `number`, `select`, `checkbox`) to `handle.set_param(name, val)`, and wire `[data-action]` buttons to `handle.action(name)` (plus built-in `pause` toggle).
3. **DPR-Aware `ResizeObserver`:** Resize `canvas.width = Math.round(rect.width * dpr)` and `canvas.height = Math.round(rect.height * dpr)` (clamped to device max texture dimension) and call `handle.resize(w, h)`.
4. **Power-Saving `IntersectionObserver`:** Pause the `requestAnimationFrame` loop whenever a gizmo is scrolled off-screen; resume when visible.
5. **Aligned SVG Axes, SI Formatting & Crosshair Overlay:** If `handle.bounds()` returns `{ x_min, x_max, y_min, y_max }`, render crisp SVG gridlines, ticks (with SI prefixes via `formatSI`, optional `data-x-unit`/`data-y-unit` and `data-x-log`/`data-y-log`), optional reference markers, and a hover crosshair + numeric coordinate readout (inspired by `learning_analog_design/src/plot.js`). Update `.gizmo-metrics` when `handle.metrics()` returns KPI values.
6. **Pointer, Print & Presentation Export Hooks:** Forward normalized `(x, y, pressed)` pointer events and wheel zoom events; hook `beforeprint`/`afterprint` to snapshot canvases to `<img>` so `Cmd+P`/PDF export never prints blank WebGPU canvases; provide PNG snapshot (`canvas.toDataURL()`) and fixed-`dt` WebM loop recording (`canvas.captureStream(60)` + `MediaRecorder`) for stutter-free PowerPoint/Reveal.js slides.

---

## 5. Incremental Implementation Milestones

* **Milestone 1 — Workspace Skeleton & `FullscreenPass`:**
  * Initialize workspace `Cargo.toml`, `gizmo-core` (`GpuContext`, `FullscreenPass`), `site-wasm`, and `web/` (`index.html`, `gizmo.css`, `gizmo-host.js`).
  * Verify `wasm-pack build crates/site-wasm --target web --release` succeeds and renders a minimal animated shader on `http://localhost:8080/`.
* **Milestone 2 — Pixel Shader Gizmo (`gizmo-domain-color`):**
  * Implement complex-plane domain coloring (e.g., $f(z) = (z^2 - 1)(z - 2 - i)^2 / (z^2 + 2 + 2i)$ or tunable poles/zeros via sliders + pointer drag).
* **Milestone 3 — Compute + Pixel Shader Gizmo (`gizmo-wave2d`):**
  * Implement `ComputePass` + `PingPongStorage` in `gizmo-core`.
  * Build a 2D damped wave equation (or Gray–Scott reaction–diffusion) where clicking/dragging injects disturbances and sliders tune wave speed/damping in real time.
* **Milestone 4 — Hybrid Compute + `InstancedPlotPass` + SVG Axes (`gizmo-scatter`):**
  * Implement `InstancedPlotPass` in `gizmo-core` and SVG axis/tick synchronization in `gizmo-host.js`.
  * Build a 50,000-point GPU-simulated dynamical system (e.g., Lorenz/coupled oscillators or phase-space flow) rendered via instanced SDF points with wheel zoom, pan, and crisp CSS-styled SVG axes.
* **Milestone 5 — Presentation Export & Size Audit:**
  * Add optional PNG / 5-second WebM capture button to `gizmo-host.js` (can be toggled via `data-export="true"`).
  * Run `wasm-opt -Oz` and `twiggy top -n 20` on `site_wasm_bg.wasm`; verify gzipped transfer size and document build/embed usage in `README.md`.

---

## 6. Verification Checklist & Common Pitfalls

### Verification Commands
```bash
# 1. Native typecheck of shared/gizmo crates
cargo check --workspace

# 2. Build WASM bundle
wasm-pack build crates/site-wasm --target web --release --out-dir ../../web/pkg

# 3. Optional extra size pass + measurement
wasm-opt -Oz -o web/pkg/site_wasm_bg.wasm web/pkg/site_wasm_bg.wasm
gzip -c web/pkg/site_wasm_bg.wasm | wc -c

# 4. Serve over HTTP (WASM/ES modules fail on file://)
python3 -m http.server 8080 --directory web
```
Verify in Chrome/Safari with DevTools open: zero console errors, smooth 60 fps animation, sliders update uniforms immediately, scrolling off-screen pauses `rAF`, and SVG ticks align with GPU plot coordinates during resize/zoom.

### Technical Pitfalls to Avoid
1. **WGSL Uniform Alignment:** WGSL uniform buffers require 16-byte alignment (`vec4<f32>` packing). Always pad Rust `#[repr(C)]` uniform structs to multiples of 16 bytes and assert `std::mem::size_of::<Uniforms>() % 16 == 0`.
2. **Zero-Size Canvas Panic:** `surface.configure()` panics in `wgpu` if `width == 0` or `height == 0` (common on initial layout before CSS settles). Guard `resize()` against zero dimensions.
3. **Re-Entrant `RefCell` Panics:** If `requestAnimationFrame` holds a `borrow_mut()` on the gizmo state while a DOM event fires synchronously, `RefCell` will panic. Keep `frame()` self-contained and queue or apply `set_param` outside `frame()`.
4. **Version Alignment:** Keep `wgpu`, `wasm-bindgen`, and `web-sys` versions mutually compatible (check `wgpu`'s `Cargo.lock` / release notes so `web-sys` WebGPU `unstable-apis` flags match if needed).
5. **Async Surface Creation in `wasm_bindgen`:** `adapter.request_device()` and `create_surface()` are `async` in the browser; initialize the shared `GpuRuntime` and per-canvas `GpuContext` asynchronously in `site-wasm` before returning the gizmo handle to JS.
6. **WebGPU Canvas Printing & Snapshot Readback:** WebGPU swapchain textures may clear between frames, causing `canvas.toDataURL()` or `Cmd+P` printouts to appear blank unless captured right after submitting a frame (inside the `rAF` callback or right after an explicit `render_frame()` call).

---

## 7. Future Gizmo Backlog & Reusable Local Assets

Consolidation of candidate research/teaching gizmos and reusable code identified in sibling repositories under `/Users/johannes/Projects`:

### Planned / Candidate Gizmos to Port Later
1. **DPC / TickTockTokens Interactive Neuron & Network Explorer:**
   * Replaces the heavy Blazor WASM + Plotly.js iframes in `Old website attemps/_posts/2023-04-08-dpc-paper/2023-04-08-dpc-paper.md`.
   * Reuses JSON scenario fixtures (`Old website attemps/blazor/DPCBlazor/data/net_*.json`), pure-Rust continuous-time event engine (`rust_event_sim/src/graph.rs`) for small tutorial networks, and Metal compute kernels (`TTT/metal_shader/Shaders.metal`, ported to WGSL with `u32`-packed `NodeParams`, atomics, and indirect dispatch) for large GPU sheets.
2. **2D Toroidal Phase-Attractor / Grid-Cell Sheet:**
   * Port of `head-direction-network/toroidal_hybrid_phase_attractor.py` (`ComputePass` + `PingPongStorage` + `FullscreenPass`). Interactive velocity steering $(\omega_x, \omega_y)$ via pointer and live tuning of `eta_1`, `inh`, and `if_t_refrac`.
3. **Delayed-PID Pendulum & Phase-Space Lab:**
   * Interactive browser replacement for the static lecture videos in `neuromorphic_control` (`phase_space_*.mp4`, `pendulum_pid_delay*.mp4`, `stabilize_at_angle_*.mp4`). Combines `FullscreenPass` vector field, `InstancedPlotPass` trajectories, SVG axes/pendulum, tunable $K_p, K_d, K_i, \tau$, and click-to-disturb impulses.
4. **Cerebellar $k$-Sparse vs. Dense MLP Continual-Learning Visualizer:**
   * Interactive counterpart to `cerebellum_hardware` (`walk_*.mp4`, `cons_*_dashboard.mp4`). Move a probe across a 2D target field to compare global interference (dense basis) vs. zero-interference local adaptation ($k$-sparse tiling).
5. **Recurrent Memory Conservation Law Phase Portrait (Act 1):**
   * From `cerebellum_hardware/README.md`: interactive $(\dot{w}, \dot{v})$ landscape with invariant hyperbolas $w^2 - T v^2 = \text{const}$, clickable initial conditions, horizon slider $T$, and toggle between end-to-end gradient flow ($w \to 0$ saddle collapse) and frozen-$w$ reservoir adaptation.
6. **Tropical Eikonal vs. Diffusive Planning Maze:**
   * From `dendrites_are_all_you_need/PUBLICATION_PLAN.md` (Pillar 4): interactive 2D room/doorway maze comparing flat diffusive Successor Representations (Local Proximity Trap) against tropical Eikonal wavefronts and hierarchical doorway clamping.
7. **Spiking QUBO / Ising Spin-Glass Solver:**
   * From `QUBO` / `tnt-multi-dendrites`: 2D spin/oscillator lattice with tunable coupling, noise/annealing schedule, and live energy readout.

### Reusable UI / Engineering References
* **SVG charting & SI formatting:** `learning_analog_design/src/plot.js` (`formatSI`, log ticks, reference markers, hover crosshair + readout) and `learning_analog_design/src/components/SpiceLab.js` (KPI metric strip, status pill, preset controls).
* **Host-site integration target:** `jleugeri.github.io/src/styles/style.scss` (`800px` centered column, `Lora`/`Montserrat`, KaTeX, zero-tracking/zero-CDN static build).

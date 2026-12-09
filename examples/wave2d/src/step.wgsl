struct StepUniforms {
    grid: vec2<u32>,
    c_sq_dt_sq: f32,      // (c * dt)^2, clamped for CFL stability
    damping: f32,         // gamma * dt
    pointer: vec2<f32>,   // normalized [0, 1] x [0, 1] (y = 0 bottom)
    pointer_strength: f32,
    brush_radius: f32,    // in grid cells
    absorbing: u32,       // 0 = reflecting walls, 1 = absorbing sponge border
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

@group(0) @binding(0) var<uniform> u: StepUniforms;
@group(0) @binding(1) var<storage, read> src: array<vec2<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec2<f32>>;

fn sample_u(x: i32, y: i32, w: i32, h: i32) -> f32 {
    let cx = clamp(x, 0, w - 1);
    let cy = clamp(y, 0, h - 1);
    return src[u32(cy * w + cx)].x;
}

@compute @workgroup_size(16, 16)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u.grid.x;
    let h = u.grid.y;
    if (gid.x >= w || gid.y >= h) {
        return;
    }

    let ix = i32(gid.x);
    let iy = i32(gid.y);
    let iw = i32(w);
    let ih = i32(h);
    let idx = gid.y * w + gid.x;

    let cur = src[idx];
    let u_c = cur.x;
    let u_prev = cur.y;

    // 9-point isotropic Laplacian for circular wavefronts
    let u_l  = sample_u(ix - 1, iy,     iw, ih);
    let u_r  = sample_u(ix + 1, iy,     iw, ih);
    let u_d  = sample_u(ix,     iy - 1, iw, ih);
    let u_u  = sample_u(ix,     iy + 1, iw, ih);
    let u_dl = sample_u(ix - 1, iy - 1, iw, ih);
    let u_dr = sample_u(ix + 1, iy - 1, iw, ih);
    let u_ul = sample_u(ix - 1, iy + 1, iw, ih);
    let u_ur = sample_u(ix + 1, iy + 1, iw, ih);

    let lap = (4.0 * (u_l + u_r + u_d + u_u) + (u_dl + u_dr + u_ul + u_ur) - 20.0 * u_c) / 6.0;

    // Optional absorbing sponge layer near walls
    var local_damp = u.damping;
    if (u.absorbing != 0u) {
        let margin = 18.0;
        let dx_edge = min(f32(gid.x), f32(w - 1u - gid.x));
        let dy_edge = min(f32(gid.y), f32(h - 1u - gid.y));
        let edge_dist = min(dx_edge, dy_edge);
        if (edge_dist < margin) {
            let s = 1.0 - edge_dist / margin;
            local_damp += 0.22 * s * s;
        }
    }

    let half_d = 0.5 * local_damp;
    var u_next = (2.0 * u_c - (1.0 - half_d) * u_prev + u.c_sq_dt_sq * lap) / (1.0 + half_d);

    // Dirichlet clamping on outer 1-cell border in reflecting mode if desired,
    // or Neumann (free reflection via clamped neighbor sampling above).
    // Inject smooth Gaussian disturbance when pointer is active.
    if (abs(u.pointer_strength) > 1e-4) {
        let px = u.pointer.x * f32(w - 1u);
        let py = u.pointer.y * f32(h - 1u);
        let dx = f32(gid.x) - px;
        let dy = f32(gid.y) - py;
        let r2 = (dx * dx + dy * dy) / max(u.brush_radius * u.brush_radius, 1.0);
        if (r2 < 9.0) {
            u_next += u.pointer_strength * exp(-r2);
        }
    }

    u_next = clamp(u_next, -3.0, 3.0);
    dst[idx] = vec2<f32>(u_next, u_c);
}

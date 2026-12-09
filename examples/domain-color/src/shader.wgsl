struct Uniforms {
    bounds: vec4<f32>,    // x_min, x_max, y_min, y_max
    pole: vec2<f32>,      // movable pole p1 = (re, im)
    time: f32,
    orbit_speed: f32,
    contours: f32,
    preset: f32,
    _pad0: f32,
    _pad1: f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
}

fn cdiv(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let denom = max(dot(b, b), 1e-12);
    return vec2<f32>(a.x * b.x + a.y * b.y, a.y * b.x - a.x * b.y) / denom;
}

fn cexp(z: vec2<f32>) -> vec2<f32> {
    let r = exp(clamp(z.x, -20.0, 20.0));
    return vec2<f32>(r * cos(z.y), r * sin(z.y));
}

fn csin(z: vec2<f32>) -> vec2<f32> {
    let ey = exp(clamp(z.y, -15.0, 15.0));
    let emy = exp(clamp(-z.y, -15.0, 15.0));
    let ch = 0.5 * (ey + emy);
    let sh = 0.5 * (ey - emy);
    return vec2<f32>(sin(z.x) * ch, cos(z.x) * sh);
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> vec3<f32> {
    let k = vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0);
    let p = abs(fract(vec3<f32>(h) + k) * 6.0 - 3.0);
    return v * mix(vec3<f32>(1.0), clamp(p - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)), s);
}

fn eval_fn(z: vec2<f32>) -> vec2<f32> {
    let p1 = u.pole;
    let mode = i32(round(u.preset));

    if (mode == 1) {
        // Essential singularity at p1 modulated by (z + 1)
        let inv = cdiv(vec2<f32>(0.7, 0.0), z - p1);
        return cmul(cexp(inv), z + vec2<f32>(1.0, 0.0));
    }

    if (mode == 2) {
        // Meromorphic trigonometric ratio: sin(2*(z - p1)) / (z^2 + 1)
        let num = csin(2.0 * (z - p1));
        let den = cmul(z, z) + vec2<f32>(1.0, 0.0);
        return cdiv(num, den);
    }

    // Default (mode == 0): Rational function with two fixed zeros (+/-1),
    // one orbiting zero, one movable pole p1, and one conjugate-like pole p2.
    let theta = u.time * u.orbit_speed;
    let z3 = vec2<f32>(0.9 * cos(theta), 0.9 * sin(theta));
    let p2 = vec2<f32>(-1.15, -0.75);

    let z_sq_m1 = cmul(z, z) - vec2<f32>(1.0, 0.0);
    let num = cmul(z_sq_m1, z - z3);
    let den = cmul(z - p1, z - p2);
    return cdiv(num, den);
}

@fragment
fn fs_main(in: FullscreenVsOut) -> @location(0) vec4<f32> {
    let x = mix(u.bounds.x, u.bounds.y, in.uv.x);
    let y = mix(u.bounds.z, u.bounds.w, in.uv.y);
    let z = vec2<f32>(x, y);

    let w = eval_fn(z);
    let mag = length(w);
    let arg = atan2(w.y, w.x);

    // Map argument to cyclic hue in [0, 1)
    let hue = fract(arg / 6.283185307 + 1.0);

    // Map log-magnitude smoothly to lightness/saturation (zeros dark, poles bright)
    let log_mag = log2(max(mag, 1e-12));
    let l = 0.5 + atan(log_mag * 0.45) / 3.14159265;
    let sat = 0.85 * (1.0 - 0.55 * pow(abs(2.0 * l - 1.0), 2.2));
    let val = clamp(0.14 + 1.25 * l, 0.0, 1.0);
    var rgb = hsv_to_rgb(hue, sat, val);

    // Anti-aliased log-modulus and phase contour lines
    if (u.contours > 0.01) {
        let m_grid = abs(fract(log_mag + 0.5) - 0.5);
        let m_fw = max(fwidth(log_mag), 1e-4);
        let m_line = 1.0 - smoothstep(0.0, 1.4 * m_fw, m_grid);

        let phase_steps = arg * (6.0 / 3.14159265); // 12 rays around each zero/pole
        let p_grid = abs(fract(phase_steps + 0.5) - 0.5);
        let p_fw = max(fwidth(phase_steps), 1e-4);
        // Suppress branch-cut artifact along negative real axis
        let p_line = select(0.0, 1.0 - smoothstep(0.0, 1.4 * p_fw, p_grid), p_fw < 0.35);

        let contour = clamp(0.42 * m_line + 0.25 * p_line, 0.0, 0.7) * clamp(u.contours, 0.0, 2.0);
        rgb = mix(rgb, vec3<f32>(0.06, 0.08, 0.12), contour);
    }

    // Subtle crisp ring highlighting the draggable pole p1
    let span = max(u.bounds.y - u.bounds.x, u.bounds.w - u.bounds.z);
    let d_pole = length(z - u.pole) / span;
    let ring = 1.0 - smoothstep(0.0025, 0.0055, abs(d_pole - 0.018));
    rgb = mix(rgb, vec3<f32>(1.0, 1.0, 1.0), 0.85 * ring);

    return vec4<f32>(rgb, 1.0);
}

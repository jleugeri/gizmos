struct RenderUniforms {
    grid: vec2<u32>,
    gain: f32,
    _pad: f32,
}

@group(0) @binding(0) var<uniform> u: RenderUniforms;
@group(1) @binding(0) var<storage, read> field: array<vec2<f32>>;

fn fetch(ix: i32, iy: i32) -> f32 {
    let w = i32(u.grid.x);
    let h = i32(u.grid.y);
    let x = clamp(ix, 0, w - 1);
    let y = clamp(iy, 0, h - 1);
    return field[u32(y * w + x)].x;
}

fn sample_bilinear(uv: vec2<f32>) -> f32 {
    let gx = uv.x * f32(u.grid.x - 1u);
    let gy = uv.y * f32(u.grid.y - 1u);
    let x0 = i32(floor(gx));
    let y0 = i32(floor(gy));
    let fx = fract(gx);
    let fy = fract(gy);

    let v00 = fetch(x0,     y0);
    let v10 = fetch(x0 + 1, y0);
    let v01 = fetch(x0,     y0 + 1);
    let v11 = fetch(x0 + 1, y0 + 1);
    return mix(mix(v00, v10, fx), mix(v01, v11, fx), fy);
}

@fragment
fn fs_main(in: FullscreenVsOut) -> @location(0) vec4<f32> {
    let eps = vec2<f32>(1.0 / f32(u.grid.x), 1.0 / f32(u.grid.y));
    let h_c = sample_bilinear(in.uv);
    let h_x = sample_bilinear(in.uv + vec2<f32>(eps.x, 0.0)) - sample_bilinear(in.uv - vec2<f32>(eps.x, 0.0));
    let h_y = sample_bilinear(in.uv + vec2<f32>(0.0, eps.y)) - sample_bilinear(in.uv - vec2<f32>(0.0, eps.y));

    let v = tanh(h_c * u.gain);

    // Diverging scientific palette: deep indigo-cyan (-) -> dark slate (0) -> warm amber-gold (+)
    let neg_col = vec3<f32>(0.10, 0.58, 0.92);
    let mid_col = vec3<f32>(0.08, 0.11, 0.17);
    let pos_col = vec3<f32>(0.97, 0.56, 0.18);

    var rgb = select(
        mix(mid_col, neg_col, clamp(-v, 0.0, 1.0)),
        mix(mid_col, pos_col, clamp(v, 0.0, 1.0)),
        v >= 0.0
    );

    // Subtle directional surface lighting to accentuate wavefront curvature
    let normal = normalize(vec3<f32>(-h_x * 4.5, -h_y * 4.5, 1.0));
    let light_dir = normalize(vec3<f32>(0.35, 0.55, 0.75));
    let spec = pow(max(dot(normal, light_dir), 0.0), 18.0);
    rgb += vec3<f32>(0.22, 0.26, 0.32) * spec;

    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

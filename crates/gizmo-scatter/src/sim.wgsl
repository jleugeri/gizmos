struct SimUniforms {
    count: u32,
    system: u32,     // 0 = Lorenz, 1 = Driven Duffing, 2 = Van der Pol
    dt: f32,
    time: f32,
    param_a: f32,    // Lorenz rho / Duffing gamma / Van der Pol mu
    param_b: f32,    // Lorenz sigma / Duffing damping / Van der Pol omega
    _pad0: f32,
    _pad1: f32,
}

struct PlotPoint {
    x: f32,
    y: f32,
    value: f32,
    size: f32,
}

@group(0) @binding(0) var<uniform> u: SimUniforms;
@group(0) @binding(1) var<storage, read_write> states: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> plot_points: array<PlotPoint>;

fn lorenz_deriv(p: vec3<f32>, sigma: f32, rho: f32, beta: f32) -> vec3<f32> {
    return vec3<f32>(
        sigma * (p.y - p.x),
        p.x * (rho - p.z) - p.y,
        p.x * p.y - beta * p.z,
    );
}

fn duffing_deriv(p: vec2<f32>, t: f32, gamma: f32, delta: f32) -> vec2<f32> {
    // x' = y, y' = x - x^3 - delta*y + gamma*cos(1.2*t)
    return vec2<f32>(
        p.y,
        p.x - p.x * p.x * p.x - delta * p.y + gamma * cos(1.2 * t),
    );
}

fn vdp_deriv(p: vec2<f32>, mu: f32) -> vec2<f32> {
    return vec2<f32>(
        p.y,
        mu * (1.0 - p.x * p.x) * p.y - p.x,
    );
}

@compute @workgroup_size(256)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= u.count) {
        return;
    }

    var s = states[idx];

    if (u.system == 0u) {
        // Lorenz attractor (RK2 midpoint integration)
        let sigma = u.param_b;
        let rho = u.param_a;
        let beta = 8.0 / 3.0;
        let h = u.dt * 0.45;

        var p = s.xyz;
        if (h > 0.0) {
            let k1 = lorenz_deriv(p, sigma, rho, beta);
            let k2 = lorenz_deriv(p + 0.5 * h * k1, sigma, rho, beta);
            p += h * k2;
        }

        // Guard against divergence under extreme parameter edits
        if (length(p) > 250.0) {
            let a = f32(idx) * 0.6180339;
            p = vec3<f32>(cos(a) * 6.0, sin(a) * 6.0, 24.0);
        }

        s = vec4<f32>(p, s.w);
        states[idx] = s;

        let speed = clamp(length(lorenz_deriv(p, sigma, rho, beta)) / 90.0, 0.0, 1.0);
        plot_points[idx] = PlotPoint(p.x, p.z, speed, 1.0);
        return;
    }

    if (u.system == 1u) {
        // Driven Duffing oscillator phase space (x, dx/dt)
        let gamma = u.param_a * 0.025; // map slider ~[0..45] -> [0..1.1]
        let delta = clamp(u.param_b * 0.03, 0.02, 0.9);
        let h = u.dt * 1.4;
        var p = s.xy;
        if (h > 0.0) {
            let k1 = duffing_deriv(p, u.time, gamma, delta);
            let k2 = duffing_deriv(p + 0.5 * h * k1, u.time + 0.5 * h, gamma, delta);
            p += h * k2;
        }
        if (length(p) > 12.0) {
            p = clamp(p, vec2<f32>(-3.0), vec2<f32>(3.0));
        }
        s = vec4<f32>(p, s.z, s.w);
        states[idx] = s;

        let energy = clamp((0.5 * p.y * p.y + 0.25 * p.x * p.x * p.x * p.x - 0.5 * p.x * p.x + 0.35) / 2.2, 0.0, 1.0);
        plot_points[idx] = PlotPoint(p.x, p.y, energy, 1.0);
        return;
    }

    // System 2: Van der Pol oscillator phase space (x, dx/dt)
    let mu = clamp(u.param_a * 0.12, 0.05, 5.5);
    let h = u.dt * 0.85;
    var p = s.xy;
    if (h > 0.0) {
        let k1 = vdp_deriv(p, mu);
        let k2 = vdp_deriv(p + 0.5 * h * k1, mu);
        p += h * k2;
    }
    if (length(p) > 20.0) {
        p = normalize(p) * 3.0;
    }
    s = vec4<f32>(p, s.z, s.w);
    states[idx] = s;

    let speed = clamp(length(vdp_deriv(p, mu)) / 10.0, 0.0, 1.0);
    plot_points[idx] = PlotPoint(p.x, p.y, speed, 1.0);
}

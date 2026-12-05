struct DpcUniforms {
    t_range: vec2<f32>,      // t_min_ms, t_max_ms
    playhead_t: f32,         // current playhead time in ms
    split_x: f32,            // normalized split between left schematic and right timeline
    pad_top: f32,
    pad_bottom: f32,
    pad_right: f32,
    aspect: f32,
    lane_count: u32,
    pulse_count: u32,
    hover_lane: i32,         // -1 if none
    _pad: u32,
}

struct GpuPulse {
    t_start: f32,
    t_end: f32,
    lane: f32,
    kind: f32, // 0=InputPsp, 1=Plateau, 2=SomaSpike, 3=Inhibition
    color: vec4<f32>,
}

struct GpuLane {
    color: vec4<f32>,
    node_pos: vec2<f32>, // (x_in_left_pane, y_in_stage_uv)
    active_now: f32,     // 0=off, 0.5=primed/gated, 1.0=active, -1.0=inhibited
    lane_kind: f32,      // 0=input, 1=dendrite segment, 2=soma
}

@group(0) @binding(0) var<uniform> u: DpcUniforms;
@group(1) @binding(0) var<storage, read> pulses: array<GpuPulse>;
@group(1) @binding(1) var<storage, read> lanes: array<GpuLane>;

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: FullscreenVsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let bg_left = vec3<f32>(0.055, 0.075, 0.115);
    let bg_right = vec3<f32>(0.042, 0.058, 0.090);

    let timeline_left = u.split_x + 0.014;
    let timeline_right = 1.0 - u.pad_right;
    let y_top = 1.0 - u.pad_top;
    let y_bot = u.pad_bottom;
    let plot_h = max(y_top - y_bot, 0.01);
    let n_lanes = max(f32(u.lane_count), 1.0);
    let lane_h = plot_h / n_lanes;

    // -----------------------------------------------------------------------
    // Left pane: Live Dendritic Arbor / TickTockTokens Compartment Schematic
    // -----------------------------------------------------------------------
    if (uv.x < u.split_x) {
        var col = bg_left;

        // Crisp vertical divider line
        let d_div = abs(uv.x - u.split_x);
        if (d_div < 0.002) {
            col = mix(col, vec3<f32>(0.28, 0.36, 0.48), 0.8);
        }

        // Aspect-corrected coordinates for crisp SDF circles & rounded capsules
        let p_asp = vec2<f32>(uv.x * u.aspect, uv.y);

        for (var i = 0u; i < u.lane_count; i++) {
            let ln = lanes[i];
            let center = vec2<f32>(ln.node_pos.x * u.split_x * u.aspect, ln.node_pos.y);
            let p = p_asp - center;
            let act = ln.active_now;
            let base_c = ln.color.rgb;

            var d = 1.0;
            if (ln.lane_kind < 0.5) {
                // Input terminal pill
                d = sd_rounded_box(p, vec2<f32>(0.052, min(lane_h * 0.30, 0.032)), 0.012);
            } else if (ln.lane_kind < 1.5) {
                // Dendritic segment rounded bar
                d = sd_rounded_box(p, vec2<f32>(0.092, min(lane_h * 0.34, 0.038)), 0.014);
            } else {
                // Soma circle
                let r = min(lane_h * 0.42, 0.048);
                d = length(p) - r;
            }

            // Soft outer glow when active or inhibited
            if (act > 0.75) {
                let glow = exp(-max(d, 0.0) * 34.0) * 0.65;
                col += base_c * glow;
            } else if (act < -0.5) {
                let glow = exp(-max(d, 0.0) * 34.0) * 0.65;
                col += vec3<f32>(0.96, 0.22, 0.34) * glow;
            } else if (act > 0.25) {
                // Gated / primed halo
                let halo = exp(-max(d, 0.0) * 42.0) * 0.30;
                col += base_c * halo;
            }

            let fill_mask = 1.0 - smoothstep(-0.0025, 0.0025, d);
            let border_mask = 1.0 - smoothstep(0.0, 0.0045, abs(d));

            let fill_col = select(
                select(
                    mix(vec3<f32>(0.10, 0.14, 0.20), base_c, 0.22),
                    mix(vec3<f32>(0.14, 0.19, 0.28), base_c, 0.45),
                    act > 0.25
                ),
                mix(base_c, vec3<f32>(1.0), 0.18),
                act > 0.75
            );
            let final_fill = select(fill_col, vec3<f32>(0.65, 0.12, 0.22), act < -0.5);
            let border_col = select(
                mix(base_c, vec3<f32>(0.75, 0.82, 0.92), 0.25),
                vec3<f32>(1.0, 0.97, 0.92),
                act > 0.75
            );

            // Highlight hovered input node
            let hover_boost = select(0.0, 0.22, i32(i) == u.hover_lane);
            col = mix(col, final_fill + vec3<f32>(hover_boost), fill_mask);
            col = mix(col, border_col, border_mask * 0.9);
        }

        return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }

    // -----------------------------------------------------------------------
    // Right pane: Synchronized Multi-Lane Spike / PSP / Plateau Timeline
    // -----------------------------------------------------------------------
    var col = bg_right;

    let in_plot_y = uv.y >= y_bot && uv.y <= y_top;
    let in_plot_x = uv.x >= timeline_left && uv.x <= timeline_right;

    if (in_plot_y && in_plot_x) {
        // Compute lane index (0 at top, lane_count-1 at bottom)
        let y_from_top = (y_top - uv.y) / plot_h;
        let lane_f = y_from_top * n_lanes;
        let lane_idx = clamp(i32(floor(lane_f)), 0, i32(u.lane_count) - 1);
        let lane_local_y = fract(lane_f) - 0.5; // [-0.5, 0.5] within lane

        // Subtle alternating lane banding & hover highlight
        if ((lane_idx & 1) == 1) {
            col += vec3<f32>(0.015, 0.020, 0.032);
        }
        if (lane_idx == u.hover_lane) {
            col += vec3<f32>(0.045, 0.065, 0.105);
        }

        // Thin horizontal baseline per lane
        let baseline = 1.0 - smoothstep(0.0, 0.022, abs(lane_local_y + 0.34));
        col = mix(col, vec3<f32>(0.18, 0.23, 0.32), baseline * 0.45);

        // Current pixel time in ms
        let t_norm = (uv.x - timeline_left) / max(timeline_right - timeline_left, 1e-4);
        let t_ms = mix(u.t_range.x, u.t_range.y, t_norm);
        let t_span = max(u.t_range.y - u.t_range.x, 1.0);
        let px_ms = t_span / 620.0; // approximate ms width of ~1.2 screen pixels

        // Render all pulses belonging to this lane
        for (var p_i = 0u; p_i < u.pulse_count; p_i++) {
            let p = pulses[p_i];
            if (i32(round(p.lane)) != lane_idx) {
                continue;
            }
            if (t_ms < p.t_start - px_ms * 4.0 || t_ms > p.t_end + px_ms * 4.0) {
                continue;
            }

            if (p.kind < 0.5) {
                // Input spike + rectangular PSP window
                let in_psp = smoothstep(p.t_start - px_ms, p.t_start + px_ms * 0.5, t_ms)
                    * (1.0 - smoothstep(p.t_end - px_ms * 0.5, p.t_end + px_ms, t_ms));
                let psp_y = 1.0 - smoothstep(0.24, 0.28, abs(lane_local_y));
                col = mix(col, p.color.rgb * 0.85, in_psp * psp_y * 0.48);

                // Crisp bright vertical spike tick at t_start
                let spike_x = 1.0 - smoothstep(0.0, px_ms * 1.45, abs(t_ms - p.t_start));
                let spike_y = 1.0 - smoothstep(0.32, 0.36, abs(lane_local_y));
                col = mix(col, mix(p.color.rgb, vec3<f32>(1.0), 0.35), spike_x * spike_y * 0.96);
            } else if (p.kind < 1.5) {
                // Dendritic plateau potential: bold rounded rectangle with subtle top highlight
                let in_x = smoothstep(p.t_start - px_ms, p.t_start + px_ms * 0.6, t_ms)
                    * (1.0 - smoothstep(p.t_end - px_ms * 0.6, p.t_end + px_ms, t_ms));
                let in_y = 1.0 - smoothstep(0.31, 0.35, abs(lane_local_y));
                let mask = in_x * in_y;
                let bevel = 0.85 + 0.25 * clamp(-lane_local_y * 2.2, -0.5, 0.6);
                let edge = smoothstep(0.24, 0.32, abs(lane_local_y));
                let pcol = mix(p.color.rgb * bevel, vec3<f32>(1.0), edge * 0.18);
                col = mix(col, pcol, mask * 0.92);
            } else if (p.kind < 2.5) {
                // Somatic output spike: bright glowing beam
                let in_x = smoothstep(p.t_start - px_ms * 1.2, p.t_start + px_ms * 0.5, t_ms)
                    * (1.0 - smoothstep(p.t_end - px_ms * 0.5, p.t_end + px_ms * 1.2, t_ms));
                let in_y = 1.0 - smoothstep(0.35, 0.39, abs(lane_local_y));
                let glow = exp(-abs(t_ms - p.t_start) / max(px_ms * 5.0, 0.5)) * 0.45 * in_y;
                col += p.color.rgb * glow;
                col = mix(col, mix(p.color.rgb, vec3<f32>(1.0), 0.30), in_x * in_y);
            } else {
                // Inhibitory veto pulse (crimson hatched/translucent band)
                let in_x = smoothstep(p.t_start - px_ms, p.t_start + px_ms * 0.5, t_ms)
                    * (1.0 - smoothstep(p.t_end - px_ms * 0.5, p.t_end + px_ms, t_ms));
                let in_y = 1.0 - smoothstep(0.34, 0.38, abs(lane_local_y));
                let stripe = 0.55 + 0.45 * sin((t_ms * 1.1 + lane_local_y * 12.0));
                col = mix(col, p.color.rgb, in_x * in_y * 0.50 * stripe);
            }
        }

        // Live playhead cursor line
        let play_d = abs(t_ms - u.playhead_t);
        let play_line = 1.0 - smoothstep(0.0, px_ms * 1.35, play_d);
        let play_glow = exp(-play_d / max(px_ms * 7.0, 0.8)) * 0.25;
        col += vec3<f32>(0.55, 0.80, 1.0) * play_glow;
        col = mix(col, vec3<f32>(0.90, 0.96, 1.0), play_line * 0.9);
    }

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

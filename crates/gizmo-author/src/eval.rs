//! Keyframe evaluation using `gizmo_core::Keyframes` and exact SVG attribute formatting
//! matching `web/gizmo-host.js::formatSvgAttr`.

use std::collections::BTreeMap;

use gizmo_keyframes::{Frame, Keyframes, State, Value};
use serde_json::{Map, Value as JsonValue};

/// Format a [`Value`] into the exact SVG attribute string produced by `web/gizmo-host.js`.
pub fn format_svg_attr(attr: &str, value: &Value, template: Option<&str>) -> String {
    match value {
        Value::Scalar(x) => {
            if let Some(tpl) = template {
                tpl.replace("{}", &format!("{}", x.round() as i64))
            } else {
                format_num(*x)
            }
        }
        Value::Color([r, g, b, a]) => {
            let ri = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            let gi = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            let bi = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
            if *a >= 0.999 {
                format!("rgb({ri},{gi},{bi})")
            } else {
                format!("rgba({ri},{gi},{bi},{a:.3})")
            }
        }
        Value::Transform2D {
            tx,
            ty,
            rot,
            sx,
            sy,
            px,
            py,
        } => {
            let mut parts = Vec::new();
            if tx.abs() > 1e-4 || ty.abs() > 1e-4 {
                parts.push(format!("translate({:.2},{:.2})", tx, ty));
            }
            if rot.abs() > 1e-4 {
                if px.abs() > 1e-4 || py.abs() > 1e-4 {
                    parts.push(format!("rotate({:.2},{:.2},{:.2})", rot, px, py));
                } else {
                    parts.push(format!("rotate({:.2})", rot));
                }
            }
            if (*sx - 1.0).abs() > 1e-4 || (*sy - 1.0).abs() > 1e-4 {
                parts.push(format!("scale({:.4},{:.4})", sx, sy));
            }
            let _ = attr;
            parts.join(" ")
        }
        Value::Vec2([x, y]) => format!("{},{}", format_num(*x), format_num(*y)),
        Value::Coords(v) => v
            .iter()
            .map(|c| format_num(*c))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn format_num(x: f32) -> String {
    if (x - x.round()).abs() < 1e-4 {
        format!("{}", x.round() as i64)
    } else {
        let s = format!("{x:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Parse a CLI `--set` specification: `key=coord` or `key=coord@weight`.
pub fn parse_set_arg(spec: &str, state: &mut State) -> Result<(), String> {
    let (key, rhs) = spec
        .split_once('=')
        .ok_or_else(|| format!("Expected `key=coord[@weight]`, got `{spec}`"))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("Empty key name in `{spec}`"));
    }
    if let Some((c_str, w_str)) = rhs.split_once('@') {
        let coord: f32 = c_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid coord `{c_str}` in `{spec}`"))?;
        let weight: f32 = w_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid weight `{w_str}` in `{spec}`"))?;
        state.set_weighted(key, coord, weight);
    } else {
        let coord: f32 = rhs
            .trim()
            .parse()
            .map_err(|_| format!("Invalid coord `{rhs}` in `{spec}`"))?;
        state.set(key, coord);
    }
    Ok(())
}

/// Parse a CLI `--between` specification: `key:from:to:t[@weight]`.
pub fn parse_between_arg(spec: &str, state: &mut State) -> Result<(), String> {
    let (main, weight) = if let Some((m, w_str)) = spec.split_once('@') {
        let w: f32 = w_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid weight `{w_str}` in `{spec}`"))?;
        (m, w)
    } else {
        (spec, 1.0)
    };
    let parts: Vec<&str> = main.split(':').collect();
    if parts.len() != 4 {
        return Err(format!("Expected `key:from:to:t[@weight]`, got `{spec}`"));
    }
    let t: f32 = parts[3]
        .trim()
        .parse()
        .map_err(|_| format!("Invalid t `{}` in `{spec}`", parts[3]))?;
    state.between_weighted(parts[0].trim(), parts[1].trim(), parts[2].trim(), t, weight);
    Ok(())
}

/// Evaluate [`Keyframes`] against `state` and return both the typed [`Frame`] and a JSON object
/// containing `values` (raw Rust values) and `svg_attrs` (formatted SVG strings).
pub fn evaluate_to_json(kf: &Keyframes, state: &State) -> (Frame, JsonValue) {
    let mut frame = kf.base.clone();
    kf.eval_into(state, &mut frame);

    let mut raw_values = Map::new();
    let mut svg_attrs = Map::new();
    for (param, val) in frame.iter() {
        raw_values.insert(param.to_string(), val.to_json());
        let attr = param.rsplit_once('.').map(|(_, a)| a).unwrap_or(param);
        let tpl = kf.format.get(param).map(String::as_str);
        svg_attrs.insert(
            param.to_string(),
            JsonValue::String(format_svg_attr(attr, val, tpl)),
        );
    }

    let report = serde_json::json!({
        "values": JsonValue::Object(raw_values),
        "svg_attrs": JsonValue::Object(svg_attrs),
        "format": kf.format,
    });
    (frame, report)
}

/// Build a [`State`] from a JSON object mapping `{ "key": number | { "coord": number, "weight": number } }`.
pub fn state_from_json(map: &BTreeMap<String, JsonValue>) -> Result<State, String> {
    let mut state = State::new();
    for (key, v) in map {
        if let Some(c) = v.as_f64() {
            state.set(key.as_str(), c as f32);
        } else if let Some(obj) = v.as_object() {
            let weight = obj.get("weight").and_then(|w| w.as_f64()).unwrap_or(1.0) as f32;
            if let Some(coord) = obj.get("coord").and_then(|c| c.as_f64()) {
                state.set_weighted(key.as_str(), coord as f32, weight);
            } else if let (Some(from), Some(to), Some(t)) = (
                obj.get("from").and_then(|s| s.as_str()),
                obj.get("to").and_then(|s| s.as_str()),
                obj.get("t").and_then(|n| n.as_f64()),
            ) {
                state.between_weighted(key.as_str(), from, to, t as f32, weight);
            } else {
                return Err(format!("Invalid state entry for key `{key}`: {v}"));
            }
        } else {
            return Err(format!("Unsupported state value for key `{key}`: {v}"));
        }
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_dpc_neuron_keyframes_and_formats_svg_attrs() {
        let json = include_str!("../../../web/assets/dpc-neuron.keyframes.json");
        let kf = Keyframes::from_json(json).unwrap();
        let mut st = State::new();
        parse_set_arg("seg_a=1.0", &mut st).unwrap();
        let (_frame, out) = evaluate_to_json(&kf, &st);
        assert_eq!(out["svg_attrs"]["seg-a-glow.opacity"], "0.72");
        assert_eq!(out["svg_attrs"]["seg-a-body.fill"], "rgb(38,162,105)");
    }
}

//! The drawing of a state machine (`player/fsm@1`) as a graph: layered from the initial state
//! (breadth first), one row per layer. Edges: solid = button action, dashed = `after` (timed),
//! dotted = `always` (eventless); `[guard]` appended to labels; self-loops for transitions that
//! stay. One drawing for the editor and for pages (`package_draw(id, "graph", machine)`).
//!
//! It reads the machine's JSON as it is, so a machine being edited (a missing target, a state
//! without transitions) still draws. Each state is a `<g class="fsm-node" data-state="<id>">`,
//! which the editor picks and highlights; classes (`fsm-edge action|after|always|broken`,
//! `fsm-edge-label`, `fsm-node initial|unreachable`, `fsm-node-label`, `fsm-node-id`) style it.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write;

use serde_json::Value;

const NODE_W: f64 = 112.0;
const NODE_H: f64 = 34.0;
const ROW_H: f64 = 92.0;
const COL_W: f64 = 138.0;
const PAD: f64 = 26.0;
/// Room for self-loops above the first row.
const TOP: f64 = 52.0;

#[derive(Clone, Copy)]
struct Pt {
    x: f64,
    y: f64,
}

struct Edge {
    to: String,
    kind: &'static str,
    label: String,
}

/// A guard as text: `armed`, `n >= 3`, `!(a || b)`.
pub fn format_guard(g: &Value) -> String {
    format_guard_in(g, false)
}

fn format_guard_in(g: &Value, nested: bool) -> String {
    let list = |xs: &Vec<Value>, sep: &str| {
        let s: Vec<String> = xs.iter().map(|x| format_guard_in(x, true)).collect();
        let s = s.join(sep);
        if nested && xs.len() > 1 {
            format!("({s})")
        } else {
            s
        }
    };
    if let Some(xs) = g.get("all").and_then(Value::as_array) {
        return list(xs, " && ");
    }
    if let Some(xs) = g.get("any").and_then(Value::as_array) {
        return list(xs, " || ");
    }
    if let Some(n) = g.get("not") {
        let plain = n.get("var").is_some()
            && n.get("op").is_none()
            && !n.get("value").is_some_and(Value::is_string);
        return if plain {
            format!("!{}", format_guard_in(n, true))
        } else {
            format!("!({})", format_guard_in(n, false))
        };
    }
    let var = g.get("var").and_then(Value::as_str).unwrap_or("");
    let op = g.get("op").and_then(Value::as_str).unwrap_or("!=");
    let rhs = g.get("value").cloned().unwrap_or(Value::from(0));
    if op == "!=" && rhs.as_f64() == Some(0.0) {
        return var.to_string();
    }
    let rhs = match &rhs {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    format!("{var} {op} {rhs}")
}

/// A list of transitions, or one written alone.
fn each(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(xs) => xs.iter().collect(),
        Value::Null => Vec::new(),
        v => vec![v],
    }
}

fn edges(id: &str, st: &Value) -> Vec<Edge> {
    let guard = |t: &Value| {
        t.get("guard")
            .map(|g| format!(" [{}]", format_guard(g)))
            .unwrap_or_default()
    };
    let to = |t: &Value| {
        t.get("to")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string()
    };
    let mut out = Vec::new();
    if let Some(trs) = st.get("transitions").and_then(Value::as_object) {
        for (action, spec) in trs {
            for t in each(spec) {
                let label = t.get("label").and_then(Value::as_str).unwrap_or(action);
                out.push(Edge {
                    to: to(t),
                    kind: "action",
                    label: format!("{label}{}", guard(t)),
                });
            }
        }
    }
    for t in each(st.get("after").unwrap_or(&Value::Null)) {
        let delay = t.get("delay_s").and_then(Value::as_f64).unwrap_or(0.0);
        out.push(Edge {
            to: to(t),
            kind: "after",
            label: format!("⏱ {}s{}", num(delay), guard(t)),
        });
    }
    for t in each(st.get("always").unwrap_or(&Value::Null)) {
        let label = t
            .get("guard")
            .map(format_guard)
            .unwrap_or_else(|| "always".into());
        out.push(Edge {
            to: to(t),
            kind: "always",
            label,
        });
    }
    out
}

/// Breadth-first layers from the initial state; unreachable states go in a last layer.
fn layers<'a>(
    states: &'a serde_json::Map<String, Value>,
    initial: &str,
) -> (Vec<Vec<&'a str>>, HashSet<&'a str>) {
    let mut rows: Vec<Vec<&str>> = Vec::new();
    let mut layer_of: HashMap<&str, usize> = HashMap::new();
    let start = states
        .get_key_value(initial)
        .map(|(k, _)| k.as_str())
        .or_else(|| states.keys().next().map(String::as_str));
    if let Some(start) = start {
        layer_of.insert(start, 0);
        let mut queue = VecDeque::from([start]);
        while let Some(id) = queue.pop_front() {
            let l = layer_of[id];
            if rows.len() <= l {
                rows.resize(l + 1, Vec::new());
            }
            rows[l].push(id);
            for e in edges(id, &states[id]) {
                if let Some((k, _)) = states.get_key_value(&e.to)
                    && !layer_of.contains_key(k.as_str())
                {
                    layer_of.insert(k, l + 1);
                    queue.push_back(k);
                }
            }
        }
    }
    let lost: Vec<&str> = states
        .keys()
        .map(String::as_str)
        .filter(|id| !layer_of.contains_key(id))
        .collect();
    let unreachable = lost.iter().copied().collect();
    if !lost.is_empty() {
        rows.push(lost);
    }
    (rows, unreachable)
}

/// Where the ray from the node centre towards `t` leaves the node box.
fn box_exit(c: Pt, t: Pt) -> Pt {
    let (dx, dy) = (t.x - c.x, t.y - c.y);
    if dx == 0.0 && dy == 0.0 {
        return c;
    }
    let sx = if dx != 0.0 {
        NODE_W / 2.0 / dx.abs()
    } else {
        f64::INFINITY
    };
    let sy = if dy != 0.0 {
        NODE_H / 2.0 / dy.abs()
    } else {
        f64::INFINITY
    };
    let s = sx.min(sy);
    Pt {
        x: c.x + dx * s,
        y: c.y + dy * s,
    }
}

/// A coordinate, short.
fn num(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    }
}

/// The machine `cfg` (a `player/fsm@1` value) drawn as an SVG document.
pub fn graph_svg(cfg: &Value) -> String {
    let empty = serde_json::Map::new();
    let states = cfg
        .get("states")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let initial = cfg.get("initial").and_then(Value::as_str).unwrap_or("");
    let (rows, unreachable) = layers(states, initial);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1) as f64;
    // Side margins for back edges.
    let width = (cols * COL_W).max(2.0 * COL_W) + 2.0 * PAD + 120.0;
    let height = TOP + (rows.len().max(1) - 1) as f64 * ROW_H + NODE_H / 2.0 + PAD;
    let mut pos: BTreeMap<&str, Pt> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    for (ri, row) in rows.iter().enumerate() {
        let span = row.len() as f64 * COL_W;
        for (ci, id) in row.iter().enumerate() {
            pos.insert(
                id,
                Pt {
                    x: (width - span) / 2.0 + COL_W * (ci as f64 + 0.5),
                    y: TOP + ri as f64 * ROW_H,
                },
            );
            order.push(id);
        }
    }

    let mut edge_layer = String::new();
    let mut label_layer = String::new();
    // One arrow per transition; parallel ones (same from → to) fan out.
    let mut back_idx: HashMap<&str, usize> = HashMap::new();
    for (from, st) in states {
        let a = pos[from.as_str()];
        let mut pair_idx: HashMap<Option<String>, usize> = HashMap::new();
        let mut loop_idx = 0;
        for e in edges(from, st) {
            let to = states.get_key_value(&e.to).map(|(k, _)| k.as_str());
            let k = {
                let c = pair_idx.entry(to.map(str::to_string)).or_insert(0);
                *c += 1;
                *c - 1
            };
            let (d, lx, ly);
            match to {
                None => {
                    // Target missing: a short stub.
                    d = format!("M{},{} l18,0", num(a.x + NODE_W / 2.0), num(a.y));
                    lx = a.x + NODE_W / 2.0 + 22.0;
                    ly = a.y - 4.0;
                }
                Some(t) if t == from => {
                    // Self-loop over the top of the node.
                    let k = loop_idx as f64;
                    loop_idx += 1;
                    let x0 = a.x - 22.0 + k * 14.0;
                    let y0 = a.y - NODE_H / 2.0;
                    let h = 26.0 + k * 6.0;
                    d = format!(
                        "M{},{} C{},{} {},{} {},{}",
                        num(x0),
                        num(y0),
                        num(x0 - 14.0),
                        num(y0 - h),
                        num(x0 + 30.0),
                        num(y0 - h),
                        num(x0 + 16.0),
                        num(y0)
                    );
                    lx = x0 + 8.0;
                    ly = y0 - h + 2.0;
                }
                Some(t) => {
                    let b = pos[t];
                    let span = ((a.y - b.y) / ROW_H).round();
                    if span > 0.0 {
                        // Back edge (to an earlier row): a nested arc out of whichever side the
                        // two states lean towards, so it does not cross the states in between.
                        let n = {
                            let c = back_idx.entry(t).or_insert(0);
                            *c += 1;
                            (*c - 1) as f64
                        };
                        let side = if (a.x + b.x) / 2.0 < width / 2.0 - 1.0 {
                            -1.0
                        } else {
                            1.0
                        };
                        let p0 = Pt {
                            x: a.x + side * NODE_W / 2.0,
                            y: a.y + 4.0,
                        };
                        let p1 = Pt {
                            x: b.x + side * NODE_W / 2.0,
                            y: b.y + 4.0 + n * 4.0,
                        };
                        let edge = if side < 0.0 {
                            a.x.min(b.x)
                        } else {
                            a.x.max(b.x)
                        };
                        let cx = edge + side * (NODE_W / 2.0 + 26.0 + 18.0 * span + 10.0 * n);
                        d = format!(
                            "M{},{} C{},{} {},{} {},{}",
                            num(p0.x),
                            num(p0.y),
                            num(cx),
                            num(p0.y),
                            num(cx),
                            num(p1.y),
                            num(p1.x),
                            num(p1.y)
                        );
                        lx = 0.125 * p0.x + 0.75 * cx + 0.125 * p1.x;
                        ly = (p0.y + p1.y) / 2.0;
                    } else {
                        // Bend left of the travel direction so A→B and B→A separate; each
                        // further transition between the same two states bends wider.
                        let (dx, dy) = (b.x - a.x, b.y - a.y);
                        let len = dx.hypot(dy).max(1.0);
                        let bend = 16.0
                            + k as f64 * 22.0
                            + if span < 0.0 {
                                (-span - 1.0) * 30.0
                            } else {
                                0.0
                            };
                        let c = Pt {
                            x: (a.x + b.x) / 2.0 - dy / len * bend,
                            y: (a.y + b.y) / 2.0 + dx / len * bend,
                        };
                        let p0 = box_exit(a, c);
                        let p1 = box_exit(b, c);
                        d = format!(
                            "M{},{} Q{},{} {},{}",
                            num(p0.x),
                            num(p0.y),
                            num(c.x),
                            num(c.y),
                            num(p1.x),
                            num(p1.y)
                        );
                        lx = 0.25 * p0.x + 0.5 * c.x + 0.25 * p1.x;
                        ly = 0.25 * p0.y + 0.5 * c.y + 0.25 * p1.y;
                    }
                }
            }
            let class = format!(
                "fsm-edge {}{}",
                e.kind,
                if to.is_some() { "" } else { " broken" }
            );
            let marker = if to.is_some() {
                r#" marker-end="url(#fsmArrow)""#
            } else {
                ""
            };
            let title = format!("{from} → {}: {}", to.unwrap_or("(missing state)"), e.label);
            let _ = write!(
                edge_layer,
                r#"<path d="{d}" class="{class}"{marker}><title>{}</title></path>"#,
                esc(&title)
            );
            let _ = write!(
                label_layer,
                r#"<text x="{}" y="{}" class="fsm-edge-label {}" text-anchor="middle" dominant-baseline="middle">{}<title>{}</title></text>"#,
                num(lx),
                num(ly),
                e.kind,
                esc(&clip(&e.label, 26)),
                esc(&e.label)
            );
        }
    }
    // Entry arrow into the initial state.
    if let Some(p) = pos.get(initial) {
        let _ = write!(
            edge_layer,
            r#"<path d="M{},{} L{},{}" class="fsm-edge action" marker-end="url(#fsmArrow)"/>"#,
            num(p.x - NODE_W / 2.0 - 22.0),
            num(p.y),
            num(p.x - NODE_W / 2.0),
            num(p.y)
        );
    }

    let mut nodes = String::new();
    for id in order {
        let p = pos[id];
        let st = &states[id];
        let label = st
            .get("label")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty() && *l != id);
        let mut class = String::from("fsm-node");
        if unreachable.contains(id) {
            class.push_str(" unreachable");
        }
        if id == initial {
            class.push_str(" initial");
        }
        let _ = write!(
            nodes,
            r#"<g class="{class}" data-state="{}" transform="translate({},{})"><rect width="{}" height="{}" rx="8"/>"#,
            esc(id),
            num(p.x - NODE_W / 2.0),
            num(p.y - NODE_H / 2.0),
            num(NODE_W),
            num(NODE_H)
        );
        let text = |y: f64, class: &str, s: &str| {
            format!(
                r#"<text x="{}" y="{}" text-anchor="middle" dominant-baseline="middle" class="{class}">{}</text>"#,
                num(NODE_W / 2.0),
                num(y),
                esc(s)
            )
        };
        match label {
            Some(l) => {
                nodes.push_str(&text(14.0, "fsm-node-label", &clip(l, 16)));
                nodes.push_str(&text(26.0, "fsm-node-id", &clip(id, 18)));
            }
            None => nodes.push_str(&text(NODE_H / 2.0, "fsm-node-label", &clip(id, 16))),
        }
        let note = if unreachable.contains(id) {
            " (unreachable from the initial state)"
        } else {
            ""
        };
        let _ = write!(nodes, "<title>{}{note}</title></g>", esc(id));
    }

    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" class="fsm-graph">"#,
            r#"<defs><marker id="fsmArrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">"#,
            r#"<path d="M0,0 L10,5 L0,10 z" class="fsm-arrowhead"/></marker></defs>"#,
            "<g>{e}</g><g>{l}</g><g>{n}</g></svg>"
        ),
        w = num(width),
        h = num(height),
        e = edge_layer,
        l = label_layer,
        n = nodes
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draws_states_edges_and_guards() {
        let cfg = json!({
            "initial": "idle",
            "states": {
                "idle": { "label": "Idle", "transitions": { "go": { "to": "run", "guard": { "var": "armed" } } } },
                "run": { "after": [{ "delay_s": 1.5, "to": "idle" }], "always": [{ "guard": { "var": "n", "op": ">=", "value": 3 }, "to": "gone" }] },
                "lost": {}
            }
        });
        let svg = graph_svg(&cfg);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert!(
            svg.contains(r#"data-state="idle""#) && svg.contains(r#"class="fsm-node initial""#)
        );
        assert!(svg.contains(r#"class="fsm-node unreachable" data-state="lost""#));
        assert!(svg.contains("go [armed]"));
        assert!(svg.contains("⏱ 1.5s"));
        assert!(
            svg.contains("fsm-edge always broken"),
            "a missing target is drawn as a stub"
        );
        assert!(svg.contains("n &gt;= 3"));
    }

    #[test]
    fn formats_guards_like_the_editor_writes_them() {
        assert_eq!(format_guard(&json!({ "var": "a" })), "a");
        assert_eq!(format_guard(&json!({ "not": { "var": "a" } })), "!a");
        assert_eq!(
            format_guard(
                &json!({ "all": [{ "var": "a" }, { "any": [{ "var": "b" }, { "var": "c", "op": "<", "value": "d" }] }] })
            ),
            "a && (b || c < d)"
        );
    }

    #[test]
    fn an_empty_machine_draws() {
        assert!(graph_svg(&json!({})).starts_with("<svg"));
    }
}

//! The drawing of a state machine (`player/fsm@1`) as a graph. A state sits at its `pos` (its
//! centre, set by dragging it in Studio); states without one are laid out in rows, breadth first
//! from the initial state, below the placed ones. Edges: solid = event (`on`), dashed = `after`
//! (timed), dotted = `always` (eventless); the condition (`if`) follows the label in brackets; a
//! transition from a state to itself is a loop over it. Transitions between the same two states
//! bend apart. One drawing for the editor and for pages (`package_draw(id, "graph", machine)`).
//!
//! It reads the machine's JSON as it is, so a machine being edited (a missing target, a
//! condition half made) still draws. Hooks for the editor: each state is a
//! `<g class="fsm-node" data-state="<id>" data-x data-y>` (its centre), each transition a
//! `<g class="fsm-tr" data-transition="<index>">` with a wide invisible `fsm-hit` path to click.
//! Classes (`fsm-edge action|after|always|broken`, `fsm-edge-label`,
//! `fsm-node initial|unreachable`, `fsm-node-label`, `fsm-node-id`) style it.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write;

use serde_json::Value;

use crate::efsm::Cond;

pub const NODE_W: f64 = 112.0;
pub const NODE_H: f64 = 34.0;
const ROW_H: f64 = 92.0;
const COL_W: f64 = 138.0;
const PAD: f64 = 30.0;
/// Room above the topmost state for loops.
const TOP: f64 = 46.0;

#[derive(Clone, Copy, Debug)]
struct Pt {
    x: f64,
    y: f64,
}

struct Edge<'a> {
    index: usize,
    from: &'a str,
    to: &'a str,
    kind: &'static str,
    label: String,
}

/// The machine's transitions, as drawn (anything without `from` is skipped).
fn edges(cfg: &Value) -> Vec<Edge<'_>> {
    let Some(list) = cfg.get("transitions").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (index, t) in list.iter().enumerate() {
        let s = |k: &str| t.get(k).and_then(Value::as_str);
        let Some(from) = s("from") else { continue };
        let to = s("to").unwrap_or(from);
        let cond = t
            .get("if")
            .map(|c| match serde_json::from_value::<Cond>(c.clone()) {
                Ok(c) => format!(" [{}]", c.text()),
                Err(_) => " [?]".into(),
            })
            .unwrap_or_default();
        let (kind, label) = if let Some(on) = s("on") {
            ("action", format!("{}{cond}", s("label").unwrap_or(on)))
        } else if let Some(secs) = t.get("after").and_then(Value::as_f64) {
            ("after", format!("⏱ {}s{cond}", num(secs)))
        } else if cond.is_empty() {
            ("always", "always".into())
        } else {
            ("always", cond.trim_start().to_string())
        };
        out.push(Edge {
            index,
            from,
            to,
            kind,
            label,
        });
    }
    out
}

/// Breadth-first layers from the initial state; unreachable states go in a last layer.
fn layers<'a>(
    states: &'a serde_json::Map<String, Value>,
    edges: &[Edge],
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
            for e in edges.iter().filter(|e| e.from == id) {
                if let Some((k, _)) = states.get_key_value(e.to)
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

/// Whether the quadratic curve `p0`–`c`–`p1` passes through the state box centred at `o`
/// (with a little margin).
fn curve_hits(p0: Pt, c: Pt, p1: Pt, o: Pt) -> bool {
    (1..16).any(|i| {
        let t = i as f64 / 16.0;
        let u = 1.0 - t;
        let x = u * u * p0.x + 2.0 * u * t * c.x + t * t * p1.x;
        let y = u * u * p0.y + 2.0 * u * t * c.y + t * t * p1.y;
        (x - o.x).abs() < NODE_W / 2.0 + 6.0 && (y - o.y).abs() < NODE_H / 2.0 + 6.0
    })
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

/// A state's own position, if it has one.
fn own_pos(st: &Value) -> Option<Pt> {
    let p = st.get("pos")?.as_array()?;
    Some(Pt {
        x: p.first()?.as_f64()?,
        y: p.get(1)?.as_f64()?,
    })
}

/// The machine `cfg` (a `player/fsm@1` value) drawn as an SVG document.
pub fn graph_svg(cfg: &Value) -> String {
    let empty = serde_json::Map::new();
    let states = cfg
        .get("states")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let initial = cfg.get("initial").and_then(Value::as_str).unwrap_or("");
    let edges = edges(cfg);
    let (rows, unreachable) = layers(states, &edges, initial);

    // Positions: a state's own, else its place in the rows (below any placed states).
    let placed: Vec<Pt> = states.values().filter_map(own_pos).collect();
    let (y0, x0) = if placed.is_empty() {
        (TOP + NODE_H / 2.0, PAD + 24.0 + NODE_W / 2.0)
    } else {
        (
            placed.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) + ROW_H,
            placed.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
        )
    };
    let mut pos: BTreeMap<&str, Pt> = BTreeMap::new();
    let mut auto_row = 0;
    for row in &rows {
        let free: Vec<&str> = row
            .iter()
            .copied()
            .filter(|id| own_pos(&states[*id]).is_none())
            .collect();
        for (ci, id) in free.iter().enumerate() {
            pos.insert(
                id,
                Pt {
                    x: x0 + COL_W * ci as f64,
                    y: y0 + ROW_H * auto_row as f64,
                },
            );
        }
        if !free.is_empty() {
            auto_row += 1;
        }
    }
    for (id, st) in states {
        if let Some(p) = own_pos(st) {
            pos.insert(id, p);
        }
    }

    // The drawing's extent: every state, with room for loops, labels and the entry arrow.
    let mut ext: Option<(f64, f64, f64, f64)> = None;
    for p in pos.values() {
        let b = (
            p.x - NODE_W / 2.0,
            p.y - NODE_H / 2.0,
            p.x + NODE_W / 2.0,
            p.y + NODE_H / 2.0,
        );
        ext = Some(match ext {
            None => b,
            Some(e) => (e.0.min(b.0), e.1.min(b.1), e.2.max(b.2), e.3.max(b.3)),
        });
    }
    let (minx, miny, maxx, maxy) = ext.unwrap_or((0.0, 0.0, 2.0 * COL_W, NODE_H));
    let (vx, vy) = (minx - PAD - 24.0, miny - TOP);
    let (vw, vh) = (maxx - minx + 2.0 * PAD + 48.0, maxy - miny + TOP + PAD);

    // Transitions between two states bend apart once there is more than one between them.
    let mut pair_total: HashMap<(&str, &str), usize> = HashMap::new();
    for e in &edges {
        if e.from != e.to {
            let k = if e.from < e.to {
                (e.from, e.to)
            } else {
                (e.to, e.from)
            };
            *pair_total.entry(k).or_insert(0) += 1;
        }
    }
    let mut dir_seen: HashMap<(&str, &str), usize> = HashMap::new();
    let mut loop_seen: HashMap<&str, usize> = HashMap::new();

    let mut edge_layer = String::new();
    for e in &edges {
        let Some(&a) = pos.get(e.from) else { continue };
        let target = pos.get(e.to).copied();
        let (d, lx, ly);
        let mut anchor = "middle";
        match target {
            None => {
                // Target missing: a short stub.
                d = format!("M{},{} l18,0", num(a.x + NODE_W / 2.0), num(a.y));
                lx = a.x + NODE_W / 2.0 + 22.0;
                ly = a.y - 9.0;
                anchor = "start";
            }
            Some(_) if e.to == e.from => {
                // A loop over the top of the state; further ones nest wider.
                let k = {
                    let c = loop_seen.entry(e.from).or_insert(0);
                    *c += 1;
                    (*c - 1) as f64
                };
                let x0 = a.x - 16.0 - k * 8.0;
                let x1 = a.x + 16.0 + k * 8.0;
                let y0 = a.y - NODE_H / 2.0;
                let h = 30.0 + k * 12.0;
                d = format!(
                    "M{},{} C{},{} {},{} {},{}",
                    num(x0),
                    num(y0),
                    num(x0 - 12.0),
                    num(y0 - h),
                    num(x1 + 12.0),
                    num(y0 - h),
                    num(x1),
                    num(y0)
                );
                lx = a.x;
                ly = y0 - h * 0.75 - 7.0;
            }
            Some(b) => {
                // Straight if it is the only transition between the two states; otherwise each
                // bends left of its direction (so A→B and B→A part), further ones wider.
                let key = if e.from < e.to {
                    (e.from, e.to)
                } else {
                    (e.to, e.from)
                };
                let k = {
                    let c = dir_seen.entry((e.from, e.to)).or_insert(0);
                    *c += 1;
                    *c - 1
                };
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let len = dx.hypot(dy).max(1.0);
                let base = if pair_total[&key] == 1 {
                    0.0
                } else {
                    20.0 + 22.0 * k as f64
                };
                // Bend further (a straight one to either side) until it misses the other states.
                let others: Vec<Pt> = pos
                    .iter()
                    .filter(|(id, _)| **id != e.from && **id != e.to)
                    .map(|(_, p)| *p)
                    .collect();
                let control = |bend: f64| Pt {
                    x: (a.x + b.x) / 2.0 - dy / len * bend,
                    y: (a.y + b.y) / 2.0 + dx / len * bend,
                };
                let tries: Vec<f64> = (0..8)
                    .flat_map(|i| {
                        let step = 36.0 * i as f64;
                        if base == 0.0 && i > 0 {
                            vec![step, -step]
                        } else {
                            vec![base + step]
                        }
                    })
                    .collect();
                let bend = tries
                    .iter()
                    .copied()
                    .find(|&bend| {
                        let c = control(bend);
                        let (p0, p1) = (box_exit(a, c), box_exit(b, c));
                        !others.iter().any(|o| curve_hits(p0, c, p1, *o))
                    })
                    .unwrap_or(base);
                let c = control(bend);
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
                let (mx, my) = (
                    0.25 * p0.x + 0.5 * c.x + 0.25 * p1.x,
                    0.25 * p0.y + 0.5 * c.y + 0.25 * p1.y,
                );
                // The label sits beside the curve: on the side it bends to, or above (right of)
                // a straight one.
                let (nx, ny) = if bend != 0.0 {
                    let s = bend.signum();
                    (-dy / len * s, dx / len * s)
                } else if dx.abs() >= dy.abs() {
                    (0.0, -1.0)
                } else {
                    (1.0, 0.0)
                };
                lx = mx + nx * 6.0;
                ly = my + ny * 8.0;
                anchor = if nx > 0.5 {
                    "start"
                } else if nx < -0.5 {
                    "end"
                } else {
                    "middle"
                };
            }
        }
        let broken = if target.is_some() { "" } else { " broken" };
        let marker = if target.is_some() {
            r#" marker-end="url(#fsmArrow)""#
        } else {
            ""
        };
        let title = format!(
            "{} → {}: {}",
            e.from,
            if target.is_some() {
                e.to
            } else {
                "(missing state)"
            },
            e.label
        );
        let _ = write!(
            edge_layer,
            concat!(
                r#"<g class="fsm-tr" data-transition="{i}"><title>{t}</title>"#,
                r#"<path d="{d}" class="fsm-hit" fill="none" stroke="transparent" stroke-width="12"/>"#,
                r#"<path d="{d}" class="fsm-edge {k}{b}"{m}/>"#,
                r#"<text x="{x}" y="{y}" class="fsm-edge-label {k}" text-anchor="{an}" dominant-baseline="middle">{l}</text></g>"#
            ),
            i = e.index,
            t = esc(&title),
            d = d,
            k = e.kind,
            b = broken,
            m = marker,
            x = num(lx),
            y = num(ly),
            an = anchor,
            l = esc(&clip(&e.label, 26)),
        );
    }
    // Entry arrow into the initial state.
    if let Some(p) = pos.get(initial) {
        let _ = write!(
            edge_layer,
            r#"<path d="M{},{} L{},{}" class="fsm-edge action fsm-entry" marker-end="url(#fsmArrow)"/>"#,
            num(p.x - NODE_W / 2.0 - 22.0),
            num(p.y),
            num(p.x - NODE_W / 2.0),
            num(p.y)
        );
    }

    let mut nodes = String::new();
    for (id, st) in states {
        let p = pos[id.as_str()];
        let label = st
            .get("label")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty() && *l != id);
        let mut class = String::from("fsm-node");
        if unreachable.contains(id.as_str()) {
            class.push_str(" unreachable");
        }
        if id == initial {
            class.push_str(" initial");
        }
        let _ = write!(
            nodes,
            r#"<g class="{class}" data-state="{}" data-x="{}" data-y="{}" transform="translate({},{})"><rect width="{}" height="{}" rx="8"/>"#,
            esc(id),
            num(p.x),
            num(p.y),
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
        let note = if unreachable.contains(id.as_str()) {
            " (unreachable from the initial state)"
        } else {
            ""
        };
        let _ = write!(nodes, "<title>{}{note}</title></g>", esc(id));
    }

    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx} {vy} {w} {h}" class="fsm-graph" style="user-select:none;-webkit-user-select:none">"#,
            r#"<defs><marker id="fsmArrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">"#,
            r#"<path d="M0,0 L10,5 L0,10 z" class="fsm-arrowhead"/></marker></defs>"#,
            "<g>{e}</g><g>{n}</g></svg>"
        ),
        vx = num(vx),
        vy = num(vy),
        w = num(vw),
        h = num(vh),
        e = edge_layer,
        n = nodes
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draws_states_transitions_and_conditions() {
        let cfg = json!({
            "initial": "idle",
            "states": { "idle": { "label": "Idle" }, "run": {}, "lost": {} },
            "transitions": [
                { "from": "idle", "to": "run", "on": "go", "if": "armed" },
                { "from": "run", "to": "idle", "after": 1.5 },
                { "from": "run", "to": "gone", "always": true, "if": { "op": ">=", "a": "n", "b": 3 } },
                { "from": "run", "to": "run", "on": "again" }
            ]
        });
        let svg = graph_svg(&cfg);
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert!(svg.contains(r#"class="fsm-node initial" data-state="idle""#));
        assert!(svg.contains(r#"class="fsm-node unreachable" data-state="lost""#));
        assert!(svg.contains(r#"data-transition="0""#) && svg.contains(r#"data-transition="3""#));
        assert!(svg.contains("go [armed]"));
        assert!(svg.contains("⏱ 1.5s"));
        assert!(
            svg.contains("fsm-edge always broken"),
            "a missing target is a stub"
        );
        assert!(svg.contains("n ≥ 3"));
    }

    #[test]
    fn a_state_sits_where_it_was_put() {
        let cfg = json!({
            "initial": "a",
            "states": { "a": { "pos": [300, 200] }, "b": {} },
            "transitions": [{ "from": "a", "to": "b", "on": "go" }]
        });
        let svg = graph_svg(&cfg);
        assert!(svg.contains(r#"data-state="a" data-x="300" data-y="200""#));
        // An unplaced state goes below the placed ones.
        assert!(
            svg.contains(r#"data-state="b" data-x="300" data-y="292""#),
            "{svg}"
        );
    }

    #[test]
    fn an_empty_machine_draws() {
        assert!(graph_svg(&json!({})).starts_with("<svg"));
    }

    #[test]
    fn a_transition_bends_around_the_states_in_its_way() {
        let cfg = json!({
            "initial": "a",
            "states": { "a": { "pos": [100, 0] }, "b": { "pos": [100, 100] }, "c": { "pos": [100, 200] } },
            "transitions": [{ "from": "c", "to": "a", "on": "back" }]
        });
        let svg = graph_svg(&cfg);
        let d = svg
            .split(
                r#"class="fsm-hit" fill="none" stroke="transparent" stroke-width="12"/><path d=""#,
            )
            .nth(1)
            .unwrap();
        let ctrl_x: f64 = d
            .split('Q')
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            (ctrl_x - 100.0).abs() > 60.0,
            "the curve still runs through b: {d}"
        );
    }
}

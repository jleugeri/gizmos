//! The player engines as gizmo packages (docs/packages.md).
//!
//! | Package | Blocks | Views |
//! |---|---|---|
//! | `keyframe-inspector` | `/views/schema` (keyed SVG), `/views/nav` (controls), `/engine` | the drawing, a slider per key |
//! | `fsm` | `/views/schema`, `/views/nav`, `/engine` (`player/fsm@1`) | the drawing, the machine's buttons and parameters |
//! | `trace-player` | `/views/schema`, `/views/nav`, `/trace` (`player/trace@1`, or adapted from `/recording`), `/import`, `/engine` | the drawing, the trace on a timeline, playback controls |

use std::collections::BTreeMap;

use gizmo_components::{ASSET, FileInput, KeyedSvg, NavBar, SvgView, timeline};
use gizmo_core::Gizmo;
use gizmo_package::{Block, Instance, Issue, Package, adaptor};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{FsmGizmo, KeyframeInspectorGizmo, TracePlayerGizmo};

/// A state machine (`fsm`'s `/engine`): states, transitions, variables. Edited in Studio's
/// state-machine editor; the engine checks it.
pub const FSM: &str = "player/fsm@1";

/// A recorded multi-channel trace (`TraceSet`, a `.trace.json`).
pub const TRACE: &str = "player/trace@1";

/// The cmos inverter drawing the demos use.
fn inverter() -> serde_json::Value {
    json!({
        "svg": include_str!("../../../web/assets/cmos-inverter.svg"),
        "keyframes": serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../web/assets/cmos-inverter.keyframes.json"
        ))
        .expect("keyframes JSON"),
    })
}

/// The packages of this crate.
pub fn packages() -> Vec<Package> {
    vec![inspector(), fsm(), trace_player()]
}

/// The inspector's settings.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, Default)]
pub struct InspectorSettings {
    /// Starting values of keys (by key name); others start at 0, within the key's range.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(title = "Starting values")]
    pub initial: BTreeMap<String, f32>,
    /// Units shown next to the sliders, by key name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(title = "Units")]
    pub units: BTreeMap<String, String>,
}

/// `keyframe-inspector`: an SVG drawing with a slider for each of its keyframe keys.
pub fn inspector() -> Package {
    Package::new(
        "keyframe-inspector",
        "Direct input",
        env!("CARGO_PKG_VERSION"),
    )
    .description(
        "A drawing with a slider for each of its animated keys: readers set the values themselves.",
    )
    .component(SvgView::new("schema").label("Drawing"))
    .component(NavBar::new("nav"))
    .block(
        Block::form::<InspectorSettings>("/engine", "Inspector")
            .default_value(serde_json::to_value(InspectorSettings::default()).unwrap()),
    )
    .with_example("robot-arm", "A robot arm", demo())
    .engine(create_inspector)
}

fn create_inspector(inst: &Instance) -> Result<Box<dyn Gizmo>, Vec<gizmo_package::Issue>> {
    let settings: InspectorSettings = match inst.get("/engine") {
        Some(_) => inst.typed("/engine")?,
        None => InspectorSettings::default(),
    };
    let drawing: KeyedSvg = inst.typed("/views/schema")?;
    let mut g = KeyframeInspectorGizmo::new();
    let cfg = json!({
        "initial": settings.initial,
        "units": settings.units,
    });
    g.load_config(&cfg.to_string())
        .map_err(|e| vec![gizmo_package::Issue::error("/engine", e)])?;
    // The engine follows the drawing's keys (the page sends it the same keyframes again).
    g.configure_view("schema", &drawing.keyframes.to_string())
        .map_err(|e| vec![gizmo_package::Issue::error("/views/schema/keyframes", e)])?;
    Ok(Box::new(g))
}

/// `fsm`: a drawing driven by a state machine (buttons, timers, conditions, variables).
pub fn fsm() -> Package {
    state_machine(Package::new(
        "fsm",
        "State machine",
        env!("CARGO_PKG_VERSION"),
    )
    .description("A drawing driven by a state machine: buttons, timers and conditions move it from picture to picture."))
    .with_example("traffic-light", "A traffic light", fsm_demo())
}

/// The parts of `fsm` on package `p`: the drawing (`/views/schema`), a nav bar, the machine
/// (`/engine`, `player/fsm@1`) and its engine. Another package adds where the drawing comes from
/// (e.g. a schematic) and a demo.
pub fn state_machine(p: Package) -> Package {
    p.component(SvgView::new("schema").label("Drawing"))
        .component(NavBar::new("nav"))
        .block(
            Block::opaque("/engine", FSM, "State machine")
                .main()
                .default_value(fsm_starter()),
        )
        .check(|inst, issues| {
            let mut g = FsmGizmo::new();
            if let Ok(drawing) = inst.typed::<KeyedSvg>("/views/schema") {
                g.set_drawing_keys(&drawing.keyframes.to_string());
            }
            if let Some(cfg) = inst.get("/engine")
                && let Err(e) = g.load_config(&cfg.to_string())
            {
                issues.push(Issue::error("/engine", e));
            }
        })
        .drawing("graph", |cfg| Ok(crate::fsm_graph::graph_svg(cfg)))
        .engine(|inst| {
            let cfg = inst
                .get("/engine")
                .ok_or_else(|| vec![Issue::error("/engine", "missing")])?;
            let drawing: KeyedSvg = inst.typed("/views/schema")?;
            let mut g = FsmGizmo::new();
            g.set_drawing_keys(&drawing.keyframes.to_string());
            g.load_config(&cfg.to_string())
                .map_err(|e| vec![Issue::error("/engine", e)])?;
            g.configure_view("schema", &drawing.keyframes.to_string())
                .map_err(|e| vec![Issue::error("/views/schema/keyframes", e)])?;
            Ok(Box::new(g) as Box<dyn Gizmo>)
        })
}

/// A new trace: one time unit, no channels yet (the preview shows an empty timeline).
fn trace_starter() -> serde_json::Value {
    json!({ "time_unit": "s", "t_min": 0.0, "t_max": 1.0, "times": [], "channels": [] })
}

/// A new machine: no states yet (the editor adds the first, where it starts).
fn fsm_starter() -> serde_json::Value {
    json!({ "states": {}, "transitions": [] })
}

/// `fsm`'s demo: a traffic light with a crosswalk button. Shows a button event (the request),
/// timed transitions (the cycle), the keys each state sets, and a memory: the crossings are
/// counted (shown in the bar and a caption), and after every third the cars get a long green
/// (a condition on the count).
fn fsm_demo() -> serde_json::Value {
    let lights = |red: f32, yellow: f32, green: f32, walk: f32| {
        json!({
            "red": { "op": "=", "value": red },
            "yellow": { "op": "=", "value": yellow },
            "green": { "op": "=", "value": green },
            "walk": { "op": "=", "value": walk }
        })
    };
    // The lamps, and what the state does to the crossings count.
    let with_crossings = |mut set: serde_json::Value, op: &str, value: f32| {
        set["crossings"] = json!({ "op": op, "value": value });
        set
    };
    json!({
        "caption": "A traffic light: press the button to cross.",
        "views": { "schema": traffic_light() },
        "engine": {
            "initial": "go",
            "transition_s": 0.2,
            "vars": {
                "crossings": { "value": 0, "label": "Crossings" }
            },
            "states": {
                "go": {
                    "label": "Cars go",
                    "caption": "Green for cars. Waiting for someone to press the button ({crossings} crossings so far).",
                    "set": lights(0.0, 0.0, 1.0, 0.0),
                    "pos": [90.0, 60.0]
                },
                "rest": {
                    "label": "Long green",
                    "caption": "Three crossings: the cars get a long green before the button works again.",
                    "set": with_crossings(lights(0.0, 0.0, 1.0, 0.0), "=", 0.0),
                    "pos": [-120.0, 120.0]
                },
                "slow": {
                    "label": "Slow down",
                    "caption": "Yellow: cars stop if they can.",
                    "set": lights(0.0, 1.0, 0.0, 0.0),
                    "pos": [290.0, 60.0]
                },
                "walk": {
                    "label": "Walk",
                    "caption": "Red for cars, walk for pedestrians.",
                    "set": with_crossings(lights(1.0, 0.0, 0.0, 1.0), "+=", 1.0),
                    "pos": [290.0, 180.0]
                },
                "ready": {
                    "label": "Get ready",
                    "caption": "Red and yellow: green is coming.",
                    "set": lights(1.0, 1.0, 0.0, 0.0),
                    "pos": [90.0, 180.0]
                }
            },
            "transitions": [
                { "from": "go", "to": "slow", "on": "request", "label": "Press to cross" },
                { "from": "slow", "to": "walk", "after": 2.0 },
                { "from": "walk", "to": "ready", "after": 4.0 },
                { "from": "ready", "to": "go", "after": 1.5, "if": { "op": "<", "a": "crossings", "b": 3 } },
                { "from": "ready", "to": "rest", "after": 1.5, "if": { "op": ">=", "a": "crossings", "b": 3 } },
                { "from": "rest", "to": "go", "after": 6.0 }
            ]
        },
    })
}

/// The traffic light: lamps `red-on`, `yellow-on`, `green-on` over dim ones, and a pedestrian
/// signal (`walk` / `wait`). Keys `red`, `yellow`, `green`, `walk` (0 off, 1 on).
fn traffic_light() -> serde_json::Value {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 260 230">
  <rect x="58" y="190" width="14" height="40" fill="#475569"/>
  <rect x="30" y="10" width="70" height="185" rx="14" fill="#1e293b"/>
  <circle cx="65" cy="50" r="21" fill="#3f1d1d"/>
  <circle cx="65" cy="102" r="21" fill="#3f3a1d"/>
  <circle cx="65" cy="154" r="21" fill="#1d3f2a"/>
  <circle id="red-on" cx="65" cy="50" r="21" fill="#ef4444" opacity="0"/>
  <circle id="yellow-on" cx="65" cy="102" r="21" fill="#facc15" opacity="0"/>
  <circle id="green-on" cx="65" cy="154" r="21" fill="#22c55e" opacity="0"/>
  <rect x="150" y="70" width="90" height="70" rx="10" fill="#1e293b"/>
  <text id="wait" x="195" y="113" text-anchor="middle" font-family="sans-serif" font-size="20" font-weight="700" fill="#ef4444">WAIT</text>
  <text id="walk" x="195" y="113" text-anchor="middle" font-family="sans-serif" font-size="20" font-weight="700" fill="#22c55e" opacity="0">WALK</text>
</svg>"##;
    let lamp = |id: &str| {
        json!([
            { "name": "off", "coord": 0, "values": { format!("{id}-on.opacity"): 0 } },
            { "name": "on", "coord": 1, "values": { format!("{id}-on.opacity"): 1 } }
        ])
    };
    json!({
        "svg": svg,
        "keyframes": {
            "base": {},
            "keys": {
                "red": lamp("red"),
                "yellow": lamp("yellow"),
                "green": lamp("green"),
                "walk": [
                    { "name": "wait", "coord": 0, "values": { "walk.opacity": 0, "wait.opacity": 1 } },
                    { "name": "walk", "coord": 1, "values": { "walk.opacity": 1, "wait.opacity": 0 } }
                ]
            }
        }
    })
}

/// How the trace player plays (`trace-player`'s `/engine`).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PlayerSettings {
    /// Playback speed (1 = the whole trace in about 8 s, or `units_per_sec`).
    #[schemars(range(min = 0.0, max = 5.0))]
    #[schemars(title = "Speed")]
    pub speed: f32,
    /// Trace time units per second at speed 1; by default the trace takes about 8 s.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(title = "Time units per second")]
    pub units_per_sec: Option<f32>,
    /// Loop, play once, or stop at each marker.
    #[schemars(title = "Playback")]
    pub mode: Mode,
    /// Drag on the timeline to scrub.
    #[schemars(title = "Scrubbing")]
    pub scrub: bool,
    /// Zoom the timeline with the wheel.
    #[schemars(title = "Zooming")]
    pub zoom: bool,
    /// Drag markers on the timeline (in the page only; not saved).
    #[schemars(title = "Movable markers")]
    pub edit_markers: bool,
    /// How channels of events or intervals look (bars, arrows, a line at 0), and what readers
    /// may drag of each (an edge, a pulse, all of it; in the page only, not saved). A trace made
    /// from them (a simulation) is made again after each drag.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(title = "Channels")]
    pub channels: Vec<crate::trace_player::ChannelOptions>,
    /// A button that plays the draggable channels in the opposite order.
    #[schemars(title = "Reverse button")]
    pub reverse: bool,
    /// Drawing key driven by each channel (channel id → key); by default, keys named like channels.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(title = "Keys of channels")]
    pub channel_keys: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Loop,
    OneShot,
    StopAtMarkers,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            speed: 1.0,
            units_per_sec: None,
            mode: Mode::Loop,
            scrub: true,
            zoom: true,
            edit_markers: false,
            channels: Vec::new(),
            reverse: false,
            channel_keys: BTreeMap::new(),
        }
    }
}

/// How a simulator's output becomes a trace (`trace-player`'s `/import`).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ImportSettings {
    /// Unit of the trace's time axis: s, ms, us, ns or ps.
    #[schemars(title = "Time unit")]
    pub time_unit: String,
    /// Samples kept per channel.
    #[schemars(range(min = 2))]
    #[schemars(title = "Samples per channel")]
    pub max_points: usize,
    /// Channels to keep (all when empty).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(title = "Channels")]
    pub signals: Vec<String>,
    /// New ids for channels (old → new).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    #[schemars(title = "Renamed channels")]
    pub renames: BTreeMap<String, String>,
    /// The time column of a CSV (by default the first).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(title = "Time column")]
    pub time_col: Option<String>,
    /// Start of the window kept, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(title = "From (s)")]
    pub t_start: Option<f64>,
    /// End of the window kept, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(title = "Until (s)")]
    pub t_end: Option<f64>,
}

impl Default for ImportSettings {
    fn default() -> Self {
        Self {
            time_unit: "s".into(),
            max_points: 2000,
            signals: Vec::new(),
            renames: BTreeMap::new(),
            time_col: None,
            t_start: None,
            t_end: None,
        }
    }
}

/// `trace-player`: a recorded trace on a timeline, driving a drawing.
pub fn trace_player() -> Package {
    Package::new("trace-player", "Trace player", env!("CARGO_PKG_VERSION"))
        .description("A recorded trace, e.g. a simulator's output, played back on a timeline and driving a drawing.")
        .component(SvgView::new("schema").label("Drawing"))
        .view(timeline("activity").labelled("Timeline"))
        .component(NavBar::new("nav"))
        .component(
            FileInput::new("/recording", "Simulator output (CSV, SPICE raw, PSF ASCII)").optional(),
        )
        .block(
            Block::form::<ImportSettings>("/import", "Reading simulator output")
                .optional()
                .settings_of("player/import@1")
                .default_value(serde_json::to_value(ImportSettings::default()).unwrap()),
        )
        .block(Block::opaque("/trace", TRACE, "Trace").main().default_value(trace_starter()))
        .adapt(
            "/trace",
            "/recording",
            adaptor("player/import@1", ASSET, TRACE, import_trace),
        )
        .block(
            Block::form::<PlayerSettings>("/engine", "Playback")
                .default_value(serde_json::to_value(PlayerSettings::default()).unwrap()),
        )
        .check(|inst, issues| {
            if inst.adapted("/trace").is_none()
                && let Err(mut e) = inst.typed::<gizmo_timeline::TraceSet>("/trace")
            {
                issues.append(&mut e);
            }
        })
        .with_example("inverter", "A CMOS inverter, recorded", trace_demo())
        .engine(|inst| {
            let trace = inst
                .get("/trace")
                .ok_or_else(|| vec![Issue::error("/trace", "missing")])?;
            let settings: PlayerSettings = match inst.get("/engine") {
                Some(_) => inst.typed("/engine")?,
                None => PlayerSettings::default(),
            };
            let mut cfg = serde_json::to_value(&settings).expect("settings serialize");
            cfg["trace"] = trace.clone();
            let drawing: KeyedSvg = inst.typed("/views/schema")?;
            let mut g = TracePlayerGizmo::new();
            g.load_config(&cfg.to_string())
                .map_err(|e| vec![Issue::error("/trace", e)])?;
            g.configure_view("schema", &drawing.keyframes.to_string())
                .map_err(|e| vec![Issue::error("/views/schema/keyframes", e)])?;
            Ok(Box::new(g) as Box<dyn Gizmo>)
        })
}

/// `/recording` (a simulator's output file) → a trace, with the options at `/import`.
fn import_trace(v: &serde_json::Value, inst: &Instance) -> Result<serde_json::Value, Vec<Issue>> {
    let r: gizmo_package::AssetRef = serde_json::from_value(v.clone())
        .map_err(|e| vec![Issue::error("/recording", e.to_string())])?;
    let bytes = inst.asset(&r).ok_or_else(|| {
        vec![Issue::error(
            "/recording/asset",
            format!("no file {}", r.asset),
        )]
    })?;
    let o: ImportSettings = match inst.get("/import") {
        Some(_) => inst.typed("/import")?,
        None => ImportSettings::default(),
    };
    let opts = gizmo_author::trace_convert::ConvertOptions {
        signals: (!o.signals.is_empty()).then_some(o.signals),
        renames: o.renames.into_iter().collect(),
        time_col: o.time_col,
        t_start: o.t_start,
        t_end: o.t_end,
        time_unit: o.time_unit,
        max_points: o.max_points.max(2),
        markers: Vec::new(),
        edge_markers: Vec::new(),
    };
    let trace = gizmo_author::trace_convert::convert_named_bytes(&r.asset, bytes, &opts)
        .map_err(|e| vec![Issue::error("/recording", e)])?;
    Ok(serde_json::to_value(trace).expect("trace serializes"))
}

fn trace_demo() -> serde_json::Value {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../web/assets/cmos-inverter.trace.json"))
            .expect("trace JSON");
    let mut engine = serde_json::to_value(PlayerSettings::default()).unwrap();
    for k in ["speed", "units_per_sec", "mode"] {
        if let Some(v) = recorded.get(k) {
            engine[k] = v.clone();
        }
    }
    json!({
        "caption": "The inverter's input and output, recorded.",
        "views": { "schema": inverter() },
        "trace": recorded["trace"],
        "engine": engine,
    })
}

/// The robot arm of gizmos' `arm2d` example (its drawing, `examples/arm2d/assets/`): keys
/// `shoulder`, `elbow` (degrees), `target_shoulder`, `target_elbow` (the ghost pose) and
/// `effort1`, `effort2` (0 to 1: how much each link glows).
fn robot_arm() -> serde_json::Value {
    // Its title says what arm2d does with it (drag the target); here, sliders set it.
    let svg = include_str!("../../../examples/arm2d/assets/arm.svg")
        .replace("2-DOF SVG ARM · DRAG TARGET", "2-DOF ROBOT ARM");
    let keyframes: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/arm2d/assets/arm.keyframes.json"
    ))
    .expect("the arm's keyframes");
    json!({ "svg": svg, "keyframes": keyframes })
}

fn demo() -> serde_json::Value {
    json!({
        "caption": "A two-joint robot arm: set its joints, the target pose (the ghost) and how hard each link works.",
        "views": { "schema": robot_arm() },
        "engine": {
            "initial": { "shoulder": 35.0, "elbow": 50.0, "target_shoulder": 60.0, "target_elbow": -20.0, "effort1": 0.4 },
            "units": { "shoulder": "°", "elbow": "°", "target_shoulder": "°", "target_elbow": "°" }
        }
    })
}

#[cfg(test)]
mod tests {
    use gizmo_package::GizmoPackage;

    #[test]
    fn the_traffic_light_cycles_after_a_request() {
        let p = super::fsm();
        let mut g = p.create(&p.demo().unwrap()).unwrap();
        let state = |g: &mut Box<dyn gizmo_core::Gizmo>| {
            let nav: serde_json::Value =
                serde_json::from_str(&g.poll_view("nav", true).unwrap()).unwrap();
            nav["state_id"].as_str().unwrap().to_string()
        };
        assert_eq!(state(&mut g), "go");
        g.step(10.0);
        assert_eq!(state(&mut g), "go", "green waits for the button");
        g.action("request");
        assert_eq!(state(&mut g), "slow");
        // As a page runs it: 50 ms frames, the views polled every frame.
        let wait = |g: &mut Box<dyn gizmo_core::Gizmo>, secs: f32| {
            for _ in 0..(secs / 0.05_f32).ceil() as usize + 1 {
                g.step(0.05);
                g.poll_view("schema", false);
                g.poll_view("nav", false);
            }
        };
        for (secs, next) in [(2.0, "walk"), (4.0, "ready"), (1.5, "go")] {
            wait(&mut g, secs);
            assert_eq!(state(&mut g), next);
        }
        // The crossings are counted; after the third, a long green (the button waits), then back.
        let cycle = |g: &mut Box<dyn gizmo_core::Gizmo>| {
            g.action("request");
            for secs in [2.0, 4.0, 1.5] {
                wait(g, secs);
            }
        };
        // (One crossing so far.)
        cycle(&mut g);
        assert_eq!(state(&mut g), "go");
        cycle(&mut g);
        assert_eq!(state(&mut g), "rest");
        g.action("request");
        assert_eq!(
            state(&mut g),
            "rest",
            "the button waits during the long green"
        );
        wait(&mut g, 6.0);
        assert_eq!(state(&mut g), "go");
    }

    #[test]
    fn a_new_trace_player_previews_its_empty_trace() {
        let p = super::trace_player();
        let mut inst = p.demo().unwrap();
        inst.set("/trace", super::trace_starter()).unwrap();
        let issues = p.validate(&inst);
        assert!(issues.iter().all(|i| !i.is_error()), "{issues:?}");
        let mut g = p.create(&inst).unwrap();
        assert!(g.poll_view("schema", true).is_some());
    }

    #[test]
    fn fsm_and_trace_player_demos_run() {
        for p in [super::fsm(), super::trace_player()] {
            let inst = p.demo().unwrap();
            let issues = p.validate(&inst);
            assert!(
                issues.iter().all(|i| !i.is_error()),
                "{}: {issues:?}",
                p.manifest().id
            );
            let files = p.generate(&inst).unwrap().files;
            assert!(files.contains_key("views/nav/controls.json"));
            let mut g = p.create(&inst).unwrap();
            assert!(g.poll_view("schema", true).is_some());
        }
        let p = super::fsm();
        let mut inst = p.demo().unwrap();
        inst.set("/engine/initial", serde_json::json!("nowhere"))
            .unwrap();
        assert!(
            p.validate(&inst)
                .iter()
                .any(|i| i.is_error() && i.at == "/engine")
        );
    }

    #[test]
    fn a_trace_generated_live_is_remade_after_a_drag_also_in_the_page() {
        use gizmo_package::{Block, Instance, live_adaptor};
        use serde_json::{Value, json};
        // A toy simulation: input `a`'s events in; `out` fires 5 after the last.
        let sim = |inputs: &Value, _: &Instance| -> Result<Value, Vec<gizmo_package::Issue>> {
            let a: Vec<f32> = serde_json::from_value(inputs["a"].clone()).unwrap();
            let last = a.iter().copied().fold(0.0, f32::max);
            Ok(json!({
                "time_unit": "ms", "t_min": 0.0, "t_max": 100.0, "times": [0.0, 100.0],
                "channels": [
                    { "id": "a", "label": "A", "kind": "events", "events": a },
                    { "id": "out", "label": "Out", "kind": "events", "events": [last + 5.0] }
                ]
            }))
        };
        let back = |_: &Value,
                    edited: &Value,
                    _: &std::collections::BTreeMap<String, f32>|
         -> Result<Value, String> {
            Ok(json!({ "a": edited["channels"][0]["events"] }))
        };
        let p = super::trace_player()
            .block(Block::opaque("/inputs", "test/inputs@1", "Inputs"))
            .adapt(
                "/trace",
                "/inputs",
                live_adaptor(
                    "test/sim@1",
                    "test/inputs@1",
                    super::TRACE,
                    sim,
                    back,
                    |_| Vec::new(),
                ),
            );
        let mut inst = p.demo().unwrap();
        inst.set("/inputs", json!({ "a": [10.0] })).unwrap();
        inst.set(
            "/trace",
            json!({ "adapted": { "by": "test/sim@1", "from": "/inputs" } }),
        )
        .unwrap();
        inst.set(
            "/engine/channels",
            json!([{ "id": "a", "drag_trace": true }]),
        )
        .unwrap();
        let out_at = |g: &mut Box<dyn gizmo_core::Gizmo>| -> f32 {
            let v: Value = serde_json::from_str(&g.poll_view("activity", true).unwrap()).unwrap();
            let m = v["scene"]["marks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["id"] == "event:1:0")
                .cloned()
                .unwrap();
            m["kind"]["t"].as_f64().or(m["t"].as_f64()).unwrap() as f32
        };
        // In Studio (the source instance) and in a page (the generated one, which says `live`).
        let generated = p.generate(&inst).unwrap().files;
        let page: Value = serde_json::from_slice(&generated["instance.json"]).unwrap();
        assert_eq!(page["live"]["/trace"], "test/sim@1");
        let mut page_inst = inst.clone();
        page_inst.doc = page;
        for i in [inst, page_inst] {
            let mut g = p.create(&i).unwrap();
            assert_eq!(out_at(&mut g), 15.0);
            for phase in ["start", "move", "end"] {
                g.view_input(
                    "activity",
                    &format!(r#"{{"type":"drag_lane","lane":0,"t":0,"dt":20,"phase":"{phase}"}}"#),
                );
            }
            assert_eq!(out_at(&mut g), 35.0, "the output follows the dragged input");
        }
    }

    #[test]
    fn trace_player_imports_a_recording() {
        let p = super::trace_player();
        let mut inst = p.demo().unwrap();
        inst.assets.insert(
            "assets/run.csv".into(),
            b"time,v(x),v(y)\n0,0,1\n1e-9,1,0\n2e-9,0,1\n".to_vec(),
        );
        inst.set(
            "/recording",
            serde_json::json!({ "asset": "assets/run.csv" }),
        )
        .unwrap();
        inst.set("/import", serde_json::json!({ "time_unit": "ns" }))
            .unwrap();
        inst.set(
            "/trace",
            serde_json::json!({ "adapted": { "by": "player/import@1", "from": "/recording" } }),
        )
        .unwrap();
        let issues = p.validate(&inst);
        assert!(issues.iter().all(|i| !i.is_error()), "{issues:?}");
        let g = p.create(&inst).unwrap();
        assert!(g.capabilities_json().is_some());
    }

    #[test]
    fn demo_is_valid_and_runs() {
        let p = super::inspector();
        let inst = p.demo().unwrap();
        let issues = p.validate(&inst);
        assert!(issues.iter().all(|i| !i.is_error()), "{issues:?}");
        let iface = p.interface(&inst).unwrap();
        let ids: Vec<&str> = iface.inputs.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "effort1",
                "effort2",
                "elbow",
                "shoulder",
                "target_elbow",
                "target_shoulder"
            ]
        );
        let files = p.generate(&inst).unwrap().files;
        assert!(files.contains_key("views/schema/view.svg"));
        let nav: serde_json::Value =
            serde_json::from_slice(&files["views/nav/controls.json"]).unwrap();
        assert!(
            nav["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["id"] == "shoulder")
        );
        let mut g = p.create(&inst).unwrap();
        assert_eq!(g.get_ui_value("shoulder"), Some(35.0));
        g.set_ui_value("effort2", 1.0);
        assert!(g.poll_view("schema", true).is_some());
    }
}

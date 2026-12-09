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
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct InspectorSettings {
    /// How fast `<key>:phase` keys advance per unit of their key's value (per second).
    #[serde(default = "default_phase_speed")]
    #[schemars(range(min = 0.0, max = 20.0))]
    pub phase_speed: f32,
    /// Starting values of keys (by key name); others start at 0, within the key's range.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub initial: BTreeMap<String, f32>,
    /// Units shown next to the sliders, by key name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub units: BTreeMap<String, String>,
}

fn default_phase_speed() -> f32 {
    2.0
}

impl Default for InspectorSettings {
    fn default() -> Self {
        Self {
            phase_speed: default_phase_speed(),
            initial: BTreeMap::new(),
            units: BTreeMap::new(),
        }
    }
}

/// `keyframe-inspector`: an SVG drawing with a slider for each of its keyframe keys.
pub fn inspector() -> Package {
    Package::new(
        "keyframe-inspector",
        "Direct input",
        env!("CARGO_PKG_VERSION"),
    )
    .component(SvgView::new("schema").label("Drawing"))
    .component(NavBar::new("nav"))
    .block(
        Block::form::<InspectorSettings>("/engine", "Inspector")
            .default_value(serde_json::to_value(InspectorSettings::default()).unwrap()),
    )
    .with_demo(&demo().to_string())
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
        "phase_speed": settings.phase_speed,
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
    ))
    .with_demo(&fsm_demo().to_string())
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
            if let Some(cfg) = inst.get("/engine")
                && let Err(e) = FsmGizmo::new().load_config(&cfg.to_string())
            {
                issues.push(Issue::error("/engine", e));
            }
        })
        .engine(|inst| {
            let cfg = inst
                .get("/engine")
                .ok_or_else(|| vec![Issue::error("/engine", "missing")])?;
            let drawing: KeyedSvg = inst.typed("/views/schema")?;
            let mut g = FsmGizmo::new();
            g.load_config(&cfg.to_string())
                .map_err(|e| vec![Issue::error("/engine", e)])?;
            g.configure_view("schema", &drawing.keyframes.to_string())
                .map_err(|e| vec![Issue::error("/views/schema/keyframes", e)])?;
            Ok(Box::new(g) as Box<dyn Gizmo>)
        })
}

/// A new machine: two states and a button between them.
fn fsm_starter() -> serde_json::Value {
    json!({
        "initial": "idle",
        "states": {
            "idle": { "label": "Idle", "transitions": { "go": { "to": "active" } } },
            "active": { "label": "Active", "transitions": { "stop": { "to": "idle" } } }
        }
    })
}

fn fsm_demo() -> serde_json::Value {
    json!({
        "caption": "Raise and lower the inverter's input.",
        "views": { "schema": inverter() },
        "engine": inverter_machine(),
    })
}

/// A machine for a CMOS inverter's drawing (SPICE keys): raise and lower `v(x)`.
pub fn inverter_machine() -> serde_json::Value {
    json!({
            "initial": "low",
            "transition_s": 0.3,
            "states": {
                "low": {
                    "label": "Input low",
                    "caption": "x is low, so y is pulled high.",
                    "set": { "v(x)": { "op": "=", "value": 0 } },
                    "transitions": { "raise_x": { "to": "high" } }
                },
                "high": {
                    "label": "Input high",
                    "caption": "x is high, so y is pulled low.",
                    "set": { "v(x)": { "op": "=", "value": 1 } },
                    "transitions": { "lower_x": { "to": "low" } }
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
    pub speed: f32,
    /// Trace time units per second at speed 1; by default the trace takes about 8 s.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units_per_sec: Option<f32>,
    /// Loop, play once, or stop at each marker.
    pub mode: Mode,
    /// How fast `<key>:phase` keys advance.
    #[schemars(range(min = 0.0, max = 20.0))]
    pub phase_speed: f32,
    /// Drag on the timeline to scrub.
    pub scrub: bool,
    /// Zoom the timeline with the wheel.
    pub zoom: bool,
    /// Drag markers on the timeline (in the page only; not saved).
    pub edit_markers: bool,
    /// Drawing key driven by each channel (channel id → key); by default, keys named like channels.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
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
            phase_speed: 2.0,
            scrub: true,
            zoom: true,
            edit_markers: false,
            channel_keys: BTreeMap::new(),
        }
    }
}

/// How a simulator's output becomes a trace (`trace-player`'s `/import`).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ImportSettings {
    /// Unit of the trace's time axis: s, ms, us, ns or ps.
    pub time_unit: String,
    /// Samples kept per channel.
    #[schemars(range(min = 2))]
    pub max_points: usize,
    /// Channels to keep (all when empty).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub signals: Vec<String>,
    /// New ids for channels (old → new).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub renames: BTreeMap<String, String>,
    /// The time column of a CSV (by default the first).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_col: Option<String>,
    /// Start of the window kept, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub t_start: Option<f64>,
    /// End of the window kept, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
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
        .component(SvgView::new("schema").label("Drawing"))
        .view(timeline("activity").labelled("Timeline"))
        .component(NavBar::new("nav"))
        .component(
            FileInput::new("/recording", "Simulator output (CSV, SPICE raw, PSF ASCII)").optional(),
        )
        .block(
            Block::form::<ImportSettings>("/import", "Import")
                .optional()
                .default_value(serde_json::to_value(ImportSettings::default()).unwrap()),
        )
        .block(Block::opaque("/trace", TRACE, "Trace").main())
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
        .with_demo(&trace_demo().to_string())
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

/// A lamp on a slider: `x` moves it, `glow` lights it.
fn demo() -> serde_json::Value {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 80">
  <line x1="20" y1="60" x2="180" y2="60" stroke="#94a3b8" stroke-width="2"/>
  <circle id="halo" cx="20" cy="40" r="18" fill="#fde047" opacity="0"/>
  <circle id="lamp" cx="20" cy="40" r="10" fill="#334155"/>
</svg>"##;
    json!({
        "caption": "Move the lamp and turn it up.",
        "views": {
            "schema": {
                "svg": svg,
                "keyframes": {
                    "base": {},
                    "keys": {
                        "x": [
                            { "name": "left", "coord": 0, "values": { "lamp.cx": 20, "halo.cx": 20 } },
                            { "name": "right", "coord": 1, "values": { "lamp.cx": 180, "halo.cx": 180 } }
                        ],
                        "glow": [
                            { "name": "off", "coord": 0, "values": { "halo.opacity": 0 } },
                            { "name": "on", "coord": 1, "values": { "halo.opacity": 0.9 } }
                        ]
                    }
                }
            }
        },
        "engine": { "phase_speed": 2.0, "initial": { "x": 0.5 } }
    })
}

#[cfg(test)]
mod tests {
    use gizmo_package::GizmoPackage;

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
        assert_eq!(ids, ["glow", "x"]);
        let files = p.generate(&inst).unwrap().files;
        assert!(files.contains_key("views/schema/view.svg"));
        let nav: serde_json::Value =
            serde_json::from_slice(&files["views/nav/controls.json"]).unwrap();
        assert!(
            nav["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["id"] == "x")
        );
        let mut g = p.create(&inst).unwrap();
        assert_eq!(g.get_ui_value("x"), Some(0.5));
        g.set_ui_value("glow", 1.0);
        assert!(g.poll_view("schema", true).is_some());
    }
}

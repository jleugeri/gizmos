//! Studio tabs for the data-driven engines of `gizmo-player`: the state-machine editor (`fsm`),
//! the slider table (`keyframe-inspector`), and pause markers plus trace import (`trace-player`).

use std::collections::HashMap;

use gizmo_author::trace_convert::{ConvertOptions, convert_named_bytes};
use gizmo_plugin::{OpInfo, Plugin, Role, StaticTarget, StudioTab, Target, UiAssets};
use serde::Deserialize;
use serde_json::Value;

pub const FSM: StudioTab = StudioTab {
    id: "fsm",
    label: "State machine",
    targets: &[StaticTarget::Engine("fsm")],
    ui: UiAssets {
        entry: "fsm.js",
        files: &[
            ("fsm.js", include_str!("../ui/fsm.js")),
            ("fsm-graph.js", include_str!("../ui/fsm-graph.js")),
            ("fsm-syntax.js", include_str!("../ui/fsm-syntax.js")),
            (
                "demo/cmos-inverter.svg",
                include_str!("../../../web/assets/cmos-inverter.svg"),
            ),
            (
                "demo/cmos-inverter.keyframes.json",
                include_str!("../../../web/assets/cmos-inverter.keyframes.json"),
            ),
        ],
    },
};

pub const KEYFRAME_INSPECTOR: StudioTab = StudioTab {
    id: "keyframe-inspector",
    label: "Sliders",
    targets: &[StaticTarget::Engine("keyframe-inspector")],
    ui: UiAssets {
        entry: "inspector.js",
        files: &[
            ("inspector.js", include_str!("../ui/inspector.js")),
            (
                "demo/cmos-inverter.svg",
                include_str!("../../../web/assets/cmos-inverter.svg"),
            ),
            (
                "demo/cmos-inverter.keyframes.json",
                include_str!("../../../web/assets/cmos-inverter.keyframes.json"),
            ),
        ],
    },
};

/// The trace-player engine's Studio tab: pause markers (`ui/player.js`) and trace import.
pub struct TracePlayer;

#[derive(Deserialize, Default)]
#[serde(default)]
struct TraceArgs {
    filename: String,
    time_unit: String,
    max_points: usize,
    signals: Option<Vec<String>>,
    renames: HashMap<String, String>,
    time_col: Option<String>,
    t_start: Option<f64>,
    t_end: Option<f64>,
}

impl Plugin for TracePlayer {
    fn id(&self) -> &str {
        "trace-player"
    }

    fn label(&self) -> &str {
        "Trace player"
    }

    fn roles(&self) -> Vec<Role> {
        vec![Role::Studio {
            target: Target::Engine("trace-player".into()),
        }]
    }

    fn ui(&self) -> Option<UiAssets> {
        Some(UiAssets {
            entry: "player.js",
            files: &[
                ("player.js", include_str!("../ui/player.js")),
                (
                    "demo/cmos-inverter.trace.json",
                    include_str!("../../../web/assets/cmos-inverter.trace.json"),
                ),
                (
                    "demo/cmos-inverter.svg",
                    include_str!("../../../web/assets/cmos-inverter.svg"),
                ),
                (
                    "demo/cmos-inverter.keyframes.json",
                    include_str!("../../../web/assets/cmos-inverter.keyframes.json"),
                ),
            ],
        })
    }

    fn ops(&self) -> Vec<OpInfo> {
        vec![OpInfo::new(
            "convert",
            "Simulator output (data; args: filename, time_unit, max_points, signals, renames, time_col, t_start, t_end) → trace",
        )]
    }

    fn call(&self, op: &str, args: &Value, data: &[u8]) -> Result<Value, String> {
        if op != "convert" {
            return Err(format!("`trace-player` has no operation `{op}`"));
        }
        let a: TraceArgs = if args.is_null() {
            TraceArgs::default()
        } else {
            serde_json::from_value(args.clone())
                .map_err(|e| format!("Invalid trace options: {e}"))?
        };
        if a.filename.is_empty() {
            return Err("`filename` is required (its extension picks the format)".into());
        }
        let opts = ConvertOptions {
            signals: a.signals,
            renames: a.renames,
            time_col: a.time_col,
            t_start: a.t_start,
            t_end: a.t_end,
            time_unit: if a.time_unit.is_empty() {
                "s".into()
            } else {
                a.time_unit
            },
            max_points: if a.max_points == 0 {
                2000
            } else {
                a.max_points
            },
            markers: Vec::new(),
            edge_markers: Vec::new(),
        };
        let trace = convert_named_bytes(&a.filename, data, &opts)?;
        serde_json::to_value(&trace).map_err(|e| e.to_string())
    }
}

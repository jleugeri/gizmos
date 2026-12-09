//! The player engines as a [`gizmo_plugin::Plugin`]: their ids and labels, and the gizmos
//! themselves (for Studio's WASM module and `gizmo validate`).

use gizmo_core::Gizmo;
use gizmo_plugin::{Plugin, Role};

use crate::{FsmGizmo, KeyframeInspectorGizmo, TracePlayerGizmo};

/// gizmos' module with just these engines, for published pages (`site-wasm`, `player`).
const RUNTIME: &str = "engines/player/pkg/site_wasm.js";

/// `(engine id, label)` of the engines in `site-wasm`'s `player` build.
pub const ENGINES: &[(&str, &str)] = &[
    ("keyframe-inspector", "Direct Input"),
    ("fsm", "State Machine"),
    ("trace-player", "Trace Player"),
];

pub struct PlayerEngines;

impl Plugin for PlayerEngines {
    fn id(&self) -> &str {
        "player"
    }
    fn label(&self) -> &str {
        "Player engines"
    }
    fn roles(&self) -> Vec<Role> {
        ENGINES
            .iter()
            .map(|(id, label)| Role::Engine {
                id: (*id).into(),
                label: (*label).into(),
                config_version: 1,
                runtime: Some(RUNTIME.into()),
            })
            .collect()
    }
    fn create_gizmo(&self, engine: &str) -> Option<Box<dyn Gizmo>> {
        Some(match engine {
            "keyframe-inspector" => Box::new(KeyframeInspectorGizmo::new()),
            "fsm" => Box::new(FsmGizmo::new()),
            "trace-player" => Box::new(TracePlayerGizmo::new()),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_through_the_runtime() {
        let ok = serde_json::json!({
            "initial": "low",
            "states": {
                "low": { "label": "Low", "transitions": { "raise": { "to": "high" } } },
                "high": { "label": "High", "transitions": { "lower": { "to": "low" } } }
            }
        });
        assert_eq!(PlayerEngines.validate_engine_config("fsm", &ok), vec![]);
        let bad = serde_json::json!([1, 2]);
        assert_eq!(PlayerEngines.validate_engine_config("fsm", &bad).len(), 1);
    }
}

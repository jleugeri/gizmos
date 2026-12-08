use std::collections::BTreeMap;

use gizmo_core::{ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ViewSpec};
use gizmo_keyframes::{KeyframeView, State};
use serde::{Deserialize, Serialize};

use crate::{advance_phase_keys, build_keyframe_state};

fn default_two() -> f32 {
    2.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
struct InspectorConfig {
    #[serde(default = "default_two")]
    phase_speed: f32,
    initial: BTreeMap<String, f32>,
    labels: BTreeMap<String, String>,
    units: BTreeMap<String, String>,
    params: Option<Vec<String>>,
}

impl Default for InspectorConfig {
    fn default() -> Self {
        Self {
            phase_speed: 2.0,
            initial: BTreeMap::new(),
            labels: BTreeMap::new(),
            units: BTreeMap::new(),
            params: None,
        }
    }
}

#[derive(Clone, Debug)]
struct InspectedKey {
    id: String,
    min: f32,
    max: f32,
    default: f32,
}

#[derive(Serialize)]
struct InspectorNavPatch<'a> {
    values: &'a BTreeMap<String, f32>,
    capabilities: GizmoCapabilities,
}

/// Generic slider/toggle inspector for any `(.svg + .keyframes.json)` pair:
/// inspects all non-`:phase` keys, advertises them as float parameters, and integrates `*:phase`.
pub struct KeyframeInspectorGizmo {
    cfg: InspectorConfig,
    keys: Vec<InspectedKey>,
    values: BTreeMap<String, f32>,
    phases: BTreeMap<String, f32>,
    schema: KeyframeView,
    last_nav_json: Option<String>,
}

impl Default for KeyframeInspectorGizmo {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyframeInspectorGizmo {
    pub fn new() -> Self {
        Self {
            cfg: InspectorConfig::default(),
            keys: Vec::new(),
            values: BTreeMap::new(),
            phases: BTreeMap::new(),
            schema: KeyframeView::new(),
            last_nav_json: None,
        }
    }

    fn param_allowed(&self, id: &str) -> bool {
        self.cfg
            .params
            .as_ref()
            .is_none_or(|list| list.iter().any(|p| p == id))
    }

    fn sync_keys_from_keyframes(&mut self) {
        self.keys.clear();
        self.values.clear();
        self.phases.clear();
        let Some(kf) = self.schema.keyframes() else {
            return;
        };
        for key in &kf.keys {
            if key.name.ends_with(":phase") || !self.param_allowed(&key.name) {
                continue;
            }
            let (min, max) = key.coord_range().unwrap_or((0.0, 1.0));
            let default = self
                .cfg
                .initial
                .get(&key.name)
                .copied()
                .unwrap_or_else(|| 0.0_f32.clamp(min, max))
                .clamp(min, max);
            self.values.insert(key.name.clone(), default);
            self.keys.push(InspectedKey {
                id: key.name.clone(),
                min,
                max,
                default,
            });
        }
        self.last_nav_json = None;
    }

    fn build_capabilities(&self) -> GizmoCapabilities {
        let params = self
            .keys
            .iter()
            .map(|k| {
                let span = (k.max - k.min).abs().max(1e-3);
                let step = ((span / 50.0) * 100.0).round() / 100.0;
                ParamSpec {
                    id: k.id.clone(),
                    label: self
                        .cfg
                        .labels
                        .get(&k.id)
                        .cloned()
                        .unwrap_or_else(|| k.id.clone()),
                    kind: ParamType::Float {
                        min: k.min,
                        max: k.max,
                        step: Some(step.max(0.01)),
                        unit: self.cfg.units.get(&k.id).cloned().unwrap_or_default(),
                    },
                    default: k.default,
                    writable: true,
                    enabled: true,
                    auto_nav: true,
                }
            })
            .collect();
        GizmoCapabilities {
            views: vec![ViewSpec::schema(), ViewSpec::nav()],
            params,
            actions: vec![ActionSpec {
                id: "reset".into(),
                label: "Reset".into(),
                enabled: true,
            }],
            readouts: Vec::new(),
        }
    }

    fn schema_state(&self) -> State {
        build_keyframe_state(&self.values, &self.phases)
    }

    fn poll_nav(&mut self, force: bool) -> Option<String> {
        let json = serde_json::to_string(&InspectorNavPatch {
            values: &self.values,
            capabilities: self.build_capabilities(),
        })
        .ok()?;
        if !force && self.last_nav_json.as_deref() == Some(json.as_str()) {
            return None;
        }
        self.last_nav_json = Some(json.clone());
        Some(json)
    }
}

impl Gizmo for KeyframeInspectorGizmo {
    fn load_config(&mut self, json: &str) -> Result<(), String> {
        self.cfg = serde_json::from_str(json)
            .map_err(|e| format!("Invalid keyframe-inspector config: {e}"))?;
        if self.schema.keyframes().is_some() {
            self.sync_keys_from_keyframes();
        }
        Ok(())
    }

    fn capabilities_json(&self) -> Option<String> {
        Some(self.build_capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        if let Some(k) = self.keys.iter().find(|k| k.id == name) {
            self.values.insert(k.id.clone(), value.clamp(k.min, k.max));
        }
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        self.values.get(name).copied()
    }

    fn action(&mut self, name: &str) {
        if name == "reset" {
            self.phases.clear();
            for k in &self.keys {
                self.values.insert(k.id.clone(), k.default);
            }
        }
    }

    fn step(&mut self, dt: f32) {
        if let Some(kf) = self.schema.keyframes() {
            advance_phase_keys(kf, &self.values, &mut self.phases, dt, self.cfg.phase_speed);
        }
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if view_id == "schema" {
            let res = self.schema.configure(config)?;
            self.sync_keys_from_keyframes();
            Ok(res)
        } else {
            Ok(None)
        }
    }

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        match view_id {
            "schema" => self.schema.poll(&self.schema_state(), force),
            "nav" => self.poll_nav(force),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_KF: &str = r#"{
        "base": { "tint.opacity": 0.5, "flow.stroke-dashoffset": 0.0 },
        "keys": {
            "v(x)": [
                { "name": "under", "coord": -0.25, "values": { "tint.opacity": 0.1 } },
                { "name": "over",  "coord":  1.25, "values": { "tint.opacity": 0.9 } }
            ],
            "i(Mp:d)": [
                { "name": "neg", "coord": -1.0, "values": { "tint.opacity": 0.8 } },
                { "name": "pos", "coord":  1.0, "values": { "tint.opacity": 0.8 } }
            ],
            "i(Mp:d):phase": [
                { "name": "start", "coord": 0.0, "values": { "flow.stroke-dashoffset": 0.0 } },
                { "name": "fwd",   "coord": 1.0, "values": { "flow.stroke-dashoffset": -10.0 } }
            ]
        }
    }"#;

    #[test]
    fn inspects_keys_omits_phase_and_animates_current_flow() {
        let mut g = KeyframeInspectorGizmo::new();
        g.configure_view("schema", SAMPLE_KF).unwrap();

        let caps: serde_json::Value =
            serde_json::from_str(&g.capabilities_json().unwrap()).unwrap();
        let param_ids: Vec<&str> = caps["params"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect();
        assert_eq!(param_ids, vec!["i(Mp:d)", "v(x)"]);
        assert_eq!(caps["params"][1]["min"], -0.25);
        assert_eq!(caps["params"][1]["max"], 1.25);

        g.set_ui_value("i(Mp:d)", 0.5);
        g.step(0.5); // phase = 0.5 * 0.5 * 2.0 = 0.5 -> dashoffset = -5.0
        let patch = g.poll_view("schema", false).unwrap();
        assert!(patch.contains("\"flow.stroke-dashoffset\":-5.0"));
    }
}

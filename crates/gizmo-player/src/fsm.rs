use std::collections::{BTreeMap, BTreeSet};

use gizmo_core::{ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType};
use gizmo_keyframes::{KeyframeView, State};
use serde::{Deserialize, Serialize};

use crate::{advance_phase_keys, build_keyframe_state};

fn default_transition() -> f32 {
    0.2
}

fn default_two() -> f32 {
    2.0
}

#[derive(Clone, Debug, Deserialize)]
pub struct StepDef {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub values: BTreeMap<String, f32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TransitionDef {
    #[serde(default)]
    pub label: Option<String>,
    pub to: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FsmStateDef {
    pub label: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub values: BTreeMap<String, f32>,
    #[serde(default)]
    pub transitions: BTreeMap<String, TransitionDef>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum FsmConfigRaw {
    Graph {
        initial: String,
        states: BTreeMap<String, FsmStateDef>,
        #[serde(default)]
        action_order: Vec<String>,
        #[serde(default = "default_transition")]
        transition_s: f32,
        #[serde(default = "default_two")]
        phase_speed: f32,
        #[serde(default)]
        params: Option<Vec<String>>,
        #[serde(default)]
        actions: Option<Vec<String>>,
    },
    Linear {
        steps: Vec<StepDef>,
        #[serde(default)]
        wrap: bool,
        #[serde(default = "default_transition")]
        transition_s: f32,
        #[serde(default = "default_two")]
        phase_speed: f32,
        #[serde(default)]
        params: Option<Vec<String>>,
        #[serde(default)]
        actions: Option<Vec<String>>,
    },
}

#[derive(Serialize)]
struct FsmNavPatch<'a> {
    state_id: &'a str,
    state_label: &'a str,
    caption: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_label: Option<&'a str>,
    values: BTreeMap<&'a str, f32>,
    capabilities: GizmoCapabilities,
}

/// Finite-state machine and step-by-step keyframe walkthrough gizmo.
/// Accepts either an explicit state graph (`states` + `initial`) or linear `steps` shorthand.
pub struct FsmGizmo {
    initial_state: String,
    current_state: String,
    states: BTreeMap<String, FsmStateDef>,
    step_ids: Vec<String>,
    action_catalog: Vec<(String, String)>,
    transition_s: f32,
    phase_speed: f32,
    allowed_params: Option<Vec<String>>,
    allowed_actions: Option<Vec<String>>,

    from_values: BTreeMap<String, f32>,
    current_values: BTreeMap<String, f32>,
    tween_t: f32,
    phases: BTreeMap<String, f32>,

    schema: KeyframeView,
    last_nav_json: Option<String>,
}

impl Default for FsmGizmo {
    fn default() -> Self {
        Self::new()
    }
}

impl FsmGizmo {
    pub fn new() -> Self {
        Self {
            initial_state: String::new(),
            current_state: String::new(),
            states: BTreeMap::new(),
            step_ids: Vec::new(),
            action_catalog: Vec::new(),
            transition_s: 0.2,
            phase_speed: 2.0,
            allowed_params: None,
            allowed_actions: None,
            from_values: BTreeMap::new(),
            current_values: BTreeMap::new(),
            tween_t: 1.0,
            phases: BTreeMap::new(),
            schema: KeyframeView::new(),
            last_nav_json: None,
        }
    }

    fn param_allowed(&self, id: &str) -> bool {
        self.allowed_params
            .as_ref()
            .is_none_or(|list| list.iter().any(|p| p == id))
    }

    fn action_allowed(&self, id: &str) -> bool {
        self.allowed_actions
            .as_ref()
            .is_none_or(|list| list.iter().any(|a| a == id))
    }

    fn go_to_state(&mut self, next_id: &str) {
        let Some(target_state) = self.states.get(next_id) else {
            return;
        };
        if next_id == self.current_state && self.tween_t >= 1.0 {
            return;
        }
        self.from_values = self.current_values.clone();
        self.current_state = next_id.to_string();
        if self.transition_s <= 1e-4 {
            self.current_values = target_state.values.clone();
            self.tween_t = 1.0;
        } else {
            self.tween_t = 0.0;
        }
    }

    fn schema_state(&self) -> State {
        build_keyframe_state(&self.current_values, &self.phases)
    }

    fn build_capabilities(&self) -> GizmoCapabilities {
        let cur_state = self.states.get(&self.current_state);
        let mut params = Vec::new();
        if !self.step_ids.is_empty() && self.param_allowed("step") {
            let labels: Vec<String> = self
                .step_ids
                .iter()
                .filter_map(|id| self.states.get(id).map(|s| s.label.clone()))
                .collect();
            params.push(ParamSpec {
                id: "step".into(),
                label: "Step".into(),
                kind: ParamType::Step {
                    count: self.step_ids.len(),
                    labels,
                },
                default: 0.0,
                writable: true,
                enabled: true,
            });
        }

        let mut actions: Vec<ActionSpec> = self
            .action_catalog
            .iter()
            .filter(|(id, _)| self.action_allowed(id))
            .map(|(id, default_label)| {
                let tr = cur_state.and_then(|s| s.transitions.get(id));
                let enabled = tr.is_some();
                let label = tr
                    .and_then(|t| t.label.clone())
                    .unwrap_or_else(|| default_label.clone());
                ActionSpec {
                    id: id.clone(),
                    label,
                    enabled,
                }
            })
            .collect();

        if self.action_allowed("reset") && !self.states.is_empty() {
            actions.push(ActionSpec {
                id: "reset".into(),
                label: "Reset".into(),
                enabled: self.current_state != self.initial_state,
            });
        }

        GizmoCapabilities {
            views: vec!["schema".into(), "nav".into()],
            params,
            actions,
        }
    }

    fn poll_nav(&mut self, force: bool) -> Option<String> {
        let state = self.states.get(&self.current_state);
        let mut values = BTreeMap::new();
        let step_index = self
            .step_ids
            .iter()
            .position(|id| id == &self.current_state);
        if let Some(idx) = step_index
            && self.param_allowed("step")
        {
            values.insert("step", idx as f32);
        }

        let json = serde_json::to_string(&FsmNavPatch {
            state_id: &self.current_state,
            state_label: state.map(|s| s.label.as_str()).unwrap_or(""),
            caption: state.map(|s| s.caption.as_str()).unwrap_or(""),
            step_index,
            step_count: (!self.step_ids.is_empty()).then_some(self.step_ids.len()),
            step_label: step_index.and_then(|_| state.map(|s| s.label.as_str())),
            values,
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

impl Gizmo for FsmGizmo {
    fn load_config(&mut self, json: &str) -> Result<(), String> {
        let raw: FsmConfigRaw =
            serde_json::from_str(json).map_err(|e| format!("Invalid FSM/stepper config: {e}"))?;
        match raw {
            FsmConfigRaw::Graph {
                initial,
                states,
                action_order,
                transition_s,
                phase_speed,
                params,
                actions,
            } => {
                if !states.contains_key(&initial) {
                    return Err(format!("FSM initial state `{initial}` not found in states"));
                }
                let mut seen = BTreeSet::new();
                let mut catalog = Vec::new();
                let mut labels: BTreeMap<String, String> = BTreeMap::new();
                for st in states.values() {
                    for (act_id, tr) in &st.transitions {
                        labels
                            .entry(act_id.clone())
                            .or_insert_with(|| tr.label.clone().unwrap_or_else(|| act_id.clone()));
                    }
                }
                for act_id in action_order {
                    if let Some(lbl) = labels.get(&act_id)
                        && seen.insert(act_id.clone())
                    {
                        catalog.push((act_id, lbl.clone()));
                    }
                }
                for (act_id, lbl) in labels {
                    if seen.insert(act_id.clone()) {
                        catalog.push((act_id, lbl));
                    }
                }
                self.initial_state = initial.clone();
                self.current_state = initial;
                self.states = states;
                self.step_ids.clear();
                self.action_catalog = catalog;
                self.transition_s = transition_s.max(0.0);
                self.phase_speed = phase_speed;
                self.allowed_params = params;
                self.allowed_actions = actions;
            }
            FsmConfigRaw::Linear {
                steps,
                wrap,
                transition_s,
                phase_speed,
                params,
                actions,
            } => {
                if steps.is_empty() {
                    return Err("Stepper config requires at least one step".to_string());
                }
                let n = steps.len();
                let mut states = BTreeMap::new();
                let mut step_ids = Vec::with_capacity(n);
                for (i, step) in steps.iter().enumerate() {
                    let mut transitions = BTreeMap::new();
                    if i > 0 || wrap {
                        let prev = if i > 0 { i - 1 } else { n - 1 };
                        transitions.insert(
                            "prev_step".into(),
                            TransitionDef {
                                label: Some("Prev".into()),
                                to: steps[prev].id.clone(),
                            },
                        );
                    }
                    if i + 1 < n || wrap {
                        let next = if i + 1 < n { i + 1 } else { 0 };
                        transitions.insert(
                            "next_step".into(),
                            TransitionDef {
                                label: Some("Next".into()),
                                to: steps[next].id.clone(),
                            },
                        );
                    }
                    step_ids.push(step.id.clone());
                    states.insert(
                        step.id.clone(),
                        FsmStateDef {
                            label: step.label.clone(),
                            caption: step.caption.clone(),
                            values: step.values.clone(),
                            transitions,
                        },
                    );
                }
                self.initial_state = step_ids[0].clone();
                self.current_state = step_ids[0].clone();
                self.states = states;
                self.step_ids = step_ids;
                self.action_catalog = vec![
                    ("prev_step".into(), "Prev".into()),
                    ("next_step".into(), "Next".into()),
                ];
                self.transition_s = transition_s.max(0.0);
                self.phase_speed = phase_speed;
                self.allowed_params = params;
                self.allowed_actions = actions;
            }
        }
        self.current_values = self
            .states
            .get(&self.current_state)
            .map(|s| s.values.clone())
            .unwrap_or_default();
        self.from_values = self.current_values.clone();
        self.tween_t = 1.0;
        self.phases.clear();
        self.last_nav_json = None;
        Ok(())
    }

    fn capabilities_json(&self) -> Option<String> {
        Some(self.build_capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        if !self.param_allowed(name) || name != "step" || self.step_ids.is_empty() {
            return;
        }
        let idx = (value.round().max(0.0) as usize).min(self.step_ids.len() - 1);
        let target = self.step_ids[idx].clone();
        self.go_to_state(&target);
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        if name == "step" {
            self.step_ids
                .iter()
                .position(|id| id == &self.current_state)
                .map(|i| i as f32)
        } else {
            None
        }
    }

    fn action(&mut self, name: &str) {
        if !self.action_allowed(name) || self.states.is_empty() {
            return;
        }
        if name == "reset" {
            self.phases.clear();
            let init = self.initial_state.clone();
            self.go_to_state(&init);
            return;
        }
        if let Some(next_id) = self
            .states
            .get(&self.current_state)
            .and_then(|s| s.transitions.get(name))
            .map(|tr| tr.to.clone())
        {
            self.go_to_state(&next_id);
        }
    }

    fn step(&mut self, dt: f32) {
        if self.tween_t < 1.0
            && let Some(target_state) = self.states.get(&self.current_state)
        {
            let step_dt = if self.transition_s > 1e-4 {
                dt / self.transition_s
            } else {
                1.0
            };
            self.tween_t = (self.tween_t + step_dt.max(0.0)).min(1.0);
            let target = &target_state.values;
            let t = self.tween_t;
            let mut mixed = BTreeMap::new();
            for (k, &v1) in target {
                let v0 = self.from_values.get(k).copied().unwrap_or(v1);
                mixed.insert(k.clone(), v0 + (v1 - v0) * t);
            }
            for (k, &v0) in &self.from_values {
                if !target.contains_key(k) && t < 1.0 {
                    mixed.insert(k.clone(), v0);
                }
            }
            self.current_values = mixed;
        }

        if let Some(kf) = self.schema.keyframes() {
            advance_phase_keys(kf, &self.current_values, &mut self.phases, dt, self.phase_speed);
        }
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if view_id == "schema" {
            self.schema.configure(config)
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

    const LINEAR_CFG: &str = r#"{
        "transition_s": 0.5,
        "steps": [
            { "id": "idle", "label": "Idle", "caption": "Waiting", "values": { "syn_a1": 0.0 } },
            { "id": "fire", "label": "Fire", "caption": "Active",  "values": { "syn_a1": 1.0 } }
        ]
    }"#;

    const GRAPH_CFG: &str = r#"{
        "initial": "idle",
        "transition_s": 0.0,
        "action_order": ["trig_a", "trig_b"],
        "states": {
            "idle": {
                "label": "Idle",
                "caption": "Send A first",
                "values": { "syn_a1": 0.0 },
                "transitions": {
                    "trig_a": { "label": "Pulse A", "to": "primed" }
                }
            },
            "primed": {
                "label": "Primed",
                "caption": "Now send B",
                "values": { "syn_a1": 1.0 },
                "transitions": {
                    "trig_b": { "label": "Pulse B", "to": "fired" }
                }
            },
            "fired": {
                "label": "Fired",
                "caption": "Sequence detected",
                "values": { "syn_a1": 1.0 },
                "transitions": {}
            }
        }
    }"#;

    const SAMPLE_KF: &str = r#"{
        "base": { "glow.opacity": 0.0 },
        "keys": {
            "syn_a1": [
                { "name": "off", "coord": 0.0, "values": { "glow.opacity": 0.0 } },
                { "name": "on",  "coord": 1.0, "values": { "glow.opacity": 1.0 } }
            ]
        }
    }"#;

    #[test]
    fn linear_steps_shorthand_tweens_and_reports_enabled_bounds() {
        let mut g = FsmGizmo::new();
        g.load_config(LINEAR_CFG).unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();

        g.action("next_step");
        assert_eq!(g.get_ui_value("step"), Some(1.0));
        g.step(0.25);
        let patch = g.poll_view("schema", false).unwrap();
        assert!(patch.contains("\"glow.opacity\":0.5"));

        let nav: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav["step_label"], "Fire");
        assert_eq!(nav["caption"], "Active");
        let actions = nav["capabilities"]["actions"].as_array().unwrap();
        assert_eq!(actions[0]["id"], "prev_step");
        assert_eq!(actions[0]["enabled"], true);
        assert_eq!(actions[1]["id"], "next_step");
        assert_eq!(actions[1]["enabled"], false);
    }

    #[test]
    fn protocol_graph_enforces_valid_transitions_and_updates_capabilities() {
        let mut g = FsmGizmo::new();
        g.load_config(GRAPH_CFG).unwrap();

        // In "idle", trig_b is disabled and ignored
        g.action("trig_b");
        let nav0: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav0["state_id"], "idle");
        let a0 = nav0["capabilities"]["actions"].as_array().unwrap();
        assert_eq!(a0[0]["enabled"], true); // trig_a
        assert_eq!(a0[1]["enabled"], false); // trig_b

        // Valid transition trig_a -> primed enables trig_b and disables trig_a
        g.action("trig_a");
        let nav1: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav1["state_id"], "primed");
        let a1 = nav1["capabilities"]["actions"].as_array().unwrap();
        assert_eq!(a1[0]["enabled"], false); // trig_a
        assert_eq!(a1[1]["enabled"], true); // trig_b
    }
}

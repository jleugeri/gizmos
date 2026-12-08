use std::collections::{BTreeMap, BTreeSet};

use gizmo_core::{
    ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use serde::{Deserialize, Serialize};

use crate::efsm::{
    Effect, Guard, Rhs, SetExpr, SetOp, SetValue, VarDef, Vars, apply_all, interpolate,
};
use crate::{advance_phase_keys, build_keyframe_state};

/// Bound on chained eventless (`always`) transitions per event.
const MAX_CHAIN: usize = 16;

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

/// One transition. `to` absent = internal transition (effects only, no exit/entry).
#[derive(Clone, Debug, Deserialize)]
pub struct TransitionDef {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    /// Taken only when the guard holds (see [`Guard`]).
    #[serde(default)]
    pub guard: Option<Guard>,
    /// Run between the source's `on_exit` and the target's `on_enter`.
    #[serde(default, alias = "do")]
    pub effects: Vec<Effect>,
    /// For `after` transitions: seconds spent in the state before it fires.
    #[serde(default)]
    pub delay_s: f32,
}

impl TransitionDef {
    pub fn goto(label: &str, to: &str) -> Self {
        Self {
            label: Some(label.to_string()),
            to: Some(to.to_string()),
            guard: None,
            effects: Vec::new(),
            delay_s: 0.0,
        }
    }

    fn allowed(&self, vars: &Vars) -> bool {
        self.guard.as_ref().is_none_or(|g| g.eval(vars))
    }
}

/// An action's transition: one, or several candidates tried in order (first allowed wins).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum TransitionSpec {
    One(TransitionDef),
    Many(Vec<TransitionDef>),
}

impl TransitionSpec {
    pub fn candidates(&self) -> &[TransitionDef] {
        match self {
            TransitionSpec::One(t) => std::slice::from_ref(t),
            TransitionSpec::Many(v) => v,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct FsmStateDef {
    pub label: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub values: BTreeMap<String, f32>,
    #[serde(default)]
    pub transitions: BTreeMap<String, TransitionSpec>,
    #[serde(default)]
    pub on_enter: Vec<Effect>,
    #[serde(default)]
    pub on_exit: Vec<Effect>,
    /// Timed transitions (`delay_s` after entering; each fires at most once per visit).
    #[serde(default)]
    pub after: Vec<TransitionDef>,
    /// Eventless transitions, checked on entering (first allowed is taken).
    #[serde(default)]
    pub always: Vec<TransitionDef>,
    /// What this state sets, by name: picture keys (anything that is not a declared variable)
    /// slide to numbers or follow a variable live; variables are assigned once on entry, all
    /// right-hand sides read before any is written (so `"n": "n + 1"` counts visits).
    #[serde(default)]
    pub set: BTreeMap<String, SetValue>,
    #[serde(skip)]
    assign: Vec<(String, SetExpr)>,
    #[serde(skip)]
    bound: Vec<(String, SetExpr)>,
    #[serde(skip)]
    relative: Vec<(String, SetExpr)>,
}

impl FsmStateDef {
    fn simple(label: String, caption: String, values: BTreeMap<String, f32>) -> Self {
        Self {
            label,
            caption,
            values,
            transitions: BTreeMap::new(),
            on_enter: Vec::new(),
            on_exit: Vec::new(),
            after: Vec::new(),
            always: Vec::new(),
            set: BTreeMap::new(),
            assign: Vec::new(),
            bound: Vec::new(),
            relative: Vec::new(),
        }
    }

    /// Split `set` into picture values, live picture bindings and variable assignments.
    fn compile_set(&mut self, sid: &str, vars: &BTreeMap<String, VarDef>) -> Result<(), String> {
        self.assign.clear();
        self.bound.clear();
        self.relative.clear();
        for (key, v) in &self.set {
            let e =
                SetExpr::parse(v).map_err(|e| format!("FSM state `{sid}`: set `{key}`: {e}"))?;
            if let Some(r) = e.var()
                && !vars.contains_key(r)
            {
                return Err(format!(
                    "FSM state `{sid}`: set `{key}` reads undeclared variable `{r}`"
                ));
            }
            if vars.contains_key(key) {
                self.assign.push((key.clone(), e));
            } else {
                match (e.op, &e.rhs) {
                    (SetOp::Assign, Rhs::Const(c)) => {
                        self.values.insert(key.clone(), *c);
                    }
                    (SetOp::Assign, Rhs::Var { .. }) => self.bound.push((key.clone(), e)),
                    _ => self.relative.push((key.clone(), e)),
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum FsmConfigRaw {
    Graph {
        initial: String,
        states: BTreeMap<String, FsmStateDef>,
        #[serde(default)]
        vars: BTreeMap<String, VarDef>,
        /// Optional ordered walk through (some) states: enables the `step` param (jump slider)
        /// and the "Step k / n" readout, as for linear `steps` configs.
        #[serde(default)]
        sequence: Vec<String>,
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
    caption: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_label: Option<&'a str>,
    values: BTreeMap<&'a str, f32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    readouts: BTreeMap<&'a str, f32>,
    capabilities: GizmoCapabilities,
}

/// Button text for an event id without a label: `next_step` → "Next step".
fn humanize(id: &str) -> String {
    let s = id.replace(['_', '-'], " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    }
}

/// Finite-state machine and step-by-step keyframe walkthrough gizmo.
/// Accepts either an explicit state graph (`states` + `initial`) or linear `steps` shorthand.
/// Graphs may be *extended*: numeric `vars`, guarded transitions, `on_enter` / `on_exit` effects,
/// timed (`after`) and eventless (`always`) transitions (see [`crate::efsm`]).
pub struct FsmGizmo {
    var_defs: BTreeMap<String, VarDef>,
    vars: Vars,
    state_time: f32,
    fired_after: BTreeSet<usize>,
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
    /// Where the picture is sliding to: the state's values plus this visit's relative changes.
    target_values: BTreeMap<String, f32>,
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
            var_defs: BTreeMap::new(),
            vars: Vars::new(),
            state_time: 0.0,
            fired_after: BTreeSet::new(),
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
            target_values: BTreeMap::new(),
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
        self.from_values = self.picture();
        self.current_state = next_id.to_string();
        self.target_values = target_state.values.clone();
        if self.transition_s <= 1e-4 {
            self.current_values = self.target_values.clone();
            self.tween_t = 1.0;
        } else {
            self.tween_t = 0.0;
        }
    }

    /// Jump straight to a state (the `state` parameter): variables are kept, no effects or
    /// eventless transitions run, and the state's timers restart.
    fn jump_to(&mut self, id: &str) {
        if self.states.contains_key(id) {
            self.go_to_state(id);
            self.state_time = 0.0;
            self.fired_after.clear();
            self.last_nav_json = None;
        }
    }

    /// What the picture shows: the (tweened) state values plus keys the current state binds to
    /// variables.
    fn picture(&self) -> BTreeMap<String, f32> {
        let mut out = self.current_values.clone();
        if let Some(st) = self.states.get(&self.current_state) {
            out.extend(
                st.bound
                    .iter()
                    .map(|(k, e)| (k.clone(), e.apply(0.0, &self.vars))),
            );
        }
        out
    }

    fn schema_state(&self) -> State {
        build_keyframe_state(&self.picture(), &self.phases)
    }

    /// The transition `action` would take now: its first candidate whose guard holds.
    fn enabled_transition(&self, action: &str) -> Option<&TransitionDef> {
        self.states
            .get(&self.current_state)?
            .transitions
            .get(action)?
            .candidates()
            .iter()
            .find(|t| t.allowed(&self.vars))
    }

    /// Take a transition: source `on_exit`, transition effects, then enter the target
    /// (internal transitions without `to` only run their effects), then settle any
    /// eventless transitions the new variables or state enable.
    fn take(&mut self, tr: TransitionDef) {
        self.take_one(tr);
        self.settle();
    }

    fn take_one(&mut self, tr: TransitionDef) {
        match tr.to.as_deref().filter(|to| self.states.contains_key(*to)) {
            Some(to) => {
                if let Some(exit) = self
                    .states
                    .get(&self.current_state)
                    .map(|s| s.on_exit.clone())
                {
                    apply_all(&exit, &mut self.vars);
                }
                apply_all(&tr.effects, &mut self.vars);
                let to = to.to_string();
                self.enter(&to);
            }
            None => apply_all(&tr.effects, &mut self.vars),
        }
        self.last_nav_json = None;
    }

    /// Take allowed `always` transitions of the current state until none applies
    /// (at most [`MAX_CHAIN`], so a cycle of them cannot hang the page).
    fn settle(&mut self) {
        for _ in 0..MAX_CHAIN {
            let Some(tr) = self
                .states
                .get(&self.current_state)
                .and_then(|s| s.always.iter().find(|t| t.allowed(&self.vars)))
                .cloned()
            else {
                return;
            };
            self.take_one(tr);
        }
    }

    /// Enter a state: start the value tween and run `on_enter`.
    fn enter(&mut self, id: &str) {
        let before = self.picture();
        self.go_to_state(id);
        self.state_time = 0.0;
        self.fired_after.clear();
        let Some(st) = self.states.get(id) else {
            return;
        };
        let on_enter = st.on_enter.clone();
        // Every right-hand side reads the values from before entry.
        let vars0 = self.vars.clone();
        let new_vars: Vec<(String, f32)> = st
            .assign
            .iter()
            .map(|(k, e)| {
                (
                    k.clone(),
                    e.apply(vars0.get(k).copied().unwrap_or(0.0), &vars0),
                )
            })
            .collect();
        let rel: Vec<(String, f32)> = st
            .relative
            .iter()
            .map(|(k, e)| {
                (
                    k.clone(),
                    e.apply(before.get(k).copied().unwrap_or(0.0), &vars0),
                )
            })
            .collect();
        apply_all(&on_enter, &mut self.vars);
        self.vars.extend(new_vars);
        if !rel.is_empty() {
            // Relative picture changes slide from the picture as it was.
            self.from_values = before;
            self.target_values.extend(rel);
            if self.transition_s <= 1e-4 {
                self.current_values = self.target_values.clone();
                self.tween_t = 1.0;
            } else {
                self.tween_t = 0.0;
            }
        }
    }

    /// Back to the initial state with initial variables, running its entry logic, with no tween.
    fn restart(&mut self) {
        self.reset_vars();
        let init = self.initial_state.clone();
        if !init.is_empty() {
            self.enter(&init);
            self.settle();
        }
        self.current_values = self.target_values.clone();
        self.from_values = self.current_values.clone();
        self.tween_t = 1.0;
        self.last_nav_json = None;
    }

    fn reset_vars(&mut self) {
        self.vars = self
            .var_defs
            .iter()
            .map(|(k, d)| (k.clone(), d.initial()))
            .collect();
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
                auto_nav: true,
            });
        }

        // Jump to any state (options in state-id order; the value is the index). Listed for
        // authored bars and tools such as Studio, but kept out of automatic bars.
        if self.states.len() > 1 && self.param_allowed("state") {
            params.push(ParamSpec {
                id: "state".into(),
                label: "Go to state".into(),
                kind: ParamType::Choice {
                    options: self.states.values().map(|s| s.label.clone()).collect(),
                },
                default: self
                    .states
                    .keys()
                    .position(|id| id == &self.initial_state)
                    .unwrap_or(0) as f32,
                writable: true,
                enabled: true,
                auto_nav: false,
            });
        }

        let mut actions: Vec<ActionSpec> = self
            .action_catalog
            .iter()
            .filter(|(id, _)| self.action_allowed(id))
            .map(|(id, default_label)| {
                let enabled_tr = self.enabled_transition(id);
                let enabled = enabled_tr.is_some();
                let label = enabled_tr
                    .or_else(|| {
                        cur_state
                            .and_then(|s| s.transitions.get(id))
                            .and_then(|t| t.candidates().first())
                    })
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
                enabled: self.current_state != self.initial_state || self.vars_changed(),
            });
        }

        GizmoCapabilities {
            views: vec![ViewSpec::schema(), ViewSpec::nav()],
            params,
            actions,
            readouts: [
                ReadoutSpec::text("caption", "Caption"),
                ReadoutSpec::text("state", "State"),
                ReadoutSpec::text("step", "Step"),
            ]
            .into_iter()
            .chain(
                self.var_defs
                    .iter()
                    .filter(|(_, d)| d.is_readout())
                    .map(|(id, d)| ReadoutSpec::number(id.clone(), d.label(id), d.unit())),
            )
            .collect(),
        }
    }

    fn vars_changed(&self) -> bool {
        self.var_defs
            .iter()
            .any(|(k, d)| (self.vars.get(k).copied().unwrap_or(0.0) - d.initial()).abs() > 1e-6)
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
            caption: state
                .map(|s| interpolate(&s.caption, &self.vars))
                .unwrap_or_default(),
            step_index,
            step_count: (!self.step_ids.is_empty()).then_some(self.step_ids.len()),
            step_label: step_index.and_then(|_| state.map(|s| s.label.as_str())),
            values,
            readouts: self
                .var_defs
                .iter()
                .filter(|(_, d)| d.is_readout())
                .map(|(k, _)| (k.as_str(), self.vars.get(k).copied().unwrap_or(0.0)))
                .collect(),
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
                mut states,
                vars,
                sequence,
                action_order,
                transition_s,
                phase_speed,
                params,
                actions,
            } => {
                if !states.contains_key(&initial) {
                    return Err(format!("FSM initial state `{initial}` not found in states"));
                }
                for (sid, st) in states.iter_mut() {
                    st.compile_set(sid, &vars)?;
                }
                let mut seen = BTreeSet::new();
                let mut catalog = Vec::new();
                let mut labels: BTreeMap<String, String> = BTreeMap::new();
                for (sid, st) in &states {
                    for (act_id, spec) in &st.transitions {
                        labels.entry(act_id.clone()).or_insert_with(|| {
                            spec.candidates()
                                .iter()
                                .find_map(|t| t.label.clone())
                                .unwrap_or_else(|| humanize(act_id))
                        });
                    }
                    for tr in st
                        .transitions
                        .values()
                        .flat_map(|s| s.candidates())
                        .chain(&st.after)
                        .chain(&st.always)
                    {
                        if let Some(to) = &tr.to
                            && !states.contains_key(to)
                        {
                            return Err(format!(
                                "FSM state `{sid}`: transition to unknown state `{to}`"
                            ));
                        }
                    }
                }
                if let Some(bad) = sequence.iter().find(|id| !states.contains_key(*id)) {
                    return Err(format!("FSM sequence names unknown state `{bad}`"));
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
                self.var_defs = vars;
                self.step_ids = sequence;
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
                            TransitionSpec::One(TransitionDef::goto("Prev", &steps[prev].id)),
                        );
                    }
                    if i + 1 < n || wrap {
                        let next = if i + 1 < n { i + 1 } else { 0 };
                        transitions.insert(
                            "next_step".into(),
                            TransitionSpec::One(TransitionDef::goto("Next", &steps[next].id)),
                        );
                    }
                    step_ids.push(step.id.clone());
                    let mut st = FsmStateDef::simple(
                        step.label.clone(),
                        step.caption.clone(),
                        step.values.clone(),
                    );
                    st.transitions = transitions;
                    states.insert(step.id.clone(), st);
                }
                self.initial_state = step_ids[0].clone();
                self.current_state = step_ids[0].clone();
                self.states = states;
                self.var_defs = BTreeMap::new();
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
        self.target_values = self.current_values.clone();
        self.from_values = self.current_values.clone();
        self.tween_t = 1.0;
        self.phases.clear();
        self.restart();
        Ok(())
    }

    fn capabilities_json(&self) -> Option<String> {
        Some(self.build_capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        if !self.param_allowed(name) {
            return;
        }
        if name == "state" {
            if let Some(id) = self
                .states
                .keys()
                .nth(value.round().max(0.0) as usize)
                .cloned()
            {
                self.jump_to(&id);
            }
            return;
        }
        if name != "step" || self.step_ids.is_empty() {
            return;
        }
        let idx = (value.round().max(0.0) as usize).min(self.step_ids.len() - 1);
        let target = self.step_ids[idx].clone();
        self.go_to_state(&target);
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        if name == "state" {
            return self
                .states
                .keys()
                .position(|id| id == &self.current_state)
                .map(|i| i as f32);
        }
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
            self.reset_vars();
            self.enter(&init);
            self.settle();
            self.last_nav_json = None;
            return;
        }
        if let Some(tr) = self.enabled_transition(name).cloned() {
            self.take(tr);
        }
    }

    fn step(&mut self, dt: f32) {
        self.state_time += dt.max(0.0);
        if let Some((i, tr)) = self.states.get(&self.current_state).and_then(|s| {
            s.after.iter().enumerate().find(|(i, t)| {
                !self.fired_after.contains(i)
                    && self.state_time + 1e-6 >= t.delay_s
                    && t.allowed(&self.vars)
            })
        }) {
            let tr = tr.clone();
            self.fired_after.insert(i);
            self.take(tr);
        }

        if self.tween_t < 1.0 {
            let step_dt = if self.transition_s > 1e-4 {
                dt / self.transition_s
            } else {
                1.0
            };
            self.tween_t = (self.tween_t + step_dt.max(0.0)).min(1.0);
            let target = &self.target_values;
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
            advance_phase_keys(
                kf,
                &self.current_values,
                &mut self.phases,
                dt,
                self.phase_speed,
            );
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

    const EFSM_CFG: &str = r#"{
        "initial": "idle",
        "transition_s": 0.0,
        "vars": { "n": 0, "need": { "value": 3, "label": "Needed", "readout": false }, "lit": 0 },
        "states": {
            "idle": {
                "label": "Charging",
                "caption": "{n} of {need} pulses",
                "always": [ { "guard": { "var": "n", "op": ">=", "var2": "need" }, "to": "fired" } ],
                "transitions": {
                    "pulse": { "label": "Pulse", "do": [ { "add": "n" } ] },
                    "drain": [
                        { "label": "Drain", "guard": { "var": "n", "op": ">", "value": 0 }, "do": [ { "add": "n", "value": -1 } ] }
                    ]
                }
            },
            "fired": {
                "label": "Fired",
                "caption": "Spike!",
                "on_enter": [ { "set": "lit", "value": 1 } ],
                "on_exit": [ { "set": "lit", "value": 0 }, { "set": "n", "value": 0 } ],
                "after": [ { "delay_s": 0.5, "to": "idle" } ]
            }
        }
    }"#;

    fn nav(g: &mut FsmGizmo) -> serde_json::Value {
        serde_json::from_str(&g.poll_view("nav", true).unwrap()).unwrap()
    }

    fn action_enabled(nav: &serde_json::Value, id: &str) -> bool {
        nav["capabilities"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .map(|a| a["enabled"] == true)
            .unwrap_or(false)
    }

    #[test]
    fn extended_fsm_guards_effects_timers_and_entry_exit() {
        let mut g = FsmGizmo::new();
        g.load_config(EFSM_CFG).unwrap();

        let n0 = nav(&mut g);
        assert_eq!(n0["caption"], "0 of 3 pulses");
        assert_eq!(n0["readouts"]["n"], 0.0);
        assert!(n0["readouts"].get("need").is_none());
        assert!(!action_enabled(&n0, "drain"), "guard n > 0 blocks drain");
        let readouts = n0["capabilities"]["readouts"].as_array().unwrap();
        assert!(
            readouts
                .iter()
                .any(|r| r["id"] == "n" && r["kind"] == "number")
        );

        g.action("pulse");
        g.action("pulse");
        let n2 = nav(&mut g);
        assert_eq!(n2["state_id"], "idle", "internal transitions stay put");
        assert_eq!(n2["caption"], "2 of 3 pulses");
        assert!(action_enabled(&n2, "drain"));
        g.action("drain");
        assert_eq!(nav(&mut g)["readouts"]["n"], 1.0);

        // Third and fourth pulse: the eventless guard fires once n reaches `need`.
        g.action("pulse");
        g.action("pulse");
        let nf = nav(&mut g);
        assert_eq!(nf["state_id"], "fired");
        assert_eq!(nf["readouts"]["lit"], 1.0, "on_enter ran");

        // The timed transition returns to idle; on_exit clears the counter and the light.
        g.step(0.3);
        assert_eq!(nav(&mut g)["state_id"], "fired");
        g.step(0.3);
        let ni = nav(&mut g);
        assert_eq!(ni["state_id"], "idle");
        assert_eq!(ni["readouts"]["n"], 0.0);
        assert_eq!(ni["readouts"]["lit"], 0.0);

        // Reset restores variables even without a state change.
        g.action("pulse");
        g.action("reset");
        assert_eq!(nav(&mut g)["readouts"]["n"], 0.0);
    }

    #[test]
    fn picture_keys_bound_to_variables_follow_them() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"s","transition_s":0,"vars":{"lit":0},
                "states":{"s":{"label":"S","set":{"syn_a1":"lit"},"transitions":{"on":{"do":[{"toggle":"lit"}]}}}}}"#,
        )
        .unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();
        g.action("on");
        let patch = g.poll_view("schema", true).unwrap();
        assert!(patch.contains("\"glow.opacity\":1"), "{patch}");
    }

    #[test]
    fn unknown_transition_target_is_rejected() {
        let mut g = FsmGizmo::new();
        let err = g
            .load_config(
                r#"{"initial":"a","states":{"a":{"label":"A","after":[{"delay_s":1,"to":"zz"}]}}}"#,
            )
            .unwrap_err();
        assert!(err.contains("zz"), "{err}");
    }

    #[test]
    fn graph_sequence_enables_step_slider_and_readout() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"sequence":["a","b"],"states":{
                "a":{"label":"A","transitions":{"next_step":{"to":"b"}}},
                "b":{"label":"B","transitions":{"prev_step":{"to":"a"}}}}}"#,
        )
        .unwrap();
        let caps: serde_json::Value =
            serde_json::from_str(&g.capabilities_json().unwrap()).unwrap();
        assert_eq!(caps["params"][0]["id"], "step");
        g.set_ui_value("step", 1.0);
        let nav = nav(&mut g);
        assert_eq!(nav["state_id"], "b");
        assert_eq!(nav["step_index"], 1);
        assert_eq!(nav["step_count"], 2);
        assert!(
            FsmGizmo::new()
                .load_config(r#"{"initial":"a","sequence":["zz"],"states":{"a":{"label":"A"}}}"#)
                .is_err()
        );
    }

    #[test]
    fn state_param_jumps_without_effects() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"vars":{"n":0},"states":{
                "a":{"label":"A","transitions":{"go":{"to":"b"}}},
                "b":{"label":"B","on_enter":[{"add":"n"}],"always":[{"to":"a","guard":{"var":"n","op":">=","value":5}}]}}}"#,
        )
        .unwrap();
        g.set_ui_value("state", 1.0);
        assert_eq!(g.current_state, "b");
        assert_eq!(g.vars["n"], 0.0);
        assert_eq!(g.get_ui_value("state"), Some(1.0));
        g.set_ui_value("state", 7.0);
        assert_eq!(g.current_state, "b");
        let caps = g.build_capabilities();
        let p = caps.params.iter().find(|p| p.id == "state").unwrap();
        assert!(!p.auto_nav);
        assert!(matches!(&p.kind, ParamType::Choice { options } if options == &["A", "B"]));
        assert!(caps.to_json().contains("\"auto_nav\":false"));
    }

    #[test]
    fn set_assigns_variables_on_entry_and_slides_picture_keys() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"idle","transition_s":0,"vars":{"n":0,"m":5},"states":{
                "idle":{"label":"Idle","set":{"a":0},"transitions":{"pulse":{"to":"hit"}}},
                "hit":{"label":"Hit","set":{"a":1.5,"n":"n + 1","m":"n"},"transitions":{"back":{"to":"idle"}}}}}"#,
        )
        .unwrap();
        g.action("pulse");
        assert_eq!(g.vars["n"], 1.0);
        assert_eq!(
            g.vars["m"], 0.0,
            "right-hand sides read the values from before entry"
        );
        assert_eq!(g.picture()["a"], 1.5);
        g.action("back");
        g.action("pulse");
        assert_eq!(g.vars["n"], 2.0);
        let err = g
            .load_config(r#"{"initial":"a","states":{"a":{"label":"A","set":{"k":"zz + 1"}}}}"#)
            .unwrap_err();
        assert!(err.contains("zz"), "{err}");
    }

    #[test]
    fn set_operators_on_variables_and_picture_keys() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"vars":{"n":1,"k":3},"states":{
                "a":{"label":"A","set":{"p":1},"transitions":{"go":{"to":"b"}}},
                "b":{"label":"B","set":{"n":{"op":"*=","value":"k"},"p":{"op":"+=","value":0.5},"q":{"op":"=","value":"n"}},"transitions":{"go_back":{"to":"a"}}}}}"#,
        )
        .unwrap();
        g.action("go");
        assert_eq!(g.vars["n"], 3.0);
        assert_eq!(g.picture()["p"], 1.5);
        assert_eq!(g.picture()["q"], 3.0);
        let caps = g.build_capabilities();
        let back = caps.actions.iter().find(|a| a.id == "go_back").unwrap();
        assert_eq!(back.label, "Go back");
    }
}

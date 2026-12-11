use std::collections::{BTreeMap, BTreeSet};

use gizmo_core::{
    ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use serde::{Deserialize, Serialize};

use crate::build_keyframe_state;
use crate::efsm::{Cond, Rhs, SetExpr, SetOp, SetValue, VarDef, Vars, interpolate};

/// Bound on chained eventless (`always`) transitions per event.
const MAX_CHAIN: usize = 16;

fn default_transition() -> f32 {
    0.2
}

/// One transition, `from` a state `to` a state (the same one: it is entered again, so its `set`
/// runs again). Its trigger is one of `on` (an event: a button), `after` (seconds spent in
/// `from`; fires at most once per visit) or `always` (as soon as `if` holds). Transitions from
/// one state with the same trigger are tried in list order; the first whose `if` holds is taken.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub after: Option<f32>,
    #[serde(default)]
    pub always: bool,
    /// Taken only when this holds (see [`Cond`]).
    #[serde(default, rename = "if")]
    pub cond: Option<Cond>,
    /// The button's text (for `on`).
    #[serde(default)]
    pub label: Option<String>,
}

impl Transition {
    fn allowed(&self, vars: &Vars) -> bool {
        self.cond.as_ref().is_none_or(|c| c.holds(vars))
    }

    fn check(
        &self,
        i: usize,
        states: &BTreeMap<String, FsmStateDef>,
        vars: &BTreeMap<String, VarDef>,
    ) -> Result<(), String> {
        let at = format!("FSM transition {i} ({} → {})", self.from, self.to);
        for s in [&self.from, &self.to] {
            if !states.contains_key(s) {
                return Err(format!("{at}: no state `{s}`"));
            }
        }
        let triggers = usize::from(self.on.is_some())
            + usize::from(self.after.is_some())
            + usize::from(self.always);
        if triggers != 1 {
            return Err(format!(
                "{at}: needs exactly one of `on`, `after`, `always`"
            ));
        }
        if let Some(c) = &self.cond {
            c.check().map_err(|e| format!("{at}: `if`: {e}"))?;
            let mut used = Vec::new();
            c.vars(&mut used);
            if let Some(v) = used.iter().find(|v| !vars.contains_key(**v)) {
                return Err(format!("{at}: `if` reads undeclared variable `{v}`"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FsmStateDef {
    pub label: String,
    #[serde(default)]
    pub caption: String,
    /// Where the state sits in the graph (Studio's state-machine editor; laid out if absent).
    #[serde(default)]
    pub pos: Option<[f32; 2]>,
    /// What this state sets, by name: picture keys (anything that is not a declared variable)
    /// slide to numbers or follow a variable live; variables are assigned once on entry, all
    /// right-hand sides read before any is written (so `"n": { "op": "+=", "value": 1 }` counts
    /// visits).
    #[serde(default)]
    pub set: BTreeMap<String, SetValue>,
    /// The picture values `set` gives as numbers.
    #[serde(skip)]
    values: BTreeMap<String, f32>,
    #[serde(skip)]
    assign: Vec<(String, SetExpr)>,
    #[serde(skip)]
    bound: Vec<(String, SetExpr)>,
    #[serde(skip)]
    relative: Vec<(String, SetExpr)>,
}

impl FsmStateDef {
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
struct FsmConfig {
    /// Where it starts (the first state, while it has none: empty).
    #[serde(default)]
    initial: String,
    states: BTreeMap<String, FsmStateDef>,
    #[serde(default)]
    transitions: Vec<Transition>,
    #[serde(default)]
    vars: BTreeMap<String, VarDef>,
    /// Optional ordered walk through (some) states: enables the `step` param (jump slider)
    /// and the "Step k / n" readout.
    #[serde(default)]
    sequence: Vec<String>,
    #[serde(default)]
    action_order: Vec<String>,
    #[serde(default = "default_transition")]
    transition_s: f32,
    #[serde(default)]
    params: Option<Vec<String>>,
    #[serde(default)]
    actions: Option<Vec<String>>,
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

/// A drawing's keys (keyframes JSON `keys: {name: [{coord}, …]}`) with their start values: 0,
/// within the key's range.
pub fn drawing_keys(keyframes_json: &str) -> BTreeMap<String, f32> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(keyframes_json) else {
        return BTreeMap::new();
    };
    let Some(keys) = v.get("keys").and_then(|k| k.as_object()) else {
        return BTreeMap::new();
    };
    keys.iter()
        .map(|(name, frames)| {
            let coords: Vec<f32> = frames
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.get("coord")?.as_f64().map(|c| c as f32))
                .collect();
            let lo = coords.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = coords.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let base = if lo <= hi { 0.0f32.clamp(lo, hi) } else { 0.0 };
            (name.clone(), base)
        })
        .collect()
}

/// Finite-state machine gizmo (walkthroughs are machines with a `sequence`): states set picture
/// keys and numeric `vars`; transitions are events, timed (`after`) or eventless (`always`),
/// optionally guarded (see [`crate::efsm`]).
pub struct FsmGizmo {
    var_defs: BTreeMap<String, VarDef>,
    vars: Vars,
    state_time: f32,
    fired_after: BTreeSet<usize>,
    initial_state: String,
    current_state: String,
    states: BTreeMap<String, FsmStateDef>,
    transitions: Vec<Transition>,
    step_ids: Vec<String>,
    action_catalog: Vec<(String, String)>,
    transition_s: f32,
    allowed_params: Option<Vec<String>>,
    allowed_actions: Option<Vec<String>>,

    from_values: BTreeMap<String, f32>,
    current_values: BTreeMap<String, f32>,
    /// Where the picture is sliding to: the state's values plus this visit's relative changes.
    target_values: BTreeMap<String, f32>,
    tween_t: f32,

    schema: KeyframeView,
    last_nav_json: Option<String>,
    /// The drawing's keys and where they start (0 within the key's range): readable like
    /// predefined memories before any state sets them.
    drawing_keys: BTreeMap<String, f32>,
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
            transitions: Vec::new(),
            step_ids: Vec::new(),
            action_catalog: Vec::new(),
            transition_s: 0.2,
            allowed_params: None,
            allowed_actions: None,
            from_values: BTreeMap::new(),
            current_values: BTreeMap::new(),
            target_values: BTreeMap::new(),
            tween_t: 1.0,
            schema: KeyframeView::new(),
            last_nav_json: None,
            drawing_keys: BTreeMap::new(),
        }
    }

    /// Tell the machine the drawing's keys (its keyframes JSON), before `load_config`, so
    /// conditions may read keys no state sets.
    pub fn set_drawing_keys(&mut self, keyframes_json: &str) {
        self.drawing_keys = drawing_keys(keyframes_json);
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

    /// The picture a new state builds on: where the picture is heading, with the current
    /// state's bound keys frozen at their present values. Keys keep their values until a state
    /// sets them.
    fn carried(&self) -> BTreeMap<String, f32> {
        let mut out = self.target_values.clone();
        if let Some(st) = self.states.get(&self.current_state) {
            out.extend(
                st.bound
                    .iter()
                    .map(|(k, e)| (k.clone(), e.apply(0.0, &self.vars))),
            );
        }
        out
    }

    /// What conditions, captions and right-hand sides read: the picture keys (where the picture
    /// is heading) and the memories; a memory wins over a key of the same name.
    fn scope(&self) -> Vars {
        let mut out: Vars = self.drawing_keys.clone();
        out.extend(self.carried());
        out.extend(self.vars.iter().map(|(k, v)| (k.clone(), *v)));
        out
    }

    fn go_to_state(&mut self, next_id: &str) {
        let base = self.carried();
        self.go_to_state_from(next_id, base);
    }

    /// Slide to `next_id`, whose keys are applied on top of `base`.
    fn go_to_state_from(&mut self, next_id: &str, mut base: BTreeMap<String, f32>) {
        let Some(target_state) = self.states.get(next_id) else {
            return;
        };
        if next_id == self.current_state && self.tween_t >= 1.0 {
            return;
        }
        base.extend(target_state.values.clone());
        self.from_values = self.picture();
        self.current_state = next_id.to_string();
        self.target_values = base;
        if self.transition_s <= 1e-4 {
            self.current_values = self.target_values.clone();
            self.tween_t = 1.0;
        } else {
            self.tween_t = 0.0;
        }
    }

    /// Jump straight to a state (the `state` parameter): variables are kept, no effects or
    /// eventless transitions run, and the state's timers restart. The picture keeps its keys and
    /// takes the state's keys on top, as if the state were entered from where it is now.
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
        build_keyframe_state(&self.picture())
    }

    /// The transition `action` would take now: its first candidate whose guard holds.
    fn enabled_transition(&self, action: &str) -> Option<&Transition> {
        self.transitions.iter().find(|t| {
            t.from == self.current_state && t.on.as_deref() == Some(action) && t.allowed(&self.scope())
        })
    }

    /// Take a transition (into its target, or into the same state again), then settle any
    /// eventless transitions the new variables or state enable.
    fn take(&mut self, tr: Transition) {
        self.take_one(tr);
        self.settle();
    }

    fn take_one(&mut self, tr: Transition) {
        self.enter(&tr.to);
        self.last_nav_json = None;
    }

    /// Take allowed `always` transitions of the current state until none applies
    /// (at most [`MAX_CHAIN`], so a cycle of them cannot hang the page).
    fn settle(&mut self) {
        for _ in 0..MAX_CHAIN {
            let Some(tr) = self
                .transitions
                .iter()
                .find(|t| t.from == self.current_state && t.always && t.allowed(&self.scope()))
                .cloned()
            else {
                return;
            };
            self.take_one(tr);
        }
    }

    /// Enter a state: start the value tween and apply its `set`.
    fn enter(&mut self, id: &str) {
        let before = self.picture();
        // Every right-hand side reads the memories and picture keys from before entry.
        let scope0 = self.scope();
        self.go_to_state(id);
        self.state_time = 0.0;
        self.fired_after.clear();
        let Some(st) = self.states.get(id) else {
            return;
        };
        let vars0 = scope0;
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
        self.target_values.clear();
        self.current_state.clear();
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
                        self.transitions
                            .iter()
                            .find(|t| t.from == self.current_state && t.on.as_deref() == Some(id))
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
                .map(|s| interpolate(&s.caption, &self.scope()))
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
        let FsmConfig {
            initial,
            mut states,
            transitions,
            vars,
            sequence,
            action_order,
            transition_s,
            params,
            actions,
        } = serde_json::from_str(json).map_err(|e| format!("Invalid FSM config: {e}"))?;
        if states.is_empty() {
            return Err("the machine has no states yet: add one (+ State)".into());
        }
        if !states.contains_key(&initial) {
            return Err(format!("FSM initial state `{initial}` not found in states"));
        }
        for (sid, st) in states.iter_mut() {
            st.compile_set(sid, &vars)?;
        }
        // Conditions read memories and the picture keys states set (like predefined memories).
        let mut readable = vars.clone();
        for k in self.drawing_keys.keys() {
            readable.entry(k.clone()).or_insert(VarDef::Value(0.0));
        }
        for st in states.values() {
            for k in st.set.keys() {
                readable.entry(k.clone()).or_insert(VarDef::Value(0.0));
            }
        }
        for (i, t) in transitions.iter().enumerate() {
            t.check(i, &states, &readable)?;
        }
        let mut seen = BTreeSet::new();
        let mut catalog = Vec::new();
        // An event's button text: the first label one of its transitions gives, else its id.
        let mut given: BTreeMap<String, Option<String>> = BTreeMap::new();
        for t in &transitions {
            if let Some(on) = &t.on {
                let l = given.entry(on.clone()).or_default();
                if l.is_none() {
                    *l = t.label.clone();
                }
            }
        }
        let labels: BTreeMap<String, String> = given
            .into_iter()
            .map(|(id, l)| {
                let l = l.unwrap_or_else(|| humanize(&id));
                (id, l)
            })
            .collect();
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
        self.transitions = transitions;
        self.var_defs = vars;
        self.step_ids = sequence;
        self.action_catalog = catalog;
        self.transition_s = transition_s.max(0.0);
        self.allowed_params = params;
        self.allowed_actions = actions;
        self.current_values = self
            .states
            .get(&self.current_state)
            .map(|s| s.values.clone())
            .unwrap_or_default();
        self.target_values = self.current_values.clone();
        self.from_values = self.current_values.clone();
        self.tween_t = 1.0;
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
        // The step slider shows the picture along the sequence: the base plus every step's keys
        // up to this one, so the same step always looks the same.
        let mut base = BTreeMap::new();
        for id in &self.step_ids[..idx] {
            if let Some(st) = self.states.get(id) {
                base.extend(st.values.clone());
            }
        }
        let target = self.step_ids[idx].clone();
        self.go_to_state_from(&target, base);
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
            let init = self.initial_state.clone();
            self.reset_vars();
            self.target_values.clear();
            self.current_state.clear();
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
        if let Some((i, tr)) = self.transitions.iter().enumerate().find(|(i, t)| {
            t.from == self.current_state
                && t.after.is_some_and(|s| self.state_time + 1e-6 >= s)
                && !self.fired_after.contains(i)
                && t.allowed(&self.scope())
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

    /// A walkthrough: Prev/Next along a sequence.
    const WALK_CFG: &str = r#"{
        "initial": "idle",
        "transition_s": 0.5,
        "sequence": [
            "idle",
            "fire"
        ],
        "action_order": [
            "prev_step",
            "next_step"
        ],
        "states": {
            "idle": {
                "label": "Idle",
                "caption": "Waiting",
                "set": {
                    "syn_a1": {
                        "value": 0
                    }
                }
            },
            "fire": {
                "label": "Fire",
                "caption": "Active",
                "set": {
                    "syn_a1": {
                        "value": 1
                    }
                }
            }
        },
        "transitions": [
            {
                "from": "idle",
                "to": "fire",
                "on": "next_step",
                "label": "Next"
            },
            {
                "from": "fire",
                "to": "idle",
                "on": "prev_step",
                "label": "Prev"
            }
        ]
    }"#;

    const GRAPH_CFG: &str = r#"{
        "initial": "idle",
        "transition_s": 0.0,
        "action_order": [
            "trig_a",
            "trig_b"
        ],
        "states": {
            "idle": {
                "label": "Idle",
                "caption": "Send A first",
                "set": {
                    "syn_a1": {
                        "value": 0.0
                    }
                }
            },
            "primed": {
                "label": "Primed",
                "caption": "Now send B",
                "set": {
                    "syn_a1": {
                        "value": 1.0
                    }
                }
            },
            "fired": {
                "label": "Fired",
                "caption": "Sequence detected",
                "set": {
                    "syn_a1": {
                        "value": 1.0
                    }
                }
            }
        },
        "transitions": [
            {
                "from": "idle",
                "to": "primed",
                "on": "trig_a",
                "label": "Pulse A"
            },
            {
                "from": "primed",
                "to": "fired",
                "on": "trig_b",
                "label": "Pulse B"
            }
        ]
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
    fn walkthrough_tweens_and_reports_enabled_bounds() {
        let mut g = FsmGizmo::new();
        g.load_config(WALK_CFG).unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();

        g.action("next_step");
        assert_eq!(g.get_ui_value("step"), Some(1.0));
        g.step(0.25);
        let patch = g.poll_view("schema", false).unwrap();
        assert!(patch.contains("\"glow.opacity\":\"0.500\""));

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

    /// Counting with variables: entering `count` adds a pulse; eventless transitions route on.
    const EFSM_CFG: &str = r#"{
        "initial": "idle",
        "transition_s": 0.0,
        "vars": {
            "n": 0,
            "need": {
                "value": 3,
                "label": "Needed",
                "readout": false
            },
            "lit": 0
        },
        "states": {
            "idle": {
                "label": "Charging",
                "caption": "{n} of {need} pulses"
            },
            "count": {
                "label": "Counting",
                "set": {
                    "n": {
                        "op": "+=",
                        "value": 1
                    }
                }
            },
            "drain": {
                "label": "Draining",
                "set": {
                    "n": {
                        "op": "-=",
                        "value": 1
                    }
                }
            },
            "fired": {
                "label": "Fired",
                "caption": "Spike!",
                "set": {
                    "lit": {
                        "value": 1
                    }
                }
            },
            "cool": {
                "label": "Cooling",
                "set": {
                    "lit": {
                        "value": 0
                    },
                    "n": {
                        "value": 0
                    }
                }
            }
        },
        "transitions": [
            {
                "from": "idle",
                "to": "count",
                "on": "pulse",
                "label": "Pulse"
            },
            {
                "from": "idle",
                "to": "drain",
                "on": "drain",
                "if": {
                    "op": ">",
                    "a": "n",
                    "b": 0
                },
                "label": "Drain"
            },
            {
                "from": "count",
                "to": "fired",
                "always": true,
                "if": {
                    "op": ">=",
                    "a": "n",
                    "b": "need"
                }
            },
            {
                "from": "count",
                "to": "idle",
                "always": true
            },
            {
                "from": "drain",
                "to": "idle",
                "always": true
            },
            {
                "from": "fired",
                "to": "cool",
                "after": 0.5
            },
            {
                "from": "cool",
                "to": "idle",
                "always": true
            }
        ]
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
    fn extended_fsm_guards_sets_timers_and_eventless_routing() {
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
        assert_eq!(n2["state_id"], "idle", "counting routes back");
        assert_eq!(n2["caption"], "2 of 3 pulses");
        assert!(action_enabled(&n2, "drain"));
        g.action("drain");
        assert_eq!(nav(&mut g)["readouts"]["n"], 1.0);

        // Third and fourth pulse: the eventless guard fires once n reaches `need`.
        g.action("pulse");
        g.action("pulse");
        let nf = nav(&mut g);
        assert_eq!(nf["state_id"], "fired");
        assert_eq!(nf["readouts"]["lit"], 1.0, "fired set lit");

        // The timed transition cools down: the counter and the light are cleared.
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
            r#"{"initial":"s","transition_s":0,"vars":{"lit":0},"states":{"s":{"label":"S","set":{"syn_a1":{"value":"lit"}}},"t":{"label":"T","set":{"lit":{"value":1},"syn_a1":{"value":"lit"}}}},"transitions":[{"from":"s","to":"t","on":"on"}]}"#,
        )
        .unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();
        g.action("on");
        let patch = g.poll_view("schema", true).unwrap();
        assert!(patch.contains("\"glow.opacity\":\"1.000\""), "{patch}");
    }

    #[test]
    fn unknown_transition_target_is_rejected() {
        let mut g = FsmGizmo::new();
        let err = g
            .load_config(
                r#"{"initial":"a","states":{"a":{"label":"A"}},"transitions":[{"from":"a","to":"zz","after":1}]}"#,
            )
            .unwrap_err();
        assert!(err.contains("zz"), "{err}");
    }

    #[test]
    fn graph_sequence_enables_step_slider_and_readout() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"sequence":["a","b"],"states":{"a":{"label":"A"},"b":{"label":"B"}},"transitions":[{"from":"a","to":"b","on":"next_step"},{"from":"b","to":"a","on":"prev_step"}]}"#,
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
                .load_config(r#"{"initial":"a","sequence":["zz"],"states":{"a":{"label":"A"}},"transitions":[]}"#)
                .is_err()
        );
    }

    #[test]
    fn state_param_jumps_without_effects() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"vars":{"n":0},"states":{"a":{"label":"A"},"b":{"label":"B","set":{"n":{"op":"+=","value":1}}}},"transitions":[{"from":"a","to":"b","on":"go"},{"from":"b","to":"a","always":true,"if":{"op":">=","a":"n","b":5}}]}"#,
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
            r#"{"initial":"idle","transition_s":0,"vars":{"n":0,"m":5},"states":{"idle":{"label":"Idle","set":{"a":{"value":0}}},"hit":{"label":"Hit","set":{"a":{"value":1.5},"n":{"op":"+=","value":1},"m":{"value":"n"}}}},"transitions":[{"from":"idle","to":"hit","on":"pulse"},{"from":"hit","to":"idle","on":"back"}]}"#,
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
            .load_config(
                r#"{"initial":"a","states":{"a":{"label":"A","set":{"k":{"value":"zz"}}}},"transitions":[]}"#,
            )
            .unwrap_err();
        assert!(err.contains("zz"), "{err}");
    }

    #[test]
    fn set_operators_on_variables_and_picture_keys() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"vars":{"n":1,"k":3},"states":{"a":{"label":"A","set":{"p":{"value":1}}},"b":{"label":"B","set":{"n":{"op":"*=","value":"k"},"p":{"op":"+=","value":0.5},"q":{"op":"=","value":"n"}}}},"transitions":[{"from":"a","to":"b","on":"go"},{"from":"b","to":"a","on":"go_back"}]}"#,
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

    #[test]
    fn staying_enters_the_state_again_and_old_forms_are_refused() {
        let mut g = FsmGizmo::new();
        g.load_config(
            r#"{"initial":"a","transition_s":0,"vars":{"n":0},"states":{"a":{"label":"A","set":{"n":{"op":"+=","value":1}}}},"transitions":[{"from":"a","to":"a","on":"again"}]}"#,
        )
        .unwrap();
        g.action("again");
        g.action("again");
        assert_eq!(g.vars["n"], 3.0);
        for old in [
            r#"{"steps":[{"id":"a","label":"A"}]}"#,
            r#"{"initial":"a","states":{"a":{"label":"A","values":{"k":1}}}}"#,
            r#"{"initial":"a","states":{"a":{"label":"A","on_enter":[]}}}"#,
            r#"{"initial":"a","states":{"a":{"label":"A","set":{"k":1}}},"transitions":[]}"#,
            r#"{"initial":"a","states":{"a":{"label":"A","transitions":{"x":{"do":[]}}}}}"#,
        ] {
            assert!(FsmGizmo::new().load_config(old).is_err(), "{old}");
        }
    }

    #[test]
    fn a_transition_needs_one_trigger_known_states_and_declared_variables() {
        let cfg = |t: &str| {
            format!(
                r#"{{"initial":"a","vars":{{"n":0}},"states":{{"a":{{"label":"A"}},"b":{{"label":"B"}}}},"transitions":[{t}]}}"#
            )
        };
        let ok = |t: &str| FsmGizmo::new().load_config(&cfg(t));
        assert!(ok(r#"{"from":"a","to":"b","on":"go","if":{"op":">","a":"n","b":0}}"#).is_ok());
        assert!(
            ok(r#"{"from":"a","to":"b"}"#)
                .unwrap_err()
                .contains("exactly one")
        );
        assert!(
            ok(r#"{"from":"a","to":"b","on":"go","after":1}"#)
                .unwrap_err()
                .contains("exactly one")
        );
        assert!(
            ok(r#"{"from":"a","to":"zz","on":"go"}"#)
                .unwrap_err()
                .contains("no state `zz`")
        );
        assert!(
            ok(r#"{"from":"a","to":"b","on":"go","if":"m"}"#)
                .unwrap_err()
                .contains("undeclared variable `m`")
        );
        assert!(
            ok(r#"{"from":"a","to":"b","on":"go","if":{"op":">","a":"n"}}"#)
                .unwrap_err()
                .contains("needs `b`")
        );
    }

    #[test]
    fn keys_keep_their_values_until_a_state_sets_them() {
        let cfg = r#"{
            "initial": "a",
            "transition_s": 0,
            "states": {
                "a": { "label": "A", "set": { "x": { "value": 1 } } },
                "b": { "label": "B", "set": { "y": { "value": 2 } } },
                "c": { "label": "C", "set": { "y": { "value": 3 } } }
            },
            "transitions": [
                { "from": "a", "to": "b", "on": "go", "label": "Go" },
                { "from": "b", "to": "c", "on": "go", "label": "Go" },
                { "from": "c", "to": "a", "on": "back", "label": "Back" }
            ]
        }"#;
        let mut g = FsmGizmo::new();
        g.load_config(cfg).unwrap();
        assert_eq!(g.picture().get("x"), Some(&1.0));
        g.action("go");
        g.action("go");
        assert_eq!(g.current_state, "c");
        assert_eq!(g.picture().get("x"), Some(&1.0), "x survives b and c");
        assert_eq!(g.picture().get("y"), Some(&3.0));
        g.action("back");
        assert_eq!(g.picture().get("y"), Some(&3.0), "a does not set y");
        g.action("go");
        g.action("reset");
        assert_eq!(g.current_state, "a");
        assert_eq!(g.picture().get("y"), None, "reset starts from the base");
    }

    #[test]
    fn conditions_and_captions_read_picture_keys() {
        let cfg = r#"{
            "initial": "a",
            "transition_s": 0,
            "states": {
                "a": { "label": "A", "caption": "x is {x}", "set": { "x": { "value": 1 } } },
                "b": { "label": "B", "set": { "x": { "op": "+=", "value": 1 } } },
                "done": { "label": "Done" }
            },
            "transitions": [
                { "from": "a", "to": "b", "on": "go", "label": "Go" },
                { "from": "b", "to": "done", "always": true, "if": { "op": ">=", "a": "x", "b": 2 } }
            ]
        }"#;
        let mut g = FsmGizmo::new();
        g.load_config(cfg).unwrap();
        let nav: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav["caption"], "x is 1");
        g.action("go");
        assert_eq!(g.current_state, "done", "the condition read x = 2");
        assert_eq!(g.picture().get("x"), Some(&2.0));
    }

    #[test]
    fn a_condition_may_read_a_drawing_key_no_state_sets() {
        let cfg = r#"{
            "initial": "a",
            "states": { "a": { "label": "A" }, "b": { "label": "B" } },
            "transitions": [
                { "from": "a", "to": "b", "on": "go", "label": "Go",
                  "if": { "op": "==", "a": "syn_a1", "b": 0 } }
            ]
        }"#;
        assert!(FsmGizmo::new().load_config(cfg).is_err(), "unknown without the drawing");
        let mut g = FsmGizmo::new();
        g.set_drawing_keys(SAMPLE_KF);
        g.load_config(cfg).unwrap();
        g.action("go");
        assert_eq!(g.current_state, "b", "syn_a1 starts at 0");
    }
}

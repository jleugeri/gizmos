//! What one instance provides and consumes: inputs, actions, outputs, and signal names.

use gizmo_core::{ActionSpec, GizmoCapabilities, ParamSpec, ReadoutSpec};
use serde::{Deserialize, Serialize};

/// The interface of one instance, computed from its document (a network with more neurons has
/// more inputs). Controls are built from it; bindings connect `provides` to `consumes`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Interface {
    /// Values the reader can set (sliders, toggles, choices).
    #[serde(default)]
    pub inputs: Vec<ParamSpec>,
    /// Things the reader can trigger (play, reset, next spike).
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    /// Values the gizmo shows as text or numbers.
    #[serde(default)]
    pub outputs: Vec<ReadoutSpec>,
    /// Signal names the instance produces (a trace's `n1.spike`, an engine's `v(x)`).
    #[serde(default)]
    pub provides: Vec<String>,
    /// Signal names the instance's views expect (a drawing's keyframe keys).
    #[serde(default)]
    pub consumes: Vec<String>,
}

impl Interface {
    /// Add everything from `other` (names already present are kept once).
    pub fn merge(&mut self, other: Interface) {
        fn add<T, K: PartialEq>(to: &mut Vec<T>, from: Vec<T>, key: impl Fn(&T) -> K) {
            for x in from {
                if !to.iter().any(|y| key(y) == key(&x)) {
                    to.push(x);
                }
            }
        }
        add(&mut self.inputs, other.inputs, |p| p.id.clone());
        add(&mut self.actions, other.actions, |a| a.id.clone());
        add(&mut self.outputs, other.outputs, |r| r.id.clone());
        add(&mut self.provides, other.provides, String::clone);
        add(&mut self.consumes, other.consumes, String::clone);
    }

    /// Names consumed that nothing provides.
    pub fn unbound(&self) -> Vec<&str> {
        self.consumes
            .iter()
            .filter(|c| !self.provides.contains(c))
            .map(String::as_str)
            .collect()
    }
}

impl From<GizmoCapabilities> for Interface {
    /// An engine's capabilities: params are inputs, readouts are outputs.
    fn from(c: GizmoCapabilities) -> Self {
        Self {
            inputs: c.params,
            actions: c.actions,
            outputs: c.readouts,
            ..Self::default()
        }
    }
}

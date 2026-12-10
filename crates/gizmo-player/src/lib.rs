pub mod efsm;
pub mod fsm;
pub mod fsm_graph;
pub mod inspector;
#[cfg(feature = "package")]
pub mod package;
pub mod trace_player;

use std::collections::BTreeMap;

use gizmo_keyframes::State;

pub use fsm::FsmGizmo;
pub use inspector::KeyframeInspectorGizmo;
pub use trace_player::TracePlayerGizmo;

/// A [`State`] from scalar values. Nothing here runs over time on its own: what moves by itself
/// (a current's flowing dashes) is the drawing's own animation, which values only steer.
pub fn build_keyframe_state(values: &BTreeMap<String, f32>) -> State {
    let mut st = State::new();
    for (k, &v) in values {
        st.set(k.as_str(), v);
    }
    st
}

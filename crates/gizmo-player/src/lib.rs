pub mod efsm;
pub mod fsm;
pub mod inspector;
#[cfg(feature = "package")]
pub mod package;
pub mod trace_player;

use std::collections::BTreeMap;

use gizmo_keyframes::{Keyframes, State};

pub use fsm::FsmGizmo;
pub use inspector::KeyframeInspectorGizmo;
pub use trace_player::TracePlayerGizmo;

/// Backwards-compatible alias for linear step-by-step walkthroughs.
pub type KeyframeStepperGizmo = FsmGizmo;

/// Advance any `*:phase` keys present in `kf` by integrating the corresponding base key's value
/// (e.g. CMOS current `i(Mp:d)` driving `i(Mp:d):phase` in `[-1, 1]`).
pub fn advance_phase_keys(
    kf: &Keyframes,
    values: &BTreeMap<String, f32>,
    phases: &mut BTreeMap<String, f32>,
    dt: f32,
    speed: f32,
) {
    if dt <= 0.0 || speed == 0.0 {
        return;
    }
    for key in &kf.keys {
        let Some(base_key) = key.name.strip_suffix(":phase") else {
            continue;
        };
        let cur = values.get(base_key).copied().unwrap_or(0.0);
        if cur.abs() > 0.01 {
            let entry = phases.entry(key.name.clone()).or_insert(0.0);
            let mut ph = (*entry + cur * dt * speed) % 1.0;
            if ph < -1.0 {
                ph += 2.0;
            }
            if ph > 1.0 {
                ph -= 2.0;
            }
            *entry = ph;
        }
    }
}

/// Populate a [`State`] from scalar values and integrated `*:phase` values.
pub fn build_keyframe_state(
    values: &BTreeMap<String, f32>,
    phases: &BTreeMap<String, f32>,
) -> State {
    let mut st = State::new();
    for (k, &v) in values {
        st.set(k.as_str(), v);
    }
    for (k, &ph) in phases {
        st.set(k.as_str(), ph);
    }
    st
}

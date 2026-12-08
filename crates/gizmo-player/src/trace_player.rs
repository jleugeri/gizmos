use std::collections::BTreeMap;

use gizmo_core::{
    ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use gizmo_timeline::{
    AxisMode, DragPhase, PlaybackMode, Playhead, TimelineAction, TimelineView, TraceSet,
};
use serde::{Deserialize, Serialize};

use crate::{advance_phase_keys, build_keyframe_state};

fn default_one() -> f32 {
    1.0
}

fn default_two() -> f32 {
    2.0
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
struct TracePlayerConfig {
    trace: TraceSet,
    #[serde(default)]
    channel_keys: BTreeMap<String, String>,
    #[serde(default = "default_one")]
    speed: f32,
    #[serde(default)]
    units_per_sec: Option<f32>,
    #[serde(default)]
    mode: PlaybackMode,
    #[serde(default = "default_two")]
    phase_speed: f32,
    #[serde(default = "default_true")]
    scrub: bool,
    #[serde(default = "default_true")]
    zoom: bool,
    #[serde(default)]
    edit_markers: bool,
    #[serde(default)]
    params: Option<Vec<String>>,
    #[serde(default)]
    actions: Option<Vec<String>>,
}

#[derive(Serialize)]
struct NavPatch<'a> {
    playing: bool,
    t_now: f32,
    t_min: f32,
    t_max: f32,
    unit: &'a str,
    caption: Option<&'a str>,
    values: BTreeMap<&'a str, f32>,
    capabilities: GizmoCapabilities,
}

/// Generic prerecorded waveform/event player driving a keyframed `"schema"` SVG view,
/// a read-only `"activity"` [`TimelineView`], and a `"nav"` state stream.
pub struct TracePlayerGizmo {
    trace: Option<TraceSet>,
    channel_keys: BTreeMap<String, String>,
    base_units_per_sec: f32,
    play_speed: f32,
    phase_speed: f32,
    scrub: bool,
    zoom: bool,
    edit_markers: bool,
    allowed_params: Option<Vec<String>>,
    allowed_actions: Option<Vec<String>>,

    playhead: Playhead,
    schema: KeyframeView,
    timeline: TimelineView,
    phases: BTreeMap<String, f32>,
    last_nav_json: Option<String>,
}

impl Default for TracePlayerGizmo {
    fn default() -> Self {
        Self::new()
    }
}

impl TracePlayerGizmo {
    pub fn new() -> Self {
        Self {
            trace: None,
            channel_keys: BTreeMap::new(),
            base_units_per_sec: 1.0,
            play_speed: 1.0,
            phase_speed: 2.0,
            scrub: true,
            zoom: true,
            edit_markers: false,
            allowed_params: None,
            allowed_actions: None,
            playhead: Playhead::new(0.0, 1.0, 1.0),
            schema: KeyframeView::new(),
            timeline: TimelineView::new(),
            phases: BTreeMap::new(),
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

    fn has_markers(&self) -> bool {
        self.trace.as_ref().is_some_and(|t| !t.markers.is_empty())
    }

    fn sampled_values(&self) -> BTreeMap<String, f32> {
        let mut out = BTreeMap::new();
        let Some(trace) = &self.trace else {
            return out;
        };
        for (idx, ch) in trace.channels.iter().enumerate() {
            if let Some(val) = trace.sample_at(idx, self.playhead.t) {
                let key = self
                    .channel_keys
                    .get(&ch.id)
                    .cloned()
                    .unwrap_or_else(|| ch.id.clone());
                out.insert(key, val);
            }
        }
        out
    }

    fn schema_state(&self) -> State {
        build_keyframe_state(&self.sampled_values(), &self.phases)
    }

    fn build_capabilities(&self) -> GizmoCapabilities {
        let mut params = vec![ParamSpec {
            id: "play_speed".into(),
            label: "Speed".into(),
            kind: ParamType::Float {
                min: 0.0,
                max: 3.0,
                step: Some(0.1),
                unit: "×".into(),
            },
            default: self.play_speed,
            writable: true,
            enabled: true,
            auto_nav: true,
        }];
        let mut actions = vec![
            ActionSpec {
                id: "pause".into(),
                label: "Pause".into(),
                enabled: true,
            },
            ActionSpec {
                id: "reset".into(),
                label: "Reset".into(),
                enabled: true,
            },
        ];
        if self.has_markers() {
            params.push(ParamSpec {
                id: "stop_at_markers".into(),
                label: "Stop at markers".into(),
                kind: ParamType::Bool,
                default: if self.playhead.mode == PlaybackMode::StopAtMarkers {
                    1.0
                } else {
                    0.0
                },
                writable: true,
                enabled: true,
                auto_nav: true,
            });
            actions.push(ActionSpec {
                id: "prev_marker".into(),
                label: "Prev Marker".into(),
                enabled: true,
            });
            actions.push(ActionSpec {
                id: "next_marker".into(),
                label: "Next Marker".into(),
                enabled: true,
            });
        }
        GizmoCapabilities {
            views: vec![ViewSpec::schema(), ViewSpec::activity(), ViewSpec::nav()],
            params: params
                .into_iter()
                .filter(|p| self.param_allowed(&p.id))
                .collect(),
            actions: actions
                .into_iter()
                .filter(|a| self.action_allowed(&a.id))
                .collect(),
            readouts: vec![
                ReadoutSpec::text("caption", "Caption"),
                ReadoutSpec::number("time", "Time", ""),
            ],
        }
    }

    fn poll_nav(&mut self, force: bool) -> Option<String> {
        let mut values = BTreeMap::new();
        if self.param_allowed("play_speed") {
            values.insert("play_speed", self.play_speed);
        }
        if self.has_markers()
            && self.param_allowed("stop_at_markers")
            && let Some(v) = self.playhead.get_ui_value("stop_at_markers")
        {
            values.insert("stop_at_markers", v);
        }
        let unit = self
            .trace
            .as_ref()
            .map(|t| t.time_unit.as_str())
            .unwrap_or("s");
        let eps = ((self.playhead.t_max - self.playhead.t_min) * 0.015).max(1e-5);
        let caption = self
            .playhead
            .active_marker(eps)
            .and_then(|m| m.caption.as_deref().or(Some(m.label.as_str())));
        let json = serde_json::to_string(&NavPatch {
            playing: self.playhead.playing,
            t_now: self.playhead.t,
            t_min: self.playhead.t_min,
            t_max: self.playhead.t_max,
            unit,
            caption,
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
    fn build_timeline_scene(
        trace: &TraceSet,
        scrub: bool,
        zoom: bool,
        edit_markers: bool,
    ) -> gizmo_timeline::TimelineScene {
        let t_min = trace.t_min;
        let t_max = trace.t_max.max(t_min + 1e-6);
        let mut scene = trace.to_timeline_scene(AxisMode::Finite {
            t_min,
            t_max,
            zoomable: zoom,
            pannable: zoom,
        });
        scene.playhead_draggable = scrub;
        if edit_markers {
            for m in &mut scene.marks {
                if m.id.as_deref().is_some_and(|id| id.starts_with("marker:")) {
                    m.draggable = true;
                }
            }
        }
        scene
    }
}

impl Gizmo for TracePlayerGizmo {
    fn load_config(&mut self, json: &str) -> Result<(), String> {
        let cfg: TracePlayerConfig =
            serde_json::from_str(json).map_err(|e| format!("Invalid trace-player config: {e}"))?;
        let t_min = cfg.trace.t_min;
        let t_max = cfg.trace.t_max.max(t_min + 1e-6);
        let span = (t_max - t_min).max(1e-6);
        self.base_units_per_sec = cfg.units_per_sec.unwrap_or(span / 8.0).max(1e-6);
        self.play_speed = cfg.speed.clamp(0.0, 5.0);
        self.phase_speed = cfg.phase_speed;
        self.scrub = cfg.scrub;
        self.zoom = cfg.zoom;
        self.edit_markers = cfg.edit_markers;
        self.channel_keys = cfg.channel_keys;
        self.allowed_params = cfg.params;
        self.allowed_actions = cfg.actions;

        let mut ph = Playhead::new(t_min, t_max, self.base_units_per_sec * self.play_speed);
        ph.mode = cfg.mode;
        ph.set_markers(cfg.trace.markers.clone());
        self.playhead = ph;

        let scene =
            Self::build_timeline_scene(&cfg.trace, self.scrub, self.zoom, self.edit_markers);
        self.timeline.set_scene(scene);
        self.trace = Some(cfg.trace);
        self.phases.clear();
        self.last_nav_json = None;
        Ok(())
    }

    fn capabilities_json(&self) -> Option<String> {
        Some(self.build_capabilities().to_json())
    }

    fn set_ui_value(&mut self, name: &str, value: f32) {
        if !self.param_allowed(name) {
            return;
        }
        if name == "play_speed" {
            self.play_speed = value.clamp(0.0, 5.0);
            self.playhead.speed = self.base_units_per_sec * self.play_speed;
            return;
        }
        self.playhead.set_ui_value(name, value);
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        match name {
            "play_speed" => Some(self.play_speed),
            _ => self.playhead.get_ui_value(name),
        }
    }

    fn action(&mut self, name: &str) {
        if !self.action_allowed(name) {
            return;
        }
        match name {
            "reset" => {
                self.playhead.reset();
                self.timeline.reset_zoom();
                self.phases.clear();
            }
            other => {
                self.playhead.handle_action(other);
            }
        }
    }

    fn step(&mut self, dt: f32) {
        self.playhead.step(dt);
        if self.playhead.playing
            && !self.playhead.scrubbing
            && let Some(kf) = self.schema.keyframes()
        {
            let vals = self.sampled_values();
            advance_phase_keys(kf, &vals, &mut self.phases, dt, self.phase_speed);
        }
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if view_id == "schema" {
            self.schema.configure(config)
        } else {
            Ok(None)
        }
    }

    fn view_input(&mut self, view_id: &str, input_json: &str) {
        if view_id != "activity" {
            return;
        }
        let Some(act) = self.timeline.handle_input(input_json) else {
            return;
        };
        match act {
            TimelineAction::Scrub { t, phase } => match phase {
                DragPhase::Start => self.playhead.begin_scrub(t),
                DragPhase::Move => self.playhead.scrub_to(t),
                DragPhase::End => {
                    self.playhead.scrub_to(t);
                    self.playhead.end_scrub();
                }
            },
            TimelineAction::DragMark { id, t, phase, .. } if self.edit_markers => {
                if let Some(marker_id) = id.strip_prefix("marker:")
                    && let Some(trace) = self.trace.as_mut()
                {
                    let clamped = t.clamp(trace.t_min, trace.t_max);
                    if let Some(m) = trace.markers.iter_mut().find(|m| m.id == marker_id) {
                        m.t = clamped;
                    }
                    if matches!(phase, DragPhase::Move | DragPhase::End) {
                        self.playhead.set_markers(trace.markers.clone());
                        let scene = Self::build_timeline_scene(
                            trace,
                            self.scrub,
                            self.zoom,
                            self.edit_markers,
                        );
                        self.timeline.set_scene(scene);
                    }
                }
            }
            _ => {}
        }
    }

    fn poll_view(&mut self, view_id: &str, force: bool) -> Option<String> {
        match view_id {
            "schema" => self.schema.poll(&self.schema_state(), force),
            "activity" => self.timeline.poll(self.playhead.t, force),
            "nav" => self.poll_nav(force),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_CFG: &str = r#"{
        "units_per_sec": 10.0,
        "trace": {
            "time_unit": "ms",
            "t_min": 0.0,
            "t_max": 10.0,
            "times": [0.0, 10.0],
            "channels": [
                { "id": "v(in)", "label": "Vin", "kind": "analog", "samples": [0.0, 1.0] },
                { "id": "i(Mp:d)", "label": "Imp", "kind": "analog", "samples": [1.0, 1.0] }
            ],
            "markers": [
                { "id": "mid", "label": "Mid", "t": 5.0, "stop": true, "caption": "Halfway switching point" }
            ]
        }
    }"#;

    const SAMPLE_KF: &str = r#"{
        "base": { "vin.opacity": 0.0, "flow.stroke-dashoffset": 0.0 },
        "keys": {
            "v(in)": [
                { "name": "lo", "coord": 0.0, "values": { "vin.opacity": 0.0 } },
                { "name": "hi", "coord": 1.0, "values": { "vin.opacity": 1.0 } }
            ],
            "i(Mp:d):phase": [
                { "name": "start", "coord": 0.0, "values": { "flow.stroke-dashoffset": 0.0 } },
                { "name": "fwd",   "coord": 1.0, "values": { "flow.stroke-dashoffset": -10.0 } }
            ]
        }
    }"#;

    #[test]
    fn plays_trace_drives_keyframes_and_integrates_phase() {
        let mut g = TracePlayerGizmo::new();
        g.load_config(SAMPLE_CFG).unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();

        g.step(0.25); // t = 2.5 ms -> v(in) = 0.25, phase = 0.5
        let patch = g.poll_view("schema", false).unwrap();
        assert!(patch.contains("\"vin.opacity\":0.25"));
        assert!(patch.contains("\"flow.stroke-dashoffset\":-5.0"));

        // Read-only timeline rejects drag/add/remove
        assert!(
            g.timeline
                .handle_input(r#"{"type":"drag_lane","lane":0,"t":2.0,"dt":1.0,"phase":"move"}"#)
                .is_none()
        );
        assert!(
            g.timeline
                .handle_input(r#"{"type":"add_mark","lane":0,"t":2.0}"#)
                .is_none()
        );
    }

    #[test]
    fn capabilities_reflect_markers_and_filters() {
        let mut g = TracePlayerGizmo::new();
        g.load_config(SAMPLE_CFG).unwrap();
        let caps: serde_json::Value =
            serde_json::from_str(&g.capabilities_json().unwrap()).unwrap();
        let action_ids: Vec<&str> = caps["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert!(action_ids.contains(&"next_marker"));
        assert!(action_ids.contains(&"pause"));

        g.action("next_marker");
        let nav: serde_json::Value =
            serde_json::from_str(&g.poll_view("nav", false).unwrap()).unwrap();
        assert_eq!(nav["caption"], "Halfway switching point");
    }

    #[test]
    fn markers_locked_by_default_and_movable_when_edit_markers_enabled() {
        let mut locked = TracePlayerGizmo::new();
        locked.load_config(SAMPLE_CFG).unwrap();
        assert!(
            locked
                .timeline
                .handle_input(
                    r#"{"type":"drag_mark","id":"marker:mid","t":7.0,"dt":2.0,"phase":"move"}"#
                )
                .is_none()
        );

        let mut cfg: serde_json::Value = serde_json::from_str(SAMPLE_CFG).unwrap();
        cfg["edit_markers"] = serde_json::json!(true);
        let mut editable = TracePlayerGizmo::new();
        editable.load_config(&cfg.to_string()).unwrap();
        editable.view_input(
            "activity",
            r#"{"type":"drag_mark","id":"marker:mid","t":7.5,"dt":2.5,"phase":"end"}"#,
        );
        assert!((editable.playhead.markers()[0].t - 7.5).abs() < 1e-5);
    }
}

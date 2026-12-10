use std::collections::BTreeMap;

use gizmo_core::{
    ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use gizmo_timeline::{
    AxisMode, DragPhase, PlaybackMode, Playhead, TimelineAction, TimelineView, TraceKind, TraceSet,
};
use serde::{Deserialize, Serialize};

use crate::build_keyframe_state;

fn default_one() -> f32 {
    1.0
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
    #[serde(default = "default_true")]
    scrub: bool,
    #[serde(default = "default_true")]
    zoom: bool,
    #[serde(default)]
    edit_markers: bool,
    /// Event channels readers may drag (a whole channel, or one event).
    #[serde(default)]
    drag: Vec<String>,
    /// A “Reverse” button: the draggable channels play in the opposite order.
    #[serde(default)]
    reverse: bool,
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

/// What makes the rest of a trace from its edited inputs (a simulation: the input spikes in, the
/// neuron's response out). Gets the trace as the reader edited it and the values of its knobs
/// (see [`TracePlayerGizmo::with_regenerate`]); returns the whole new trace.
pub type Regenerate = Box<dyn FnMut(&TraceSet, &BTreeMap<String, f32>) -> Result<TraceSet, String>>;

/// Generic prerecorded waveform/event player driving a keyframed `"schema"` SVG view,
/// an `"activity"` [`TimelineView`] (scrubbed; with `drag`, its event channels dragged), and a
/// `"nav"` state stream.
pub struct TracePlayerGizmo {
    trace: Option<TraceSet>,
    /// The trace as loaded (Reset goes back to it).
    base: Option<TraceSet>,
    drag: Vec<String>,
    reverse: bool,
    reversed: bool,
    /// The edited channel's events when a drag began.
    drag_from: Vec<f32>,
    regenerate: Option<Regenerate>,
    /// Sliders for what makes the trace (a simulation's parameters), and their values.
    knobs: Vec<ParamSpec>,
    knob_values: BTreeMap<String, f32>,
    channel_keys: BTreeMap<String, String>,
    base_units_per_sec: f32,
    play_speed: f32,
    scrub: bool,
    zoom: bool,
    edit_markers: bool,
    allowed_params: Option<Vec<String>>,
    allowed_actions: Option<Vec<String>>,

    playhead: Playhead,
    schema: KeyframeView,
    timeline: TimelineView,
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
            base: None,
            drag: Vec::new(),
            reverse: false,
            reversed: false,
            drag_from: Vec::new(),
            regenerate: None,
            knobs: Vec::new(),
            knob_values: BTreeMap::new(),
            channel_keys: BTreeMap::new(),
            base_units_per_sec: 1.0,
            play_speed: 1.0,
            scrub: true,
            zoom: true,
            edit_markers: false,
            allowed_params: None,
            allowed_actions: None,
            playhead: Playhead::new(0.0, 1.0, 1.0),
            schema: KeyframeView::new(),
            timeline: TimelineView::new(),
            last_nav_json: None,
        }
    }

    /// Re-make the trace after each edit by `f` (see [`Regenerate`]), and when a reader moves
    /// one of `knobs` (sliders; `f` gets their values by id).
    pub fn with_regenerate(mut self, knobs: Vec<ParamSpec>, f: Regenerate) -> Self {
        self.knob_values = knobs.iter().map(|k| (k.id.clone(), k.default)).collect();
        self.knobs = knobs;
        self.regenerate = Some(f);
        self
    }

    /// Whether readers may drag channel `idx`'s events.
    fn draggable(&self, idx: usize) -> bool {
        self.trace
            .as_ref()
            .and_then(|t| t.channels.get(idx))
            .is_some_and(|c| c.kind == TraceKind::Events && self.drag.contains(&c.id))
    }

    /// Take `edited` as the trace (re-made from it, if there is a [`Regenerate`]), keeping the
    /// playhead where it is.
    fn apply_edit(&mut self, edited: TraceSet) {
        let next = match self.regenerate.as_mut() {
            // What cannot be re-made shows as edited.
            Some(f) => f(&edited, &self.knob_values).unwrap_or(edited),
            None => edited,
        };
        let mut scene = Self::build_timeline_scene(&next, self.scrub, self.zoom, self.edit_markers);
        self.mark_draggable(&next, &mut scene);
        self.timeline.set_scene(scene);
        self.trace = Some(next);
        self.last_nav_json = None;
    }

    /// The draggable channels' lanes and events, draggable in `scene`.
    fn mark_draggable(&self, trace: &TraceSet, scene: &mut gizmo_timeline::TimelineScene) {
        let ok = |c: &gizmo_timeline::TraceChannel| {
            c.kind == TraceKind::Events && self.drag.contains(&c.id)
        };
        for (lane, c) in trace.channels.iter().enumerate() {
            if !ok(c) {
                continue;
            }
            if let Some(l) = scene.lanes.get_mut(lane) {
                l.draggable = true;
            }
            let prefix = format!("event:{lane}:");
            for m in &mut scene.marks {
                if m.id.as_deref().is_some_and(|id| id.starts_with(&prefix)) {
                    m.draggable = true;
                }
            }
        }
        if !self.drag.is_empty() {
            scene.hint = Some("Drag an event or a whole channel • Scroll to zoom".into());
        }
    }

    /// The trace with the draggable channels in the opposite order: each takes the first-event
    /// time of its mirror (the last takes the first's), its events moving with it.
    fn reversed_order(&self, trace: &TraceSet) -> TraceSet {
        let mut out = trace.clone();
        let idx: Vec<usize> = (0..trace.channels.len())
            .filter(|&i| self.draggable(i) && !trace.channels[i].events.is_empty())
            .collect();
        let first = |i: usize| {
            trace.channels[i]
                .events
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min)
        };
        // By when each starts.
        let mut order = idx.clone();
        order.sort_by(|&a, &b| first(a).total_cmp(&first(b)));
        for (k, &i) in order.iter().enumerate() {
            let mirror = order[order.len() - 1 - k];
            let shift = first(mirror) - first(i);
            for e in &mut out.channels[i].events {
                *e = (*e + shift).clamp(trace.t_min, trace.t_max);
            }
        }
        out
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
        build_keyframe_state(&self.sampled_values())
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
        params.extend(self.knobs.iter().cloned().map(|mut k| {
            k.default = self.knob_values.get(&k.id).copied().unwrap_or(k.default);
            k.auto_nav = true;
            k
        }));
        if self.reverse {
            actions.push(ActionSpec {
                id: "reverse".into(),
                label: if self.reversed {
                    "Original order"
                } else {
                    "Reverse order"
                }
                .into(),
                enabled: true,
            });
        }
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
        for (id, v) in &self.knob_values {
            if self.param_allowed(id) {
                values.insert(id.as_str(), *v);
            }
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
        self.scrub = cfg.scrub;
        self.zoom = cfg.zoom;
        self.edit_markers = cfg.edit_markers;
        self.channel_keys = cfg.channel_keys;
        self.drag = cfg.drag;
        self.reverse = cfg.reverse;
        self.reversed = false;
        self.allowed_params = cfg.params;
        self.allowed_actions = cfg.actions;

        let mut ph = Playhead::new(t_min, t_max, self.base_units_per_sec * self.play_speed);
        ph.mode = cfg.mode;
        ph.set_markers(cfg.trace.markers.clone());
        self.playhead = ph;

        let mut scene =
            Self::build_timeline_scene(&cfg.trace, self.scrub, self.zoom, self.edit_markers);
        self.mark_draggable(&cfg.trace, &mut scene);
        self.timeline.set_scene(scene);
        self.base = Some(cfg.trace.clone());
        self.trace = Some(cfg.trace);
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
        if let Some(k) = self.knobs.iter().find(|k| k.id == name) {
            let value = match &k.kind {
                ParamType::Float { min, max, .. } => value.clamp(*min, *max),
                _ => value,
            };
            if self.knob_values.get(name) != Some(&value) {
                self.knob_values.insert(name.to_string(), value);
                // Made again with the new value, from the trace as it is (edits stay).
                if let Some(t) = self.trace.clone() {
                    self.apply_edit(t);
                }
            }
            return;
        }
        self.playhead.set_ui_value(name, value);
    }

    fn get_ui_value(&self, name: &str) -> Option<f32> {
        match name {
            "play_speed" => Some(self.play_speed),
            _ => self
                .knob_values
                .get(name)
                .copied()
                .or_else(|| self.playhead.get_ui_value(name)),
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
                // Edits go too: the trace as loaded, and the knobs as they were.
                let knobs_moved = self
                    .knobs
                    .iter()
                    .any(|k| self.knob_values.get(&k.id) != Some(&k.default));
                if self.reversed || knobs_moved || self.trace != self.base {
                    self.reversed = false;
                    self.knob_values = self
                        .knobs
                        .iter()
                        .map(|k| (k.id.clone(), k.default))
                        .collect();
                    if let Some(base) = self.base.clone() {
                        let mut scene = Self::build_timeline_scene(
                            &base,
                            self.scrub,
                            self.zoom,
                            self.edit_markers,
                        );
                        self.mark_draggable(&base, &mut scene);
                        self.timeline.set_scene(scene);
                        self.trace = Some(base);
                        self.last_nav_json = None;
                    }
                }
            }
            "reverse" if self.reverse => {
                if let Some(t) = self.trace.clone() {
                    self.reversed = !self.reversed;
                    let next = self.reversed_order(&t);
                    self.apply_edit(next);
                }
            }
            other => {
                self.playhead.handle_action(other);
            }
        }
    }

    fn step(&mut self, dt: f32) {
        self.playhead.step(dt);
    }

    fn configure_view(&mut self, view_id: &str, config: &str) -> Result<Option<String>, String> {
        if view_id == "schema" {
            self.schema.configure(config)
        } else {
            Ok(None)
        }
    }

    fn set_regenerate(
        &mut self,
        block: &str,
        knobs: Vec<ParamSpec>,
        mut f: gizmo_core::Regenerate,
    ) {
        // The trace generated (a simulation): re-made from the reader's edit of it.
        if block == "/trace" {
            self.knob_values = knobs.iter().map(|k| (k.id.clone(), k.default)).collect();
            self.knobs = knobs;
            self.last_nav_json = None;
            self.regenerate = Some(Box::new(
                move |t: &TraceSet, knobs: &BTreeMap<String, f32>| {
                    let v = serde_json::to_value(t).map_err(|e| e.to_string())?;
                    serde_json::from_value(f(&v, knobs)?).map_err(|e| e.to_string())
                },
            ));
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
            TimelineAction::DragLane {
                lane, dt, phase, ..
            } if self.draggable(lane) => {
                let Some(mut t) = self.trace.clone() else {
                    return;
                };
                if phase == DragPhase::Start {
                    self.drag_from = t.channels[lane].events.clone();
                    return;
                }
                let (lo, hi) = (t.t_min, t.t_max);
                t.channels[lane].events = self
                    .drag_from
                    .iter()
                    .map(|&e| (e + dt).clamp(lo, hi))
                    .collect();
                if phase == DragPhase::End {
                    t.channels[lane].events.sort_by(f32::total_cmp);
                }
                self.apply_edit(t);
            }
            TimelineAction::DragMark { id, dt, phase, .. } if id.starts_with("event:") => {
                let mut parts = id["event:".len()..]
                    .split(':')
                    .map(|x| x.parse::<usize>().ok());
                let (Some(Some(lane)), Some(Some(k))) = (parts.next(), parts.next()) else {
                    return;
                };
                if !self.draggable(lane) {
                    return;
                }
                let Some(mut t) = self.trace.clone() else {
                    return;
                };
                if k >= t.channels[lane].events.len() {
                    return;
                }
                if phase == DragPhase::Start {
                    self.drag_from = t.channels[lane].events.clone();
                    return;
                }
                let Some(&from) = self.drag_from.get(k) else {
                    return;
                };
                t.channels[lane].events[k] = (from + dt).clamp(t.t_min, t.t_max);
                if phase == DragPhase::End {
                    t.channels[lane].events.sort_by(f32::total_cmp);
                }
                self.apply_edit(t);
            }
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
        "base": { "vin.opacity": 0.0, "flow-run.to": 0.0 },
        "keys": {
            "v(in)": [
                { "name": "lo", "coord": 0.0, "values": { "vin.opacity": 0.0 } },
                { "name": "hi", "coord": 1.0, "values": { "vin.opacity": 1.0 } }
            ],
            "i(Mp:d)": [
                { "name": "zero", "coord": 0.0, "values": { "flow-run.to": 0.0 } },
                { "name": "fwd",  "coord": 1.0, "values": { "flow-run.to": -20.0 } }
            ]
        }
    }"#;

    const EVENTS_CFG: &str = r#"{
        "drag": ["a", "b"],
        "reverse": true,
        "trace": {
            "time_unit": "ms", "t_min": 0.0, "t_max": 100.0, "times": [0.0, 100.0],
            "channels": [
                { "id": "a", "label": "A", "kind": "events", "events": [10.0, 12.0] },
                { "id": "b", "label": "B", "kind": "events", "events": [30.0] },
                { "id": "out", "label": "Out", "kind": "events", "events": [] }
            ]
        }
    }"#;

    fn events(g: &TracePlayerGizmo, ch: usize) -> Vec<f32> {
        g.trace.as_ref().unwrap().channels[ch].events.clone()
    }

    #[test]
    fn readers_drag_events_and_reverse_their_order_and_the_trace_is_remade() {
        // The rest of the trace is made from the inputs: `out` fires `delay` (a knob, 5 ms)
        // after the last input.
        let made = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = made.clone();
        let delay = ParamSpec {
            id: "delay".into(),
            label: "Delay".into(),
            kind: ParamType::Float {
                min: 1.0,
                max: 20.0,
                step: Some(1.0),
                unit: "ms".into(),
            },
            default: 5.0,
            writable: true,
            enabled: true,
            auto_nav: true,
        };
        let mut g = TracePlayerGizmo::new().with_regenerate(
            vec![delay],
            Box::new(move |t: &TraceSet, knobs: &BTreeMap<String, f32>| {
                count.set(count.get() + 1);
                let mut t = t.clone();
                let last = t.channels[..2]
                    .iter()
                    .flat_map(|c| c.events.iter().copied())
                    .fold(0.0, f32::max);
                t.channels[2].events = vec![last + knobs["delay"]];
                Ok(t)
            }),
        );
        g.load_config(EVENTS_CFG).unwrap();
        // The input lanes and their events are draggable, the output's are not.
        let scene: serde_json::Value =
            serde_json::from_str(&g.poll_view("activity", true).unwrap()).unwrap();
        let lanes = scene["scene"]["lanes"].as_array().unwrap();
        assert_eq!(
            lanes
                .iter()
                .map(|l| l["draggable"] == true)
                .collect::<Vec<_>>(),
            [true, true, false]
        );

        // A whole channel moves, then one event.
        let drag = |g: &mut TracePlayerGizmo, kind: &str, what: &str, dt: f32| {
            for phase in ["start", "move", "end"] {
                g.view_input(
                    "activity",
                    &format!(r#"{{"type":"{kind}",{what},"t":0,"dt":{dt},"phase":"{phase}"}}"#),
                );
            }
        };
        drag(&mut g, "drag_lane", r#""lane":0"#, 5.0);
        assert_eq!(events(&g, 0), [15.0, 17.0]);
        assert_eq!(events(&g, 2), [35.0], "remade from the moved inputs");
        drag(&mut g, "drag_mark", r#""id":"event:1:0""#, 20.0);
        assert_eq!(events(&g, 1), [50.0]);
        assert_eq!(events(&g, 2), [55.0]);
        // The output can't be dragged.
        drag(&mut g, "drag_lane", r#""lane":2"#, 5.0);
        assert_eq!(events(&g, 2), [55.0]);
        assert!(made.get() >= 4);

        // Reverse: B (from 50) first, then A (from 15), each keeping its shape.
        g.action("reverse");
        assert_eq!(events(&g, 1), [15.0]);
        assert_eq!(events(&g, 0), [50.0, 52.0]);
        let caps = g.capabilities_json().unwrap();
        assert!(caps.contains("Original order"));
        // The knob is a slider; moving it makes the trace again.
        assert!(caps.contains("\"delay\""));
        g.set_ui_value("delay", 10.0);
        assert_eq!(events(&g, 2), [62.0]);
        assert_eq!(g.get_ui_value("delay"), Some(10.0));
        // Reset: the trace as loaded.
        g.action("reset");
        assert_eq!(events(&g, 0), [10.0, 12.0]);
        assert_eq!(events(&g, 1), [30.0]);
        assert_eq!(g.get_ui_value("delay"), Some(5.0), "the knob as it was");
        // An event reads as 1 just after it, else 0.
        let i = g.trace.as_ref().unwrap();
        assert_eq!(i.sample_at(0, 10.5), Some(1.0));
        assert_eq!(i.sample_at(0, 20.0), Some(0.0));
    }

    #[test]
    fn plays_trace_and_drives_keyframes() {
        let mut g = TracePlayerGizmo::new();
        g.load_config(SAMPLE_CFG).unwrap();
        g.configure_view("schema", SAMPLE_KF).unwrap();

        g.step(0.25); // t = 2.5 ms -> v(in) = 0.25; i(Mp:d) = 1 sets the flow's speed
        let patch = g.poll_view("schema", false).unwrap();
        assert!(patch.contains("\"vin.opacity\":\"0.250\""));
        assert!(patch.contains("\"flow-run.to\":\"-20.000\""), "{patch}");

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

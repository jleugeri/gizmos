use std::collections::BTreeMap;

use gizmo_core::{
    ActionSpec, Gizmo, GizmoCapabilities, ParamSpec, ParamType, ReadoutSpec, ViewSpec,
};
use gizmo_keyframes::{KeyframeView, State};
use gizmo_timeline::{
    AxisMode, DragPhase, PlaybackMode, Playhead, TimelineAction, TimelineView, TraceChannel,
    TraceLook, TraceSet,
};
use serde::{Deserialize, Serialize};

use crate::build_keyframe_state;

fn default_one() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

/// `[a, b]` moved by `dt`, kept whole within `[lo, hi]`.
fn shift_span([a, b]: [f32; 2], dt: f32, lo: f32, hi: f32) -> [f32; 2] {
    let d = dt.clamp(lo - a, hi - b);
    [a + d, b + d]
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
    /// How channels look and what readers may drag of them.
    #[serde(default)]
    channels: Vec<ChannelOptions>,
    /// A “Reverse” button: the draggable channels play in the opposite order.
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    params: Option<Vec<String>>,
    #[serde(default)]
    actions: Option<Vec<String>>,
}

/// How a channel of events or intervals looks, and what of it readers may drag (in the page
/// only; not saved). A trace made from it (a simulation) is made again after each drag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "package", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct ChannelOptions {
    /// The channel (its id).
    #[cfg_attr(feature = "package", schemars(title = "Channel"))]
    pub id: String,
    /// Intervals as filled bars.
    #[cfg_attr(feature = "package", schemars(title = "Bars"))]
    pub fill: bool,
    /// Arrows: up at an event or where an interval starts, down where it ends.
    #[cfg_attr(feature = "package", schemars(title = "Arrows"))]
    pub arrows: bool,
    /// The 0 line between events or intervals (the channel as a 0/1 signal).
    #[cfg_attr(feature = "package", schemars(title = "Line at 0"))]
    pub baseline: bool,
    /// Readers drag one edge: an event, or where an interval starts or ends.
    #[cfg_attr(feature = "package", schemars(title = "Drag an edge"))]
    pub drag_edges: bool,
    /// Readers drag one pulse: an event, or an interval (both its edges).
    #[cfg_attr(feature = "package", schemars(title = "Drag a pulse"))]
    pub drag_pulses: bool,
    /// Readers drag the whole channel.
    #[cfg_attr(feature = "package", schemars(title = "Drag all of it"))]
    pub drag_trace: bool,
}

impl Default for ChannelOptions {
    fn default() -> Self {
        Self {
            id: String::new(),
            fill: true,
            arrows: false,
            baseline: false,
            drag_edges: false,
            drag_pulses: false,
            drag_trace: false,
        }
    }
}

impl ChannelOptions {
    fn drags(&self) -> bool {
        self.drag_edges || self.drag_pulses || self.drag_trace
    }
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
    channels: Vec<ChannelOptions>,
    reverse: bool,
    reversed: bool,
    /// The edited channel when a drag began.
    drag_from: Option<TraceChannel>,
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
            channels: Vec::new(),
            reverse: false,
            reversed: false,
            drag_from: None,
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

    /// The options of channel `idx` (by its id), if it is timed (events or intervals).
    fn options(&self, idx: usize) -> Option<&ChannelOptions> {
        let c = self.trace.as_ref()?.channels.get(idx)?;
        if !c.is_timed() {
            return None;
        }
        self.channels.iter().find(|o| o.id == c.id)
    }

    /// Whether readers may drag anything of channel `idx`.
    fn draggable(&self, idx: usize) -> bool {
        self.options(idx).is_some_and(ChannelOptions::drags)
    }

    /// `trace` with each channel's look from its options.
    fn styled(&self, mut trace: TraceSet) -> TraceSet {
        for c in &mut trace.channels {
            if let Some(o) = self.channels.iter().find(|o| o.id == c.id) {
                c.look = TraceLook {
                    fill: Some(o.fill),
                    arrows: Some(o.arrows),
                    baseline: Some(o.baseline),
                };
            }
        }
        trace
    }

    /// Take `edited` as the trace (re-made from it, if there is a [`Regenerate`]), keeping the
    /// playhead where it is.
    fn apply_edit(&mut self, edited: TraceSet) {
        let next = match self.regenerate.as_mut() {
            // What cannot be re-made shows as edited.
            Some(f) => f(&edited, &self.knob_values).unwrap_or(edited),
            None => edited,
        };
        self.show(self.styled(next));
    }

    /// Show `trace` (styled) on the timeline.
    fn show(&mut self, trace: TraceSet) {
        let mut scene =
            Self::build_timeline_scene(&trace, self.scrub, self.zoom, self.edit_markers);
        self.mark_draggable(&trace, &mut scene);
        self.timeline.set_scene(scene);
        self.trace = Some(trace);
        self.last_nav_json = None;
    }

    /// What readers may drag of each channel, draggable in `scene`.
    fn mark_draggable(&self, trace: &TraceSet, scene: &mut gizmo_timeline::TimelineScene) {
        let mut hints = Vec::new();
        for (lane, c) in trace.channels.iter().enumerate() {
            let Some(o) = self
                .channels
                .iter()
                .find(|o| o.id == c.id)
                .filter(|_| c.is_timed())
            else {
                continue;
            };
            if let Some(l) = scene.lanes.get_mut(lane) {
                l.draggable = o.drag_trace;
            }
            for m in &mut scene.marks {
                let Some(id) = m.id.as_deref() else { continue };
                let mut parts = id.split(':');
                let (kind, of) = (
                    parts.next(),
                    parts.next().and_then(|x| x.parse::<usize>().ok()),
                );
                if of != Some(lane) {
                    continue;
                }
                m.draggable = match kind {
                    Some("event") => o.drag_edges || o.drag_pulses,
                    Some("span") => o.drag_pulses,
                    Some("edge") => o.drag_edges,
                    _ => m.draggable,
                };
            }
            for (on, what) in [
                (o.drag_edges, "an edge"),
                (o.drag_pulses, "a pulse"),
                (o.drag_trace, "a whole channel"),
            ] {
                if on && !hints.contains(&what) {
                    hints.push(what);
                }
            }
        }
        if !hints.is_empty() {
            scene.hint = Some(format!("Drag {} • Scroll to zoom", hints.join(", ")));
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
    /// A drag of channel `lane`: at its start, keep the channel as it is; then `edit` it (from
    /// the kept one, within the trace) and show the result (made again from it, if it is made).
    fn drag_channel(
        &mut self,
        lane: usize,
        phase: DragPhase,
        edit: impl FnOnce(&mut TraceChannel, &TraceChannel, f32, f32),
    ) {
        let Some(mut t) = self.trace.clone() else {
            return;
        };
        let Some(c) = t.channels.get_mut(lane) else {
            return;
        };
        if phase == DragPhase::Start {
            self.drag_from = Some(c.clone());
            return;
        }
        let Some(from) = self.drag_from.clone() else {
            return;
        };
        let (lo, hi) = (t.t_min, t.t_max);
        edit(c, &from, lo, hi);
        if phase == DragPhase::End {
            c.events.sort_by(f32::total_cmp);
            c.spans.sort_by(|x, y| x[0].total_cmp(&y[0]));
            self.drag_from = None;
        }
        self.apply_edit(t);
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
        self.channels = cfg.channels;
        self.reverse = cfg.reverse;
        self.reversed = false;
        self.allowed_params = cfg.params;
        self.allowed_actions = cfg.actions;

        let mut ph = Playhead::new(t_min, t_max, self.base_units_per_sec * self.play_speed);
        ph.mode = cfg.mode;
        ph.set_markers(cfg.trace.markers.clone());
        self.playhead = ph;

        // (Its options apply to the trace before it shows.)
        self.trace = Some(cfg.trace.clone());
        let trace = self.styled(cfg.trace);
        self.base = Some(trace.clone());
        self.show(trace);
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
                        self.show(base);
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
            } if self.options(lane).is_some_and(|o| o.drag_trace) => {
                self.drag_channel(lane, phase, |c, from, lo, hi| {
                    c.events = from
                        .events
                        .iter()
                        .map(|&e| (e + dt).clamp(lo, hi))
                        .collect();
                    c.spans = from
                        .spans
                        .iter()
                        .map(|&[a, b]| shift_span([a, b], dt, lo, hi))
                        .collect();
                });
            }
            TimelineAction::DragMark { id, dt, phase, .. }
                if id.starts_with("event:")
                    || id.starts_with("span:")
                    || id.starts_with("edge:") =>
            {
                let mut parts = id.split(':');
                let kind = parts.next().unwrap_or_default().to_string();
                let mut num = || parts.next().and_then(|x| x.parse::<usize>().ok());
                let (Some(lane), Some(k)) = (num(), num()) else {
                    return;
                };
                let end = num();
                let Some(o) = self.options(lane).cloned() else {
                    return;
                };
                match kind.as_str() {
                    "event" if o.drag_edges || o.drag_pulses => {
                        self.drag_channel(lane, phase, |c, from, lo, hi| {
                            if let (Some(e), Some(&f)) = (c.events.get_mut(k), from.events.get(k)) {
                                *e = (f + dt).clamp(lo, hi);
                            }
                        });
                    }
                    "span" if o.drag_pulses => {
                        self.drag_channel(lane, phase, |c, from, lo, hi| {
                            if let (Some(s), Some(&f)) = (c.spans.get_mut(k), from.spans.get(k)) {
                                *s = shift_span(f, dt, lo, hi);
                            }
                        });
                    }
                    "edge" if o.drag_edges => {
                        // An edge stays on its side of the other (a short interval at least).
                        self.drag_channel(lane, phase, |c, from, lo, hi| {
                            let (Some(s), Some(&[a, b])) = (c.spans.get_mut(k), from.spans.get(k))
                            else {
                                return;
                            };
                            let min = (hi - lo) * 0.002;
                            if end == Some(0) {
                                s[0] = (a + dt).clamp(lo, b - min);
                            } else {
                                s[1] = (b + dt).clamp(a + min, hi);
                            }
                        });
                    }
                    _ => {}
                }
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
        "channels": [
            { "id": "a", "drag_edges": true, "drag_trace": true },
            { "id": "b", "drag_edges": true, "drag_trace": true }
        ],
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

    /// An interval channel: bars with arrows; its edges and its pulses dragged, not all of it.
    #[test]
    fn readers_drag_an_intervals_edge_or_pulse_as_allowed() {
        let cfg = r#"{
            "trace": { "time_unit": "ms", "t_min": 0, "t_max": 100, "times": [],
              "channels": [{ "id": "p", "label": "P", "kind": "intervals", "spans": [[10, 20]] }] },
            "channels": [{ "id": "p", "arrows": true, "drag_edges": true, "drag_pulses": true }]
        }"#;
        let mut g = TracePlayerGizmo::new();
        g.load_config(cfg).unwrap();
        let scene: serde_json::Value =
            serde_json::from_str(&g.poll_view("activity", true).unwrap()).unwrap();
        let marks = scene["scene"]["marks"].as_array().unwrap();
        let drags = |prefix: &str| {
            marks
                .iter()
                .filter(|m| m["id"].as_str().unwrap().starts_with(prefix))
                .all(|m| m["draggable"] == true)
        };
        assert!(drags("span:") && drags("edge:"));
        assert!(
            marks
                .iter()
                .any(|m| m["kind"] == "arrow" && m["up"] == false)
        );
        assert_eq!(
            scene["scene"]["lanes"][0]["draggable"], false,
            "not all of it"
        );
        let drag = |g: &mut TracePlayerGizmo, what: &str, dt: f32| {
            for phase in ["start", "move", "end"] {
                g.view_input(
                    "activity",
                    &format!(
                        r#"{{"type":"{}","{what},"t":0,"dt":{dt},"phase":"{phase}"}}"#,
                        if what.starts_with("id") {
                            "drag_mark"
                        } else {
                            "drag_lane"
                        }
                    ),
                );
            }
        };
        let spans = |g: &TracePlayerGizmo| g.trace.as_ref().unwrap().channels[0].spans.clone();
        drag(&mut g, r#"id":"edge:0:0:1""#, 5.0);
        assert_eq!(spans(&g), [[10.0, 25.0]], "its end moved");
        drag(&mut g, r#"id":"span:0:0""#, 10.0);
        assert_eq!(spans(&g), [[20.0, 35.0]], "the whole pulse moved");
        drag(&mut g, r#"id":"edge:0:0:0""#, 50.0);
        assert!(spans(&g)[0][0] < 35.0, "a start stays before its end");
        drag(&mut g, r#"lane":0"#, 10.0);
        assert!(spans(&g)[0][1] == 35.0, "the channel as a whole stays");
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

use serde::{Deserialize, Serialize};

/// Time-axis behavior for a timeline view.
///
/// - `Finite`: displays `[t_min, t_max]` (or a zoomed/panned sub-window) and moves the playhead marker.
/// - `Rolling`: freezes the playhead marker at `anchor_x` (default `0.5`) and slides the time axis
///   and tick annotations underneath.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AxisMode {
    Finite {
        t_min: f32,
        t_max: f32,
        #[serde(default)]
        zoomable: bool,
        #[serde(default)]
        pannable: bool,
    },
    Rolling {
        window: f32,
        #[serde(default = "default_anchor_x")]
        anchor_x: f32,
    },
}

fn default_anchor_x() -> f32 {
    0.5
}

impl Default for AxisMode {
    fn default() -> Self {
        Self::Finite {
            t_min: 0.0,
            t_max: 500.0,
            zoomable: false,
            pannable: false,
        }
    }
}

/// Time axis metadata and mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineAxis {
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub mode: AxisMode,
}

impl Default for TimelineAxis {
    fn default() -> Self {
        Self {
            unit: "ms".into(),
            label: "Time (ms)".into(),
            mode: AxisMode::default(),
        }
    }
}

/// One horizontal lane in a timeline view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineLane {
    pub id: String,
    pub label: String,
    #[serde(default = "default_lane_color")]
    pub color: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_tint: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_range: Option<[f32; 2]>,
    #[serde(default)]
    pub draggable: bool,
    #[serde(default)]
    pub creatable: bool,
    #[serde(default)]
    pub separator_before: bool,
    #[serde(default = "default_highlight_opacity")]
    pub highlight_opacity: f32,
}

fn default_lane_color() -> [f32; 4] {
    [0.2, 0.45, 0.9, 1.0]
}

fn default_highlight_opacity() -> f32 {
    0.16
}

/// Vertical span for [`MarkKind::VLine`] and [`MarkKind::Span`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum VLineSpan {
    SingleLane { lane: usize },
    LaneRange { from: usize, to: usize },
    AllLanes,
}

/// Visual representation of a mark on a timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkKind {
    /// Rounded rectangle pulse in a single lane (`[t_start, t_end]`).
    Pulse {
        lane: usize,
        t_start: f32,
        t_end: f32,
        #[serde(default = "default_rx")]
        rx: f32,
        #[serde(default = "default_height_frac")]
        height_frac: f32,
        fill: [f32; 4],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<[f32; 4]>,
        #[serde(default = "default_stroke_width")]
        stroke_width: f32,
    },
    /// Vertical event/marker line across one lane, a range of lanes, or all lanes.
    #[serde(rename = "vline")]
    VLine {
        t: f32,
        span: VLineSpan,
        color: [f32; 4],
        #[serde(default = "default_vline_width")]
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dash: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        badge: Option<String>,
    },
    /// Continuous or stepped waveform series in a lane.
    Series {
        lane: usize,
        #[serde(default)]
        times: Vec<f32>,
        #[serde(default)]
        values: Vec<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y_range: Option<[f32; 2]>,
        color: [f32; 4],
        #[serde(default = "default_series_width")]
        width: f32,
        #[serde(default)]
        step: bool,
        /// Optional `view_buffer_f32` channel prefix (`<channel>.t` / `<channel>.y`) for large traces.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        buffer_channel: Option<String>,
    },
    /// Shaded vertical interval `[t_start, t_end]` across lanes.
    Span {
        t_start: f32,
        t_end: f32,
        span: VLineSpan,
        fill: [f32; 4],
    },
    /// An arrow in a lane at `t`: up (an event, where an interval starts) or down (where it
    /// ends).
    Arrow {
        lane: usize,
        t: f32,
        up: bool,
        color: [f32; 4],
        #[serde(default = "default_vline_width")]
        width: f32,
    },
    /// Single `(t, y)` sample dot in a lane.
    Point {
        lane: usize,
        t: f32,
        y: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y_range: Option<[f32; 2]>,
        #[serde(default = "default_point_radius")]
        radius: f32,
        fill: [f32; 4],
    },
}

fn default_rx() -> f32 {
    3.0
}
fn default_height_frac() -> f32 {
    0.66
}
fn default_stroke_width() -> f32 {
    1.2
}
fn default_vline_width() -> f32 {
    2.0
}
fn default_series_width() -> f32 {
    1.75
}
fn default_point_radius() -> f32 {
    3.0
}

/// One typed mark with optional ID and drag/remove capabilities.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineMark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub draggable: bool,
    #[serde(default)]
    pub removable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(flatten)]
    pub kind: MarkKind,
}

impl TimelineMark {
    pub fn new(kind: MarkKind) -> Self {
        Self {
            id: None,
            draggable: false,
            removable: false,
            label: None,
            kind,
        }
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn removable(mut self, removable: bool) -> Self {
        self.removable = removable;
        self
    }
}

/// Retained scene description for a timeline view (re-sent only when `scene_rev` changes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineScene {
    pub lanes: Vec<TimelineLane>,
    pub marks: Vec<TimelineMark>,
    pub axis: TimelineAxis,
    #[serde(default = "default_playhead_draggable")]
    pub playhead_draggable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default = "default_playhead_color")]
    pub playhead_color: [f32; 4],
}

fn default_playhead_draggable() -> bool {
    true
}

fn default_playhead_color() -> [f32; 4] {
    [0.863, 0.149, 0.149, 1.0]
}

impl Default for TimelineScene {
    fn default() -> Self {
        Self {
            lanes: Vec::new(),
            marks: Vec::new(),
            axis: TimelineAxis::default(),
            playhead_draggable: true,
            hint: None,
            playhead_color: default_playhead_color(),
        }
    }
}

/// Lightweight per-frame viewport & cursor state for a timeline view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimelineFrame {
    pub scene_rev: u64,
    pub t_now: f32,
    pub view_min: f32,
    pub view_max: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_lane: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_lane: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_mark: Option<String>,
}

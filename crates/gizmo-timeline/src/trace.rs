use serde::{Deserialize, Serialize};

use crate::playhead::StopMarker;
use crate::scene::{
    AxisMode, MarkKind, TimelineAxis, TimelineLane, TimelineMark, TimelineScene, VLineSpan,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceKind {
    #[default]
    Analog,
    Digital,
    /// Events at times (`events`; spikes, requests), not samples: sampled as 1 for a short
    /// pulse after each event, else 0; drawn as ticks (or up arrows).
    Events,
    /// On/off intervals (`spans`; a plateau, a gate held open): sampled as 1 inside one, else
    /// 0; drawn as filled bars (and/or arrows at their edges, a line at 0 between them).
    Intervals,
}

/// How a channel of events or intervals is drawn (each unset: the kind's default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceLook {
    /// Intervals as filled bars (default: yes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
    /// Arrows: up at an event or where an interval starts, down where it ends (default: no;
    /// events show as ticks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrows: Option<bool>,
    /// The 0 line between events or intervals: the channel as a 0/1 signal (default: no).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<bool>,
}

impl TraceLook {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn fill(&self) -> bool {
        self.fill.unwrap_or(true)
    }
    pub fn arrows(&self) -> bool {
        self.arrows.unwrap_or(false)
    }
    pub fn baseline(&self) -> bool {
        self.baseline.unwrap_or(false)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceChannel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub kind: TraceKind,
    #[serde(default = "default_color")]
    pub color: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_range: Option<[f32; 2]>,
    /// Sampled values, one per `times` (not for `Events`).
    #[serde(default)]
    pub samples: Vec<f32>,
    /// Event times (`Events` only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<f32>,
    /// On/off intervals, `[on, off]` each (`Intervals` only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<[f32; 2]>,
    /// How its events or intervals are drawn.
    #[serde(default, skip_serializing_if = "TraceLook::is_default")]
    pub look: TraceLook,
}

impl TraceChannel {
    /// Whether it holds times (events or intervals) rather than samples.
    pub fn is_timed(&self) -> bool {
        matches!(self.kind, TraceKind::Events | TraceKind::Intervals)
    }
}

fn default_color() -> [f32; 4] {
    [0.149, 0.388, 0.922, 1.0]
}

/// Offline-converted or recorded multi-channel time-series trace asset (`.trace.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceSet {
    #[serde(default = "default_unit")]
    pub time_unit: String,
    pub t_min: f32,
    pub t_max: f32,
    pub times: Vec<f32>,
    pub channels: Vec<TraceChannel>,
    #[serde(default)]
    pub markers: Vec<StopMarker>,
}

fn default_unit() -> String {
    "s".into()
}

impl TraceSet {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let trace: Self =
            serde_json::from_str(json).map_err(|e| format!("Invalid trace JSON: {e}"))?;
        for ch in &trace.channels {
            if !ch.is_timed() && ch.samples.len() != trace.times.len() {
                return Err(format!(
                    "Channel `{}` has {} samples but `times` has {}",
                    ch.id,
                    ch.samples.len(),
                    trace.times.len()
                ));
            }
        }
        Ok(trace)
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    /// Sample `channel_idx` at time `t` (O(log N) binary search + linear interpolation for
    /// `Analog`, zero-order hold for `Digital`).
    pub fn sample_at(&self, channel_idx: usize, t: f32) -> Option<f32> {
        let ch = self.channels.get(channel_idx)?;
        if ch.kind == TraceKind::Events {
            let pulse = self.event_pulse();
            let on = ch.events.iter().any(|&e| e <= t && t < e + pulse);
            return Some(if on { 1.0 } else { 0.0 });
        }
        if ch.kind == TraceKind::Intervals {
            let on = ch.spans.iter().any(|&[a, b]| a <= t && t < b);
            return Some(if on { 1.0 } else { 0.0 });
        }
        if self.times.is_empty() || ch.samples.is_empty() {
            return None;
        }
        if t <= self.times[0] {
            return Some(ch.samples[0]);
        }
        let last = self.times.len() - 1;
        if t >= self.times[last] {
            return Some(ch.samples[last]);
        }
        let idx = self.times.partition_point(|&x| x <= t).saturating_sub(1);
        match ch.kind {
            TraceKind::Digital | TraceKind::Events | TraceKind::Intervals => Some(ch.samples[idx]),
            TraceKind::Analog => {
                let t0 = self.times[idx];
                let t1 = self.times[idx + 1];
                let span = (t1 - t0).max(1e-12);
                let frac = ((t - t0) / span).clamp(0.0, 1.0);
                let y0 = ch.samples[idx];
                let y1 = ch.samples[idx + 1];
                Some(y0 + (y1 - y0) * frac)
            }
        }
    }

    /// A timed channel as a 0/1 step signal over the whole trace (for its baseline).
    fn step_signal(&self, ch: &TraceChannel) -> (Vec<f32>, Vec<f32>) {
        let mut edges: Vec<(f32, f32)> = ch
            .spans
            .iter()
            .flat_map(|&[a, b]| [(a, 1.0), (b, 0.0)])
            .collect();
        let pulse = self.event_pulse();
        edges.extend(ch.events.iter().flat_map(|&e| [(e, 1.0), (e + pulse, 0.0)]));
        edges.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut times = vec![self.t_min];
        let mut values = vec![0.0];
        for (t, v) in edges {
            times.push(t);
            values.push(v);
        }
        times.push(self.t_max);
        values.push(0.0);
        (times, values)
    }

    /// How long an event reads as 1 when sampled: 2% of the trace.
    pub fn event_pulse(&self) -> f32 {
        ((self.t_max - self.t_min) * 0.02).max(1e-9)
    }

    pub fn sample_by_id(&self, id: &str, t: f32) -> Option<f32> {
        let idx = self.channels.iter().position(|c| c.id == id)?;
        self.sample_at(idx, t)
    }

    /// Convert this [`TraceSet`] into a [`TimelineScene`] with one lane per channel and
    /// [`MarkKind::VLine`] markers.
    pub fn to_timeline_scene(&self, mode: AxisMode) -> TimelineScene {
        let lanes = self
            .channels
            .iter()
            .map(|ch| {
                let y_range = ch.y_range.or_else(|| {
                    if ch.is_timed() {
                        return Some([0.0, 1.0]);
                    }
                    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                    for &v in &ch.samples {
                        if v.is_finite() {
                            lo = lo.min(v);
                            hi = hi.max(v);
                        }
                    }
                    if lo.is_finite() && hi.is_finite() {
                        if (hi - lo).abs() < 1e-6 {
                            Some([lo - 0.5, hi + 0.5])
                        } else {
                            let pad = (hi - lo) * 0.08;
                            Some([lo - pad, hi + pad])
                        }
                    } else {
                        Some([0.0, 1.0])
                    }
                });
                TimelineLane {
                    id: ch.id.clone(),
                    label: ch.label.clone(),
                    color: ch.color,
                    bg_tint: None,
                    y_range,
                    draggable: false,
                    creatable: false,
                    separator_before: false,
                    highlight_opacity: 0.12,
                }
            })
            .collect();

        let mut marks: Vec<TimelineMark> = self
            .channels
            .iter()
            .enumerate()
            .filter(|(_, ch)| !ch.is_timed())
            .map(|(lane, ch)| {
                TimelineMark::new(MarkKind::Series {
                    lane,
                    times: self.times.clone(),
                    values: ch.samples.clone(),
                    y_range: None,
                    color: ch.color,
                    width: 1.75,
                    step: ch.kind == TraceKind::Digital,
                    buffer_channel: None,
                })
                .with_id(format!("series:{}", ch.id))
            })
            .collect();

        // Events and intervals, by their look. Ids: `event:<lane>:<k>` (an event), `span:<lane>:<k>`
        // (an interval), `edge:<lane>:<k>:<0 on|1 off>` (one of its edges: an arrow, or, without
        // arrows, an invisible handle), for dragging them.
        for (lane, ch) in self.channels.iter().enumerate() {
            if !ch.is_timed() {
                continue;
            }
            let look = ch.look;
            if look.baseline() {
                let (times, values) = self.step_signal(ch);
                marks.push(
                    TimelineMark::new(MarkKind::Series {
                        lane,
                        times,
                        values,
                        y_range: Some([0.0, 1.0]),
                        color: ch.color,
                        width: 1.5,
                        step: true,
                        buffer_channel: None,
                    })
                    .with_id(format!("series:{}", ch.id)),
                );
            }
            for (k, &t) in ch.events.iter().enumerate() {
                let kind = if look.arrows() {
                    MarkKind::Arrow {
                        lane,
                        t,
                        up: true,
                        color: ch.color,
                        width: 2.0,
                    }
                } else {
                    MarkKind::VLine {
                        t,
                        span: VLineSpan::SingleLane { lane },
                        color: ch.color,
                        width: 2.0,
                        dash: None,
                        badge: None,
                    }
                };
                marks.push(TimelineMark::new(kind).with_id(format!("event:{lane}:{k}")));
            }
            if look.fill() {
                let mut fill = ch.color;
                fill[3] *= 0.55;
                for (k, &[a, b]) in ch.spans.iter().enumerate() {
                    marks.push(
                        TimelineMark::new(MarkKind::Pulse {
                            lane,
                            t_start: a,
                            t_end: b,
                            rx: 2.0,
                            height_frac: 0.62,
                            fill,
                            stroke: Some(ch.color),
                            stroke_width: 1.0,
                        })
                        .with_id(format!("span:{lane}:{k}")),
                    );
                }
            }
            // The edges last: over the bars, so an edge is grabbed before its bar.
            let mut handle = ch.color;
            if !look.arrows() {
                handle[3] = 0.0;
            }
            for (k, &[a, b]) in ch.spans.iter().enumerate() {
                for (e, (t, up)) in [(a, true), (b, false)].into_iter().enumerate() {
                    marks.push(
                        TimelineMark::new(MarkKind::Arrow {
                            lane,
                            t,
                            up,
                            color: handle,
                            width: 2.0,
                        })
                        .with_id(format!("edge:{lane}:{k}:{e}")),
                    );
                }
            }
        }

        for m in &self.markers {
            let mut col = m.color.unwrap_or([0.39, 0.45, 0.55, 0.35]);
            col[3] = col[3].min(0.4);
            marks.push(
                TimelineMark::new(MarkKind::VLine {
                    t: m.t,
                    span: VLineSpan::AllLanes,
                    color: col,
                    width: 1.2,
                    dash: Some("4 4".into()),
                    badge: Some(m.label.clone()),
                })
                .with_id(format!("marker:{}", m.id)),
            );
        }

        TimelineScene {
            lanes,
            marks,
            axis: TimelineAxis {
                unit: self.time_unit.clone(),
                label: format!("Time ({})", self.time_unit),
                mode,
            },
            playhead_draggable: true,
            hint: Some("Drag to scrub • Scroll to zoom".into()),
            playhead_color: [0.863, 0.149, 0.149, 1.0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_and_digital_sampling() {
        let trace = TraceSet {
            time_unit: "ns".into(),
            t_min: 0.0,
            t_max: 10.0,
            times: vec![0.0, 4.0, 10.0],
            channels: vec![
                TraceChannel {
                    id: "vout".into(),
                    label: "V(out)".into(),
                    unit: "V".into(),
                    kind: TraceKind::Analog,
                    color: [0.0, 0.5, 1.0, 1.0],
                    y_range: Some([0.0, 1.8]),
                    samples: vec![0.0, 1.2, 1.8],
                    events: Vec::new(),
                    spans: Vec::new(),
                    look: Default::default(),
                },
                TraceChannel {
                    id: "clk".into(),
                    label: "CLK".into(),
                    unit: "V".into(),
                    kind: TraceKind::Digital,
                    color: [0.0, 0.8, 0.2, 1.0],
                    y_range: Some([0.0, 1.8]),
                    samples: vec![0.0, 1.8, 0.0],
                    events: Vec::new(),
                    spans: Vec::new(),
                    look: Default::default(),
                },
            ],
            markers: vec![StopMarker::new("clk_rise", "CLK↑", 4.0)],
        };

        assert!((trace.sample_by_id("vout", 2.0).unwrap() - 0.6).abs() < 1e-5);
        assert!((trace.sample_by_id("clk", 2.0).unwrap() - 0.0).abs() < 1e-5);
        assert!((trace.sample_by_id("clk", 6.0).unwrap() - 1.8).abs() < 1e-5);

        let scene = trace.to_timeline_scene(AxisMode::Finite {
            t_min: 0.0,
            t_max: 10.0,
            zoomable: true,
            pannable: true,
        });
        assert_eq!(scene.lanes.len(), 2);
        assert_eq!(scene.marks.len(), 3);
    }

    /// Intervals: 1 inside one; drawn as bars with an edge handle each, and the 0/1 line with
    /// `baseline`.
    #[test]
    fn intervals_sample_and_draw_by_their_look() {
        let ch = |look: TraceLook| TraceChannel {
            id: "seg".into(),
            label: "Segment".into(),
            unit: String::new(),
            kind: TraceKind::Intervals,
            color: [0.2, 0.4, 0.9, 1.0],
            y_range: None,
            samples: Vec::new(),
            events: Vec::new(),
            spans: vec![[2.0, 5.0], [7.0, 8.0]],
            look,
        };
        let mut trace = TraceSet {
            time_unit: "ms".into(),
            t_min: 0.0,
            t_max: 10.0,
            times: Vec::new(),
            channels: vec![ch(TraceLook::default())],
            markers: Vec::new(),
        };
        let json = trace.to_json_pretty().unwrap();
        assert_eq!(TraceSet::from_json(&json).unwrap(), trace);
        assert_eq!(trace.sample_by_id("seg", 3.0), Some(1.0));
        assert_eq!(trace.sample_by_id("seg", 6.0), Some(0.0));
        let mode = AxisMode::Finite {
            t_min: 0.0,
            t_max: 10.0,
            zoomable: false,
            pannable: false,
        };
        let kinds = |t: &TraceSet| {
            t.to_timeline_scene(mode.clone())
                .marks
                .iter()
                .map(|m| m.id.clone().unwrap().split(':').next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(&trace),
            ["span", "span", "edge", "edge", "edge", "edge"]
        );
        trace.channels[0] = ch(TraceLook {
            fill: Some(false),
            arrows: Some(true),
            baseline: Some(true),
        });
        assert_eq!(kinds(&trace), ["series", "edge", "edge", "edge", "edge"]);
    }
}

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
    /// pulse after each event, else 0; drawn as ticks.
    Events,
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
            if ch.kind != TraceKind::Events && ch.samples.len() != trace.times.len() {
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
            TraceKind::Digital | TraceKind::Events => Some(ch.samples[idx]),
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
                    if ch.kind == TraceKind::Events {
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
            .filter(|(_, ch)| ch.kind != TraceKind::Events)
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

        // An event is a tick in its lane (`event:<lane>:<k>`, for dragging it).
        for (lane, ch) in self.channels.iter().enumerate() {
            for (k, &t) in ch.events.iter().enumerate() {
                marks.push(
                    TimelineMark::new(MarkKind::VLine {
                        t,
                        span: VLineSpan::SingleLane { lane },
                        color: ch.color,
                        width: 2.0,
                        dash: None,
                        badge: None,
                    })
                    .with_id(format!("event:{lane}:{k}")),
                );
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
}

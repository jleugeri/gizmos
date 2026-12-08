use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::scene::{AxisMode, TimelineFrame, TimelineScene};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DragPhase {
    Start,
    Move,
    End,
}

/// Semantic input events emitted by a timeline viewer back to Rust.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TimelineInput {
    Scrub {
        t: f32,
        phase: DragPhase,
    },
    DragLane {
        lane: usize,
        t: f32,
        dt: f32,
        phase: DragPhase,
    },
    DragMark {
        id: String,
        t: f32,
        dt: f32,
        phase: DragPhase,
    },
    AddMark {
        lane: usize,
        t: f32,
    },
    RemoveMark {
        id: String,
    },
    Viewport {
        view_min: f32,
        view_max: f32,
    },
    Hover {
        #[serde(default)]
        lane: Option<usize>,
        #[serde(default)]
        mark_id: Option<String>,
        t: f32,
    },
    Leave,
}

/// Validated semantic action returned by [`TimelineView::handle_input`] to the host gizmo.
#[derive(Clone, Debug, PartialEq)]
pub enum TimelineAction {
    Scrub {
        t: f32,
        phase: DragPhase,
    },
    DragLane {
        lane: usize,
        t: f32,
        dt: f32,
        phase: DragPhase,
    },
    DragMark {
        id: String,
        t: f32,
        dt: f32,
        phase: DragPhase,
    },
    AddMark {
        lane: usize,
        t: f32,
    },
    RemoveMark {
        id: String,
    },
}

#[derive(Serialize)]
struct TimelinePatch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    scene: Option<&'a TimelineScene>,
    frame: &'a TimelineFrame,
}

/// Reusable Rust controller for a timeline view (`poll_view`, `view_input`, `view_buffer_f32`).
#[derive(Clone, Debug, Default)]
pub struct TimelineView {
    scene: TimelineScene,
    scene_rev: u64,
    last_sent_rev: Option<u64>,
    last_sent_frame: Option<TimelineFrame>,
    zoom_window: Option<(f32, f32)>,
    hover_lane: Option<usize>,
    active_lane: Option<usize>,
    active_mark: Option<String>,
    buffers: HashMap<String, Vec<f32>>,
}

impl TimelineView {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the retained [`TimelineScene`] and increment `scene_rev`.
    pub fn set_scene(&mut self, scene: TimelineScene) {
        self.scene = scene;
        self.scene_rev = self.scene_rev.wrapping_add(1);
        if let Some((vmin, vmax)) = self.zoom_window {
            match self.scene.axis.mode {
                AxisMode::Finite { t_min, t_max, .. } => {
                    let lo = vmin.clamp(t_min, t_max);
                    let hi = vmax.clamp(t_min, t_max);
                    if hi > lo + 1e-6 {
                        self.zoom_window = Some((lo, hi));
                    } else {
                        self.zoom_window = None;
                    }
                }
                AxisMode::Rolling { .. } => self.zoom_window = None,
            }
        }
    }

    /// Update only the axis mode without rebuilding lanes/marks.
    pub fn set_axis_mode(&mut self, mode: AxisMode) {
        if self.scene.axis.mode != mode {
            self.scene.axis.mode = mode;
            self.zoom_window = None;
            self.scene_rev = self.scene_rev.wrapping_add(1);
        }
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_window = None;
    }

    pub fn scene(&self) -> &TimelineScene {
        &self.scene
    }

    pub fn scene_rev(&self) -> u64 {
        self.scene_rev
    }

    pub fn set_buffer(&mut self, channel: impl Into<String>, data: Vec<f32>) {
        self.buffers.insert(channel.into(), data);
    }

    pub fn buffer(&self, channel: &str) -> Option<&[f32]> {
        self.buffers.get(channel).map(Vec::as_slice)
    }

    /// Compute the currently visible `[view_min, view_max]` window for `t_now`.
    pub fn visible_window(&self, t_now: f32) -> (f32, f32) {
        match self.scene.axis.mode {
            AxisMode::Finite { t_min, t_max, .. } => {
                if let Some((vmin, vmax)) = self.zoom_window {
                    (vmin, vmax)
                } else {
                    (t_min, t_max)
                }
            }
            AxisMode::Rolling { window, anchor_x } => {
                let w = window.max(1e-3);
                let ax = anchor_x.clamp(0.0, 1.0);
                let vmin = t_now - ax * w;
                (vmin, vmin + w)
            }
        }
    }

    /// Produce a dirty-checked JSON patch `{ scene?, frame }` for `Gizmo::poll_view`.
    pub fn poll(&mut self, t_now: f32, force: bool) -> Option<String> {
        let (view_min, view_max) = self.visible_window(t_now);
        let frame = TimelineFrame {
            scene_rev: self.scene_rev,
            t_now,
            view_min,
            view_max,
            hover_lane: self.hover_lane,
            active_lane: self.active_lane,
            active_mark: self.active_mark.clone(),
        };

        let scene_dirty = force || self.last_sent_rev != Some(self.scene_rev);
        let frame_dirty = force || self.last_sent_frame.as_ref() != Some(&frame);
        if !scene_dirty && !frame_dirty {
            return None;
        }

        let patch = TimelinePatch {
            scene: if scene_dirty { Some(&self.scene) } else { None },
            frame: &frame,
        };
        let json = serde_json::to_string(&patch).ok()?;
        self.last_sent_rev = Some(self.scene_rev);
        self.last_sent_frame = Some(frame);
        Some(json)
    }

    /// Parse and validate a [`TimelineInput`] event from JS, updating internal hover/zoom state
    /// and returning any semantic [`TimelineAction`] for the host gizmo.
    pub fn handle_input(&mut self, json: &str) -> Option<TimelineAction> {
        let input: TimelineInput = serde_json::from_str(json).ok()?;
        match input {
            TimelineInput::Hover {
                lane,
                mark_id,
                t: _,
            } => {
                self.hover_lane = lane;
                self.active_mark = mark_id;
                None
            }
            TimelineInput::Leave => {
                self.hover_lane = None;
                self.active_lane = None;
                self.active_mark = None;
                None
            }
            TimelineInput::Viewport { view_min, view_max } => {
                if let AxisMode::Finite {
                    t_min,
                    t_max,
                    zoomable,
                    pannable,
                } = self.scene.axis.mode
                    && (zoomable || pannable)
                {
                    let total = (t_max - t_min).max(1e-5);
                    let min_span = (total * 0.02).max(1e-4);
                    let span = (view_max - view_min).clamp(min_span, total);
                    let lo = view_min.clamp(t_min, (t_max - span).max(t_min));
                    let hi = (lo + span).min(t_max);
                    if (hi - lo - total).abs() < 1e-4 && (lo - t_min).abs() < 1e-4 {
                        self.zoom_window = None;
                    } else {
                        self.zoom_window = Some((lo, hi));
                    }
                }
                None
            }
            TimelineInput::Scrub { t, phase } => {
                if !self.scene.playhead_draggable {
                    return None;
                }
                Some(TimelineAction::Scrub { t, phase })
            }
            TimelineInput::DragLane { lane, t, dt, phase } => {
                let draggable = self
                    .scene
                    .lanes
                    .get(lane)
                    .is_some_and(|l| l.draggable);
                if !draggable {
                    return None;
                }
                self.active_lane = match phase {
                    DragPhase::Start | DragPhase::Move => Some(lane),
                    DragPhase::End => None,
                };
                Some(TimelineAction::DragLane { lane, t, dt, phase })
            }
            TimelineInput::DragMark { id, t, dt, phase } => {
                let draggable = self
                    .scene
                    .marks
                    .iter()
                    .any(|m| m.draggable && m.id.as_deref() == Some(id.as_str()));
                if !draggable {
                    return None;
                }
                self.active_mark = match phase {
                    DragPhase::Start | DragPhase::Move => Some(id.clone()),
                    DragPhase::End => None,
                };
                Some(TimelineAction::DragMark { id, t, dt, phase })
            }
            TimelineInput::AddMark { lane, t } => {
                let creatable = self
                    .scene
                    .lanes
                    .get(lane)
                    .is_some_and(|l| l.creatable);
                if !creatable {
                    return None;
                }
                Some(TimelineAction::AddMark { lane, t })
            }
            TimelineInput::RemoveMark { id } => {
                let removable = self
                    .scene
                    .marks
                    .iter()
                    .any(|m| m.removable && m.id.as_deref() == Some(id.as_str()));
                if !removable {
                    return None;
                }
                Some(TimelineAction::RemoveMark { id })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{MarkKind, TimelineAxis, TimelineLane, TimelineMark};

    fn sample_scene(mode: AxisMode) -> TimelineScene {
        TimelineScene {
            lanes: vec![
                TimelineLane {
                    id: "a".into(),
                    label: "a".into(),
                    color: [0.0, 1.0, 0.0, 1.0],
                    bg_tint: None,
                    y_range: None,
                    draggable: true,
                    creatable: true,
                    separator_before: false,
                    highlight_opacity: 0.16,
                },
                TimelineLane {
                    id: "b".into(),
                    label: "b".into(),
                    color: [1.0, 0.0, 0.0, 1.0],
                    bg_tint: None,
                    y_range: None,
                    draggable: false,
                    creatable: false,
                    separator_before: false,
                    highlight_opacity: 0.16,
                },
            ],
            marks: vec![
                TimelineMark::new(MarkKind::Pulse {
                    lane: 0,
                    t_start: 10.0,
                    t_end: 20.0,
                    rx: 2.0,
                    height_frac: 0.6,
                    fill: [0.0, 1.0, 0.0, 1.0],
                    stroke: None,
                    stroke_width: 1.0,
                })
                .with_id("p0")
                .draggable(true)
                .removable(true),
            ],
            axis: TimelineAxis {
                unit: "ms".into(),
                label: "Time (ms)".into(),
                mode,
            },
            playhead_draggable: true,
            hint: None,
            playhead_color: [1.0, 0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn poll_omits_scene_when_revision_unchanged() {
        let mut view = TimelineView::new();
        view.set_scene(sample_scene(AxisMode::default()));

        let p1 = view.poll(10.0, false).unwrap();
        assert!(p1.contains("\"scene\""));
        assert!(p1.contains("\"frame\""));

        // Same t -> None
        assert!(view.poll(10.0, false).is_none());

        // New t -> frame only
        let p2 = view.poll(25.0, false).unwrap();
        assert!(!p2.contains("\"scene\""));
        assert!(p2.contains("\"t_now\":25.0"));
    }

    #[test]
    fn rolling_mode_centers_playhead_window() {
        let mut view = TimelineView::new();
        view.set_scene(sample_scene(AxisMode::Rolling {
            window: 200.0,
            anchor_x: 0.5,
        }));
        let (vmin, vmax) = view.visible_window(120.0);
        assert!((vmin - 20.0).abs() < 1e-5);
        assert!((vmax - 220.0).abs() < 1e-5);
    }

    #[test]
    fn enforces_draggable_flags_on_lanes_and_marks() {
        let mut view = TimelineView::new();
        view.set_scene(sample_scene(AxisMode::Finite {
            t_min: 0.0,
            t_max: 500.0,
            zoomable: true,
            pannable: true,
        }));

        assert!(
            view.handle_input(r#"{"type":"drag_lane","lane":0,"t":50.0,"dt":5.0,"phase":"move"}"#)
                .is_some()
        );
        assert!(
            view.handle_input(r#"{"type":"drag_lane","lane":1,"t":50.0,"dt":5.0,"phase":"move"}"#)
                .is_none()
        );
        assert!(
            view.handle_input(
                r#"{"type":"drag_mark","id":"p0","t":15.0,"dt":2.0,"phase":"start"}"#
            )
            .is_some()
        );
        assert!(
            view.handle_input(
                r#"{"type":"drag_mark","id":"nope","t":15.0,"dt":2.0,"phase":"start"}"#
            )
            .is_none()
        );
    }

    #[test]
    fn enforces_creatable_and_removable_flags() {
        let mut view = TimelineView::new();
        view.set_scene(sample_scene(AxisMode::default()));

        assert_eq!(
            view.handle_input(r#"{"type":"add_mark","lane":0,"t":42.0}"#),
            Some(TimelineAction::AddMark { lane: 0, t: 42.0 })
        );
        assert!(
            view.handle_input(r#"{"type":"add_mark","lane":1,"t":42.0}"#)
                .is_none()
        );
        assert_eq!(
            view.handle_input(r#"{"type":"remove_mark","id":"p0"}"#),
            Some(TimelineAction::RemoveMark { id: "p0".into() })
        );
        assert!(
            view.handle_input(r#"{"type":"remove_mark","id":"nope"}"#)
                .is_none()
        );
    }
}

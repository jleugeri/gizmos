use serde::{Deserialize, Serialize};

/// A named timestamp along a timeline that can be jumped to or used as an auto-stop point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StopMarker {
    pub id: String,
    pub label: String,
    pub t: f32,
    #[serde(default = "default_true")]
    pub stop: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

fn default_true() -> bool {
    true
}

impl StopMarker {
    pub fn new(id: impl Into<String>, label: impl Into<String>, t: f32) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            t,
            stop: true,
            color: None,
            caption: None,
        }
    }
}

/// Playback progression policy for [`Playhead`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    #[default]
    Loop,
    OneShot,
    StopAtMarkers,
}

/// Result of advancing [`Playhead::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayheadStep {
    pub prev_t: f32,
    pub t: f32,
    pub wrapped: bool,
    pub stopped_at: Option<usize>,
}

/// Decoupled playhead + named-marker state machine.
///
/// Independent of rendering: gizmos drive simulation/playback with `Playhead`, and pass
/// `playhead.t` to a view controller (such as `TimelineView` or `KeyframeView`).
#[derive(Clone, Debug)]
pub struct Playhead {
    pub t: f32,
    pub t_min: f32,
    pub t_max: f32,
    /// Time units per second of wall-clock `dt`.
    pub speed: f32,
    pub playing: bool,
    pub scrubbing: bool,
    pub mode: PlaybackMode,
    markers: Vec<StopMarker>,
    last_stopped_idx: Option<usize>,
}

impl Default for Playhead {
    fn default() -> Self {
        Self::new(0.0, 1.0, 1.0)
    }
}

impl Playhead {
    pub fn new(t_min: f32, t_max: f32, speed: f32) -> Self {
        let (lo, hi) = if t_max > t_min {
            (t_min, t_max)
        } else {
            (t_min, t_min + 1.0)
        };
        Self {
            t: lo,
            t_min: lo,
            t_max: hi,
            speed: speed.max(0.0),
            playing: true,
            scrubbing: false,
            mode: PlaybackMode::Loop,
            markers: Vec::new(),
            last_stopped_idx: None,
        }
    }

    pub fn set_range(&mut self, t_min: f32, t_max: f32) {
        self.t_min = t_min;
        self.t_max = if t_max > t_min { t_max } else { t_min + 1.0 };
        self.t = self.t.clamp(self.t_min, self.t_max);
    }

    pub fn set_markers(&mut self, mut markers: Vec<StopMarker>) {
        markers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.markers = markers;
        self.last_stopped_idx = None;
    }

    pub fn add_marker(&mut self, marker: StopMarker) {
        self.markers.push(marker);
        self.markers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.last_stopped_idx = None;
    }

    pub fn markers(&self) -> &[StopMarker] {
        &self.markers
    }

    pub fn play(&mut self) {
        if self.mode == PlaybackMode::OneShot && self.t >= self.t_max - 1e-6 {
            self.t = self.t_min;
        }
        self.playing = true;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn toggle_play(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn reset(&mut self) {
        self.t = self.t_min;
        self.last_stopped_idx = None;
    }

    pub fn begin_scrub(&mut self, t: f32) {
        self.scrubbing = true;
        self.last_stopped_idx = None;
        self.t = t.clamp(self.t_min, self.t_max);
    }

    pub fn scrub_to(&mut self, t: f32) {
        self.last_stopped_idx = None;
        self.t = t.clamp(self.t_min, self.t_max);
    }

    pub fn scrub_to_snapped(&mut self, t: f32, tolerance: f32) {
        let clamped = t.clamp(self.t_min, self.t_max);
        let best = self
            .markers
            .iter()
            .map(|m| (m.t, (m.t - clamped).abs()))
            .filter(|(_, d)| *d <= tolerance)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        self.last_stopped_idx = None;
        self.t = best.map(|(mt, _)| mt).unwrap_or(clamped);
    }

    pub fn end_scrub(&mut self) {
        self.scrubbing = false;
    }

    pub fn jump_to_marker(&mut self, id: &str) -> bool {
        if let Some((idx, m)) = self.markers.iter().enumerate().find(|(_, m)| m.id == id) {
            self.t = m.t.clamp(self.t_min, self.t_max);
            self.last_stopped_idx = Some(idx);
            true
        } else {
            false
        }
    }

    pub fn next_marker(&mut self) -> Option<&StopMarker> {
        if self.markers.is_empty() {
            return None;
        }
        let eps = ((self.t_max - self.t_min) * 1e-4).max(1e-5);
        let idx = self
            .markers
            .iter()
            .position(|m| m.t > self.t + eps)
            .unwrap_or(0);
        self.t = self.markers[idx].t.clamp(self.t_min, self.t_max);
        self.last_stopped_idx = Some(idx);
        Some(&self.markers[idx])
    }

    pub fn prev_marker(&mut self) -> Option<&StopMarker> {
        if self.markers.is_empty() {
            return None;
        }
        let eps = ((self.t_max - self.t_min) * 1e-4).max(1e-5);
        let idx = self
            .markers
            .iter()
            .rposition(|m| m.t < self.t - eps)
            .unwrap_or(self.markers.len() - 1);
        self.t = self.markers[idx].t.clamp(self.t_min, self.t_max);
        self.last_stopped_idx = Some(idx);
        Some(&self.markers[idx])
    }

    pub fn active_marker(&self, eps: f32) -> Option<&StopMarker> {
        self.markers.iter().find(|m| (m.t - self.t).abs() <= eps)
    }

    /// Advance playhead by `dt` seconds.
    pub fn step(&mut self, dt: f32) -> PlayheadStep {
        let prev_t = self.t;
        if !self.playing || self.scrubbing || dt <= 0.0 || self.speed <= 0.0 {
            return PlayheadStep {
                prev_t,
                t: self.t,
                wrapped: false,
                stopped_at: None,
            };
        }

        let span = (self.t_max - self.t_min).max(1e-6);
        let raw_next = self.t + dt * self.speed;
        let stop_enabled = self.mode == PlaybackMode::StopAtMarkers;

        if raw_next <= self.t_max {
            if stop_enabled
                && let Some((idx, mt)) = self.find_crossed_marker(prev_t, raw_next)
            {
                self.t = mt;
                self.playing = false;
                self.last_stopped_idx = Some(idx);
                return PlayheadStep {
                    prev_t,
                    t: self.t,
                    wrapped: false,
                    stopped_at: Some(idx),
                };
            }
            self.t = raw_next;
            // Clear last_stopped_idx once we've moved past it
            if let Some(idx) = self.last_stopped_idx
                && let Some(m) = self.markers.get(idx)
                && self.t > m.t + 1e-5
            {
                self.last_stopped_idx = None;
            }
            return PlayheadStep {
                prev_t,
                t: self.t,
                wrapped: false,
                stopped_at: None,
            };
        }

        // Crossed t_max
        match self.mode {
            PlaybackMode::OneShot => {
                self.t = self.t_max;
                self.playing = false;
                self.last_stopped_idx = None;
                PlayheadStep {
                    prev_t,
                    t: self.t,
                    wrapped: false,
                    stopped_at: None,
                }
            }
            PlaybackMode::Loop | PlaybackMode::StopAtMarkers => {
                // First check markers between prev_t and t_max
                if stop_enabled
                    && let Some((idx, mt)) = self.find_crossed_marker(prev_t, self.t_max)
                {
                    self.t = mt;
                    self.playing = false;
                    self.last_stopped_idx = Some(idx);
                    return PlayheadStep {
                        prev_t,
                        t: self.t,
                        wrapped: false,
                        stopped_at: Some(idx),
                    };
                }
                let wrapped_t = self.t_min + ((raw_next - self.t_min) % span);
                self.last_stopped_idx = None;
                if stop_enabled
                    && let Some((idx, mt)) = self.find_crossed_marker(self.t_min - 1e-6, wrapped_t)
                {
                    self.t = mt;
                    self.playing = false;
                    self.last_stopped_idx = Some(idx);
                    return PlayheadStep {
                        prev_t,
                        t: self.t,
                        wrapped: true,
                        stopped_at: Some(idx),
                    };
                }
                self.t = wrapped_t;
                PlayheadStep {
                    prev_t,
                    t: self.t,
                    wrapped: true,
                    stopped_at: None,
                }
            }
        }
    }

    fn find_crossed_marker(&self, lo: f32, hi: f32) -> Option<(usize, f32)> {
        for (idx, m) in self.markers.iter().enumerate() {
            if !m.stop || self.last_stopped_idx == Some(idx) {
                continue;
            }
            if m.t >= lo && m.t <= hi && m.t >= self.t_min && m.t <= self.t_max {
                return Some((idx, m.t));
            }
        }
        None
    }

    /// Handle standard action names (`"play"`, `"pause"`, `"toggle_play"`, `"reset"`,
    /// `"next_marker"`, `"prev_marker"`, `"marker:<id>"`). Returns `true` if handled.
    pub fn handle_action(&mut self, name: &str) -> bool {
        match name {
            "play" => {
                self.play();
                true
            }
            "pause" | "toggle_play" => {
                self.toggle_play();
                true
            }
            "reset" => {
                self.reset();
                true
            }
            "next_marker" | "step_marker" => {
                self.next_marker();
                true
            }
            "prev_marker" => {
                self.prev_marker();
                true
            }
            _ => {
                if let Some(id) = name.strip_prefix("marker:") {
                    self.jump_to_marker(id);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Handle standard UI values (`"playhead"`, `"play_speed"`, `"playing"`, `"stop_at_markers"`).
    pub fn set_ui_value(&mut self, name: &str, value: f32) -> bool {
        match name {
            "playhead" => {
                self.scrub_to(value);
                true
            }
            "play_speed" => {
                self.speed = value.max(0.0);
                true
            }
            "playing" => {
                if value >= 0.5 {
                    self.play();
                } else {
                    self.pause();
                }
                true
            }
            "stop_at_markers" => {
                self.mode = if value >= 0.5 {
                    PlaybackMode::StopAtMarkers
                } else {
                    PlaybackMode::Loop
                };
                true
            }
            _ => false,
        }
    }

    pub fn get_ui_value(&self, name: &str) -> Option<f32> {
        match name {
            "playhead" => Some(self.t),
            "playing" => Some(if self.playing { 1.0 } else { 0.0 }),
            "stop_at_markers" => Some(if self.mode == PlaybackMode::StopAtMarkers {
                1.0
            } else {
                0.0
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_at_markers_pauses_and_resumes_past_current_marker() {
        let mut ph = Playhead::new(0.0, 100.0, 100.0);
        ph.mode = PlaybackMode::StopAtMarkers;
        ph.set_markers(vec![
            StopMarker::new("m1", "First", 30.0),
            StopMarker::new("m2", "Second", 70.0),
        ]);

        let s1 = ph.step(0.5);
        assert_eq!(s1.stopped_at, Some(0));
        assert!((ph.t - 30.0).abs() < 1e-4);
        assert!(!ph.playing);

        // Resuming should advance past m1 and stop at m2
        ph.play();
        let s2 = ph.step(0.5);
        assert_eq!(s2.stopped_at, Some(1));
        assert!((ph.t - 70.0).abs() < 1e-4);
        assert!(!ph.playing);
    }

    #[test]
    fn oneshot_clamps_and_stops_at_end() {
        let mut ph = Playhead::new(0.0, 10.0, 20.0);
        ph.mode = PlaybackMode::OneShot;
        let s = ph.step(1.0);
        assert!((s.t - 10.0).abs() < 1e-5);
        assert!(!ph.playing);
        ph.play();
        assert!((ph.t - 0.0).abs() < 1e-5);
        assert!(ph.playing);
    }

    #[test]
    fn next_and_prev_marker_wrap_cleanly() {
        let mut ph = Playhead::new(0.0, 100.0, 10.0);
        ph.set_markers(vec![
            StopMarker::new("a", "A", 20.0),
            StopMarker::new("b", "B", 60.0),
        ]);
        assert_eq!(ph.next_marker().unwrap().id, "a");
        assert_eq!(ph.next_marker().unwrap().id, "b");
        assert_eq!(ph.next_marker().unwrap().id, "a");
        assert_eq!(ph.prev_marker().unwrap().id, "b");
    }

    #[test]
    fn scrub_snaps_and_pauses_stepping() {
        let mut ph = Playhead::new(0.0, 100.0, 10.0);
        ph.set_markers(vec![StopMarker::new("m", "M", 50.0)]);
        ph.begin_scrub(10.0);
        let s = ph.step(1.0);
        assert!((s.t - 10.0).abs() < 1e-5);
        ph.scrub_to_snapped(48.5, 2.0);
        assert!((ph.t - 50.0).abs() < 1e-5);
        ph.end_scrub();
    }
}

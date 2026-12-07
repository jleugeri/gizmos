#[cfg(feature = "gpu")]
pub mod compute;
#[cfg(feature = "gpu")]
pub mod fullscreen;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(feature = "wasm")]
pub mod wasm;

#[cfg(feature = "gpu")]
pub use compute::{
    ComputePass, DoubleBuffer, create_storage_buffer, create_uniform_buffer, workgroups_for,
};
#[cfg(feature = "gpu")]
pub use fullscreen::FullscreenPass;
#[cfg(feature = "gpu")]
pub use gpu::{GpuContext, GpuRuntime};

use serde::{Deserialize, Serialize};

/// 2D world-space coordinate bounds shared between GPU shaders and SVG axes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewBounds {
    pub x_min: f32,
    pub x_max: f32,
    pub y_min: f32,
    pub y_max: f32,
}

impl ViewBounds {
    pub const fn new(x_min: f32, x_max: f32, y_min: f32, y_max: f32) -> Self {
        Self {
            x_min,
            x_max,
            y_min,
            y_max,
        }
    }

    pub fn width(&self) -> f32 {
        self.x_max - self.x_min
    }

    pub fn height(&self) -> f32 {
        self.y_max - self.y_min
    }

    /// Map normalized viewport coordinates `(nx, ny)` in `[0, 1]²` (`ny = 0` bottom) to world space.
    pub fn norm_to_world(&self, nx: f32, ny: f32) -> (f32, f32) {
        (
            self.x_min + nx * self.width(),
            self.y_min + ny * self.height(),
        )
    }

    /// Zoom around normalized anchor `(nx, ny)` by `factor` (`< 1` zooms in).
    pub fn zoom_at(&mut self, nx: f32, ny: f32, factor: f32) {
        let (wx, wy) = self.norm_to_world(nx, ny);
        let new_w = self.width() * factor;
        let new_h = self.height() * factor;
        self.x_min = wx - nx * new_w;
        self.x_max = self.x_min + new_w;
        self.y_min = wy - ny * new_h;
        self.y_max = self.y_min + new_h;
    }

    /// Pan by normalized delta `(dnx, dny)`.
    pub fn pan_norm(&mut self, dnx: f32, dny: f32) {
        let dx = dnx * self.width();
        let dy = dny * self.height();
        self.x_min -= dx;
        self.x_max -= dx;
        self.y_min -= dy;
        self.y_max -= dy;
    }
}

/// Standard pointer/wheel/resize input events sent by `"svg"` and `"gpu"` viewers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BasicInput {
    Pointer { nx: f32, ny: f32, pressed: bool },
    Wheel { nx: f32, ny: f32, delta_y: f32 },
    Resize { width: f32, height: f32 },
}

impl BasicInput {
    pub fn parse(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }
}

/// Dirty-checked overlay state helper for WebGPU canvas views (`bounds` + custom `overlay_svg`).
#[derive(Debug, Clone, Default)]
pub struct GpuOverlay {
    viewport: (f32, f32),
    last_bounds: Option<ViewBounds>,
    last_svg: Option<String>,
    initialized: bool,
}

impl GpuOverlay {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
    }

    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    /// Emit `{"bounds": ..., "overlay_svg": ...}` only when either field changed or `force` is true.
    pub fn poll(
        &mut self,
        bounds: Option<ViewBounds>,
        overlay_svg: Option<String>,
        force: bool,
    ) -> Option<String> {
        let bounds_changed = !self.initialized || self.last_bounds != bounds;
        let svg_changed = !self.initialized || self.last_svg != overlay_svg;
        if !force && !bounds_changed && !svg_changed {
            return None;
        }
        self.last_bounds = bounds;
        self.last_svg = overlay_svg.clone();
        self.initialized = true;

        let mut obj = serde_json::Map::new();
        if force || bounds_changed {
            obj.insert(
                "bounds".to_string(),
                match bounds {
                    Some(b) => serde_json::to_value(b).unwrap_or(serde_json::Value::Null),
                    None => serde_json::Value::Null,
                },
            );
        }
        if force || svg_changed {
            obj.insert(
                "overlay_svg".to_string(),
                match overlay_svg {
                    Some(s) => serde_json::Value::String(s),
                    None => serde_json::Value::Null,
                },
            );
        }
        serde_json::to_string(&serde_json::Value::Object(obj)).ok()
    }
}

/// Format `(label, value)` KPI items into JSON for `Gizmo::metrics`.
pub fn metrics_json(items: &[(&str, &str)]) -> String {
    let entries: Vec<serde_json::Value> = items
        .iter()
        .map(|(label, value)| serde_json::json!({ "label": label, "value": value }))
        .collect();
    serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string())
}

/// Core trait implemented by every interactive gizmo using the open View Protocol.
pub trait Gizmo {
    /// Load a per-instance JSON config (`data-config` or `.gizmo-config`).
    fn load_config(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }

    /// Set a scalar UI control value (`data-ui-value="<name>"`).
    fn set_ui_value(&mut self, _name: &str, _value: f32) {}

    /// Read back a UI control value if Rust updated it internally (e.g. via canvas/SVG drag or playback).
    fn get_ui_value(&self, _name: &str) -> Option<f32> {
        None
    }

    /// Handle discrete button actions (`data-action="<name>"`).
    fn action(&mut self, _name: &str) {}

    /// Optional JSON KPI strip produced by [`metrics_json`].
    fn metrics(&self) -> Option<String> {
        None
    }

    /// Advance CPU simulation state once per frame by `dt` seconds.
    fn step(&mut self, _dt: f32) {}

    /// View-specific setup (e.g. keyframes JSON, timeline config); returns optional init JSON for JS.
    fn configure_view(&mut self, _view_id: &str, _config: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    /// Deliver a JSON input event from a browser viewer to `view_id`.
    fn view_input(&mut self, _view_id: &str, _input_json: &str) {}

    /// Produce a dirty-checked JSON patch for `view_id` (or `None` if unchanged).
    fn poll_view(&mut self, _view_id: &str, _force: bool) -> Option<String> {
        None
    }

    /// Optional zero-copy bulk float channel (e.g. large waveform sample arrays without JSON parsing).
    fn view_buffer_f32(&self, _view_id: &str, _channel: &str) -> Option<&[f32]> {
        None
    }

    /// Advance GPU compute state once per frame by `dt` seconds (called only if >= 1 WebGPU view is attached).
    #[cfg(feature = "gpu")]
    fn step_gpu(&mut self, _gpu: &GpuContext, _dt: f32) {}

    /// Per-view GPU surface resize hook.
    #[cfg(feature = "gpu")]
    fn resize_view_gpu(&mut self, _view_id: &str, _gpu: &GpuContext, _width: u32, _height: u32) {}

    /// Render a named WebGPU `data-view` into `target`.
    #[cfg(feature = "gpu")]
    fn render_view_gpu(&mut self, _view_id: &str, _gpu: &GpuContext, _target: &wgpu::TextureView) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_bounds_zoom_preserves_anchor() {
        let mut b = ViewBounds::new(-10.0, 10.0, 0.0, 40.0);
        let (ax, ay) = b.norm_to_world(0.3, 0.7);
        b.zoom_at(0.3, 0.7, 0.5);
        let (bx, by) = b.norm_to_world(0.3, 0.7);
        assert!((ax - bx).abs() < 1e-5);
        assert!((ay - by).abs() < 1e-5);
        assert!((b.width() - 10.0).abs() < 1e-5);
        assert!((b.height() - 20.0).abs() < 1e-5);
    }

    #[test]
    fn view_bounds_pan_shifts_by_world_delta() {
        let mut b = ViewBounds::new(0.0, 10.0, 0.0, 20.0);
        b.pan_norm(0.1, -0.25);
        assert!((b.x_min - -1.0).abs() < 1e-5);
        assert!((b.x_max - 9.0).abs() < 1e-5);
        assert!((b.y_min - 5.0).abs() < 1e-5);
        assert!((b.y_max - 25.0).abs() < 1e-5);
    }

    #[test]
    fn basic_input_parses_variants() {
        assert_eq!(
            BasicInput::parse(r#"{"type":"pointer","nx":0.25,"ny":0.75,"pressed":true}"#),
            Some(BasicInput::Pointer {
                nx: 0.25,
                ny: 0.75,
                pressed: true
            })
        );
        assert_eq!(
            BasicInput::parse(r#"{"type":"wheel","nx":0.5,"ny":0.5,"delta_y":-120.0}"#),
            Some(BasicInput::Wheel {
                nx: 0.5,
                ny: 0.5,
                delta_y: -120.0
            })
        );
        assert_eq!(
            BasicInput::parse(r#"{"type":"resize","width":640.0,"height":400.0}"#),
            Some(BasicInput::Resize {
                width: 640.0,
                height: 400.0
            })
        );
    }

    #[test]
    fn gpu_overlay_tracks_dirty_bounds_and_svg() {
        let mut ov = GpuOverlay::new();
        let b = Some(ViewBounds::new(0.0, 1.0, 0.0, 1.0));
        assert!(ov.poll(b, None, false).is_some());
        assert!(ov.poll(b, None, false).is_none());
        let p = ov.poll(b, Some("<g/>".to_string()), false).unwrap();
        assert!(p.contains("overlay_svg"));
        assert!(!p.contains("bounds"));
        assert!(ov.poll(b, Some("<g/>".to_string()), true).is_some());
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn workgroups_for_rounds_up() {
        assert_eq!(workgroups_for(0, 256), 0);
        assert_eq!(workgroups_for(1, 256), 1);
        assert_eq!(workgroups_for(256, 256), 1);
        assert_eq!(workgroups_for(257, 256), 2);
        assert_eq!(workgroups_for(50_000, 256), 196);
    }

    #[test]
    fn metrics_json_escapes_strings() {
        let json = metrics_json(&[("A\"B", "1\\2")]);
        assert_eq!(json, r#"[{"label":"A\"B","value":"1\\2"}]"#);
    }
}

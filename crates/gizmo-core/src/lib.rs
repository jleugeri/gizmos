#[cfg(feature = "gpu")]
pub mod compute;
#[cfg(feature = "gpu")]
pub mod fullscreen;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod keyframes;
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
pub use keyframes::{Frame, Key, KeyQuery, Keyframes, State, StateEntry, Value};

/// 2D world-space coordinate bounds shared between GPU shaders and SVG axes.
#[derive(Debug, Clone, Copy, PartialEq)]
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

/// Format `(label, value)` KPI items into JSON for `Gizmo::metrics`.
pub fn metrics_json(items: &[(&str, &str)]) -> String {
    let entries: Vec<serde_json::Value> = items
        .iter()
        .map(|(label, value)| serde_json::json!({ "label": label, "value": value }))
        .collect();
    serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string())
}

/// Core trait implemented by every interactive gizmo.
pub trait Gizmo {
    /// Set a scalar UI control value (`data-ui-value="<name>"`).
    fn set_ui_value(&mut self, name: &str, value: f32);

    /// Read back a UI control value if Rust updated it internally (e.g. via canvas/SVG drag).
    fn get_ui_value(&self, _name: &str) -> Option<f32> {
        None
    }

    /// Load a per-instance JSON config (`data-config` or `.gizmo-config`).
    fn load_config(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }

    /// Handle discrete button actions (`data-action="<name>"`).
    fn action(&mut self, _name: &str) {}

    /// Normalized pointer coordinates in `[0, 1]²` (`y = 0` bottom, `y = 1` top).
    fn pointer(&mut self, _norm_x: f32, _norm_y: f32, _pressed: bool) {}

    /// Scroll wheel event at normalized `(norm_x, norm_y)`.
    fn wheel(&mut self, _norm_x: f32, _norm_y: f32, _delta_y: f32) {}

    /// Called after a single-canvas gizmo's surface is resized to non-zero physical pixels.
    #[cfg(feature = "gpu")]
    fn resize(&mut self, _gpu: &GpuContext, _width: u32, _height: u32) {}

    /// Per-view resize hook (defaults to [`Gizmo::resize`]).
    #[cfg(feature = "gpu")]
    fn view_resize(&mut self, _view_id: &str, gpu: &GpuContext, width: u32, height: u32) {
        self.resize(gpu, width, height);
    }

    /// Optional world-space bounds for synchronized SVG axes and crosshair.
    fn bounds(&self) -> Option<ViewBounds> {
        None
    }

    /// Optional JSON KPI strip produced by [`metrics_json`].
    fn metrics(&self) -> Option<String> {
        None
    }

    /// Optional custom SVG inner markup for `.gizmo-overlay` or `[data-dynamic-layer]`.
    fn overlay_svg(&self, _width: f32, _height: f32) -> Option<String> {
        None
    }

    /// Optional keyframe [`State`] for a named view, evaluated against that view's [`Keyframes`] in Rust.
    fn state(&self, _view_id: &str) -> Option<State> {
        None
    }

    /// Per-view pointer hook (defaults to [`Gizmo::pointer`]).
    fn view_pointer(&mut self, _view_id: &str, norm_x: f32, norm_y: f32, pressed: bool) {
        self.pointer(norm_x, norm_y, pressed);
    }

    /// Per-view wheel hook (defaults to [`Gizmo::wheel`]).
    fn view_wheel(&mut self, _view_id: &str, norm_x: f32, norm_y: f32, delta_y: f32) {
        self.wheel(norm_x, norm_y, delta_y);
    }

    /// Per-view world bounds (defaults to [`Gizmo::bounds`]).
    fn view_bounds(&self, _view_id: &str) -> Option<ViewBounds> {
        self.bounds()
    }

    /// Per-view custom SVG overlay (defaults to [`Gizmo::overlay_svg`]).
    fn view_overlay_svg(&self, _view_id: &str, width: f32, height: f32) -> Option<String> {
        self.overlay_svg(width, height)
    }

    /// Advance CPU simulation state once per frame by `dt` seconds.
    fn step(&mut self, _dt: f32) {}

    /// Advance GPU compute state once per frame by `dt` seconds (called only if ≥ 1 WebGPU view is attached).
    #[cfg(feature = "gpu")]
    fn step_gpu(&mut self, _gpu: &GpuContext, _dt: f32) {}

    /// Render a named WebGPU `data-view` into `target`.
    #[cfg(feature = "gpu")]
    fn render_view(&mut self, _view_id: &str, _gpu: &GpuContext, _target: &wgpu::TextureView) {}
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

pub mod compute;
pub mod fullscreen;
pub mod gpu;
pub mod plot_pass;
#[cfg(feature = "wasm")]
pub mod wasm;

pub use compute::{
    ComputePass, PingPongStorage, create_storage_buffer, create_uniform_buffer, workgroups_for,
};
pub use fullscreen::FullscreenPass;
pub use gpu::{GpuContext, GpuRuntime};
pub use plot_pass::{InstancedPlotPass, PlotMode, PlotPoint};

/// Mathematical plot coordinate bounds used to align GPU shaders and SVG axes.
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

    /// Map normalized viewport coordinates `(nx, ny)` in `[0, 1] x [0, 1]`
    /// (with `ny = 0` at bottom, `ny = 1` at top) into world coordinates.
    pub fn norm_to_world(&self, nx: f32, ny: f32) -> (f32, f32) {
        (
            self.x_min + nx * self.width(),
            self.y_min + ny * self.height(),
        )
    }

    /// Zoom around a normalized anchor point `(nx, ny)` by `factor` (`< 1` zooms in).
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

/// Core trait implemented by every scientific visualization gizmo.
pub trait Gizmo {
    fn new(gpu: &GpuContext) -> Self
    where
        Self: Sized;

    /// Update a scalar parameter from a DOM input (`data-param`).
    fn set_param(&mut self, name: &str, value: f32);

    /// Load a structured per-instance JSON preset (`data-config` / `.gizmo-config`).
    fn load_config(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }

    /// Handle discrete UI actions (`data-action`, e.g., `"reset"`, `"step"`, `"pulse"`).
    fn action(&mut self, _name: &str) {}

    /// Normalized pointer coordinates in `[0, 1] x [0, 1]` (`y = 0` bottom, `y = 1` top).
    fn pointer(&mut self, _norm_x: f32, _norm_y: f32, _pressed: bool) {}

    /// Mouse wheel / trackpad zoom event at normalized `(norm_x, norm_y)`.
    fn wheel(&mut self, _norm_x: f32, _norm_y: f32, _delta_y: f32) {}

    /// Called after the canvas surface is resized to non-zero pixel dimensions.
    fn resize(&mut self, _gpu: &GpuContext, _width: u32, _height: u32) {}

    /// Optional world-space coordinate bounds for synchronized SVG axes & crosshair.
    fn bounds(&self) -> Option<ViewBounds> {
        None
    }

    /// Optional JSON-encoded KPI strip: `[{"label":"...","value":"..."}]`.
    fn metrics(&self) -> Option<String> {
        None
    }

    /// Optional custom SVG inner markup rendered inside `.gizmo-overlay`
    /// in the stage's CSS pixel coordinate system (`0..width`, `0..height`).
    fn overlay_svg(&self, _width: f32, _height: f32) -> Option<String> {
        None
    }

    /// Advance simulation by `dt` seconds and render into `view`.
    fn frame(&mut self, gpu: &GpuContext, view: &wgpu::TextureView, dt: f32);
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
    fn workgroups_for_rounds_up() {
        assert_eq!(workgroups_for(0, 256), 0);
        assert_eq!(workgroups_for(1, 256), 1);
        assert_eq!(workgroups_for(256, 256), 1);
        assert_eq!(workgroups_for(257, 256), 2);
        assert_eq!(workgroups_for(50_000, 256), 196);
    }
}

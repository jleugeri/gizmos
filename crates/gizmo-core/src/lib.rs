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

/// Semantic parameter domain metadata advertised by a [`Gizmo`] so viewers can decide how
/// to present or disable controls without the gizmo dictating UI widgets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamType {
    Float {
        min: f32,
        max: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f32>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        unit: String,
    },
    Bool,
    Choice {
        options: Vec<String>,
    },
    Step {
        count: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        labels: Vec<String>,
    },
}

fn default_true() -> bool {
    true
}

/// Semantic parameter descriptor exposed by a [`Gizmo`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamSpec {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: ParamType,
    pub default: f32,
    #[serde(default = "default_true")]
    pub writable: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Shown in automatically generated nav bars (default). `false` keeps a parameter listed
    /// for authored layouts and tools without adding it to every auto bar.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub auto_nav: bool,
}

fn is_true(b: &bool) -> bool {
    *b
}

impl ParamSpec {
    /// Writable float parameter shown as a slider.
    pub fn float(
        id: &str,
        label: &str,
        min: f32,
        max: f32,
        step: f32,
        unit: &str,
        default: f32,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ParamType::Float {
                min,
                max,
                step: Some(step),
                unit: unit.into(),
            },
            default,
            writable: true,
            enabled: true,
            auto_nav: true,
        }
    }

    /// Writable on/off parameter (`0.0` / `1.0`).
    pub fn boolean(id: &str, label: &str, default: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ParamType::Bool,
            default: if default { 1.0 } else { 0.0 },
            writable: true,
            enabled: true,
            auto_nav: true,
        }
    }

    /// Writable choice; the value is the option index.
    pub fn choice(id: &str, label: &str, options: &[&str], default: usize) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ParamType::Choice {
                options: options.iter().map(|o| (*o).to_string()).collect(),
            },
            default: default as f32,
            writable: true,
            enabled: true,
            auto_nav: true,
        }
    }
}

/// Semantic discrete action descriptor exposed by a [`Gizmo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub id: String,
    pub label: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// A view channel a [`Gizmo`] can drive (`poll_view` / `view_input` / `configure_view` id).
///
/// Deserializes from a bare string too (`"schema"`), the format of older engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ViewSpecRaw")]
pub struct ViewSpec {
    /// Channel id, e.g. `"schema"`, `"activity"`, `"nav"`, `"main"`.
    pub id: String,
    /// Human label, e.g. `"Schematic"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Viewer kinds that can render this channel, e.g. `["svg"]`, `["timeline"]`, `["gpu"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// An instance may leave this channel without a view.
    #[serde(default)]
    pub optional: bool,
    /// Several views may attach to this channel (e.g. two `nav` toolbars).
    #[serde(default)]
    pub multiple: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ViewSpecRaw {
    Id(String),
    Full {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        kinds: Vec<String>,
        #[serde(default)]
        optional: bool,
        #[serde(default)]
        multiple: bool,
    },
}

impl From<ViewSpecRaw> for ViewSpec {
    fn from(raw: ViewSpecRaw) -> Self {
        match raw {
            ViewSpecRaw::Id(id) => Self::new(id, "", &[]),
            ViewSpecRaw::Full {
                id,
                label,
                kinds,
                optional,
                multiple,
            } => Self {
                id,
                label,
                kinds,
                optional,
                multiple,
            },
        }
    }
}

impl ViewSpec {
    pub fn new(id: impl Into<String>, label: impl Into<String>, kinds: &[&str]) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kinds: kinds.iter().map(|k| (*k).to_string()).collect(),
            optional: false,
            multiple: false,
        }
    }

    /// The common SVG schematic channel.
    pub fn schema() -> Self {
        Self::new("schema", "Schematic", &["svg"])
    }

    /// The common timeline channel.
    pub fn activity() -> Self {
        Self::new("activity", "Timeline", &["timeline"]).optional()
    }

    /// The common controls channel; any number of `nav` views may attach.
    pub fn nav() -> Self {
        Self::new("nav", "Controls", &["nav"]).optional().multiple()
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }
}

/// A named value a [`Gizmo`] publishes in its view patches (`data-readout="<id>"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadoutSpec {
    pub id: String,
    pub label: String,
    /// `"text"` (e.g. a caption) or `"number"`.
    #[serde(default = "default_readout_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
}

fn default_readout_kind() -> String {
    "text".into()
}

impl ReadoutSpec {
    pub fn text(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: "text".into(),
            unit: String::new(),
        }
    }

    pub fn number(
        id: impl Into<String>,
        label: impl Into<String>,
        unit: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: "number".into(),
            unit: unit.into(),
        }
    }
}

/// Self-description of what views, parameters, actions, and readouts a configured [`Gizmo`]
/// supports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GizmoCapabilities {
    #[serde(default)]
    pub views: Vec<ViewSpec>,
    #[serde(default)]
    pub params: Vec<ParamSpec>,
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readouts: Vec<ReadoutSpec>,
}

impl ActionSpec {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            enabled: true,
        }
    }
}

impl GizmoCapabilities {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Core trait implemented by every interactive gizmo using the open View Protocol.
pub trait Gizmo {
    /// Load a per-instance JSON config (an instance's `engine/config.json`, or `config` in a page manifest).
    fn load_config(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }

    /// Return semantic capabilities (supported views, parameters, and actions) as JSON.
    fn capabilities_json(&self) -> Option<String> {
        None
    }

    /// Set a scalar UI control value (`data-ui-value="<name>"`).
    fn set_ui_value(&mut self, _name: &str, _value: f32) {}

    /// Read back a UI control value if Rust updated it internally (e.g. via canvas/SVG drag or playback).
    fn get_ui_value(&self, _name: &str) -> Option<f32> {
        None
    }

    /// Handle discrete button actions (`data-action="<name>"`).
    fn action(&mut self, _name: &str) {}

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
    fn capabilities_json_serializes_all_param_variants() {
        let caps = GizmoCapabilities {
            views: vec![ViewSpec::schema(), ViewSpec::activity(), ViewSpec::nav()],
            params: vec![
                ParamSpec {
                    id: "plateau_ms".into(),
                    label: "Plateau".into(),
                    kind: ParamType::Float {
                        min: 15.0,
                        max: 220.0,
                        step: Some(5.0),
                        unit: "ms".into(),
                    },
                    default: 100.0,
                    writable: true,
                    enabled: true,
                    auto_nav: true,
                },
                ParamSpec {
                    id: "rolling".into(),
                    label: "Rolling".into(),
                    kind: ParamType::Bool,
                    default: 0.0,
                    writable: true,
                    enabled: true,
                    auto_nav: true,
                },
                ParamSpec {
                    id: "preset".into(),
                    label: "Scenario".into(),
                    kind: ParamType::Choice {
                        options: vec!["A".into(), "B".into()],
                    },
                    default: 0.0,
                    writable: true,
                    enabled: true,
                    auto_nav: true,
                },
                ParamSpec {
                    id: "step".into(),
                    label: "Step".into(),
                    kind: ParamType::Step {
                        count: 3,
                        labels: vec!["Idle".into(), "Charge".into(), "Hold".into()],
                    },
                    default: 0.0,
                    writable: true,
                    enabled: false,
                    auto_nav: true,
                },
            ],
            actions: vec![ActionSpec {
                id: "pause".into(),
                label: "Pause".into(),
                enabled: true,
            }],
            readouts: vec![ReadoutSpec::text("caption", "Caption")],
        };

        let parsed: serde_json::Value = serde_json::from_str(&caps.to_json()).unwrap();
        assert_eq!(parsed["views"][0]["id"], "schema");
        assert_eq!(parsed["views"][0]["kinds"][0], "svg");
        assert_eq!(parsed["views"][2]["multiple"], true);
        assert_eq!(parsed["readouts"][0]["id"], "caption");
        let back: GizmoCapabilities = serde_json::from_str(&caps.to_json()).unwrap();
        assert_eq!(back, caps);
        assert_eq!(parsed["params"][0]["kind"], "float");
        assert_eq!(parsed["params"][0]["unit"], "ms");
        assert_eq!(parsed["params"][0]["enabled"], true);
        assert_eq!(parsed["params"][1]["kind"], "bool");
        assert_eq!(parsed["params"][2]["kind"], "choice");
        assert_eq!(parsed["params"][3]["kind"], "step");
        assert_eq!(parsed["params"][3]["count"], 3);
        assert_eq!(parsed["params"][3]["enabled"], false);
        assert_eq!(parsed["actions"][0]["id"], "pause");
        assert_eq!(parsed["actions"][0]["enabled"], true);
    }

    #[test]
    fn legacy_string_views_still_parse() {
        let caps: GizmoCapabilities =
            serde_json::from_str(r#"{"views":["schema","nav"],"params":[],"actions":[]}"#).unwrap();
        assert_eq!(caps.views[0].id, "schema");
        assert!(caps.views[0].kinds.is_empty());
        assert!(caps.readouts.is_empty());
    }
}

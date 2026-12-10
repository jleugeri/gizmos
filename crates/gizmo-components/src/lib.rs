//! Core gizmo components (docs/packages.md): the parts most gizmos are built from.
//!
//! | Component | Block (type) | View |
//! |---|---|---|
//! | [`SvgView`] | `/views/<slot>` ([`KEYED_SVG`]: a drawing and its keyframes) | `svg` |
//! | [`NavBar`] | `/views/<slot>` ([`CONTROLS`]: rules; optional) | `nav`, computed from the interface |
//! | [`FileInput`] | any pointer ([`ASSET`]: a file of the instance) | — |
//! | [`timeline`], [`gpu`] | — (driven by the engine) | `timeline`, `gpu` |
//!
//! ```ignore
//! Package::new("inverter", "CMOS inverter", env!("CARGO_PKG_VERSION"))
//!     .component(SvgView::new("schema").label("Schematic"))
//!     .component(NavBar::new("nav").rules(Controls { hide: vec!["i(*)".into()], ..Default::default() }))
//!     .view(gpu("plot").prop("xLabel", "t"))
//! ```

pub mod asset;
pub mod controls;
pub mod svg;

pub use asset::{ASSET, FileInput};
pub use controls::{CONTROLS, Controls, NavBar};
pub use svg::{KEYED_SVG, KeyedSvg, SvgSource, SvgView, frame_at, render_frame};

use gizmo_package::ViewSlot;

/// A `timeline` view (the engine draws it; settings via [`ViewSlot::prop`]).
pub fn timeline(slot: &str) -> ViewSlot {
    ViewSlot::new(slot, "timeline")
}

/// A `gpu` view (the engine renders it; settings such as `xLabel`, `yLog` via [`ViewSlot::prop`]).
pub fn gpu(slot: &str) -> ViewSlot {
    ViewSlot::new(slot, "gpu")
}

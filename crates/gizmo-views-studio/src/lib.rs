//! Studio tabs for the built-in view kinds: svg, timeline, gpu and custom kinds (`ui/basic.js`),
//! and the nav control-bar editor (`ui/nav.js`).

use gizmo_plugin::{StaticTarget, StudioTab, UiAssets};

pub const BASIC_VIEWS: StudioTab = StudioTab {
    id: "views",
    label: "Views",
    targets: &[
        StaticTarget::ViewKind("svg"),
        StaticTarget::ViewKind("timeline"),
        StaticTarget::ViewKind("gpu"),
        StaticTarget::ViewKind("*"),
    ],
    ui: UiAssets {
        entry: "basic.js",
        files: &[("basic.js", include_str!("../ui/basic.js"))],
    },
};

pub const NAV: StudioTab = StudioTab {
    id: "nav",
    label: "Control bar",
    targets: &[StaticTarget::ViewKind("nav")],
    ui: UiAssets {
        entry: "nav.js",
        files: &[("nav.js", include_str!("../ui/nav.js"))],
    },
};

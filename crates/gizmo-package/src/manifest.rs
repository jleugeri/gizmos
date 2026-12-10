//! The manifest: what a package tells Studio about its instances.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::TypeRef;

/// Version of the package contract (the exported functions and this manifest format).
pub const CONTRACT: u32 = 2;

/// Everything Studio needs to set up instances of a package: their blocks, the views the gizmo
/// shows, and which editors and adaptors fill each block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub contract: u32,
    pub id: String,
    pub label: String,
    /// What the gizmo is, in a sentence or two (Studio's gizmo menu).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The package version (its crate's).
    pub version: String,
    pub blocks: Vec<BlockSpec>,
    pub views: Vec<ViewSlot>,
    /// Views of block editors that the package places itself (see [`Panel`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
    /// Instances to start from (the first is the package's own example), by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<ExampleRef>,
}

/// An example instance a package offers (see [`crate::GizmoPackage::example`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExampleRef {
    pub id: String,
    pub label: String,
}

impl Manifest {
    pub fn block(&self, at: &str) -> Option<&BlockSpec> {
        self.blocks.iter().find(|b| b.at == at)
    }
}

/// One block of the instance document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockSpec {
    /// JSON Pointer into the instance document (`/network`, `/views/neuron`).
    pub at: String,
    pub label: String,
    /// The type the block requires. With `adaptors`, it may hold another type instead.
    #[serde(rename = "type")]
    pub ty: TypeRef,
    /// JSON Schema of the block's value, when the package knows it (always for `gizmo/form@1`).
    /// Studio builds its fallback form from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// Where its editor goes: a tab in the main pane, or a box in the sidebar.
    pub place: Place,
    /// The instance may leave it out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
    /// Ways to produce the block from another block instead of holding it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adaptors: Vec<AdaptorUse>,
    /// For blocks that reference files (`gizmo/asset@1`): the file formats they accept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// The value the block starts with when it is set (a new instance's, or Studio's when the
    /// user sets an optional block or generates another block from it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// The adaptor whose settings it holds (`player/import@1`): it matters only while a block is
    /// made by that adaptor (Studio hides it, unset, otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_of: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// A tab in the main pane, next to Preview (big visual editors).
    Main,
    /// A box in the sidebar (parameters, options, file pickers).
    #[default]
    Sidebar,
    /// Nowhere: the package sets the block itself, or it is generated (an adapted drawing).
    Hidden,
}

/// One view of a block's editor, placed by the package: view `view` of editor `editor` (an
/// in-page editor module, docs/packages.md), editing block `block`, as a tab in the main pane or a
/// box in the sidebar, in the order the package lists them. A block with panels is edited only
/// through them. Studio's Preview is a view of its built-in editor `studio` over the whole
/// instance (block `""`, [`Panel::studio`]); a package may move or hide it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    pub editor: String,
    pub view: String,
    pub block: String,
    pub place: Place,
    /// The tab's or box's title; the view's own label when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl Panel {
    /// In the sidebar unless [`main`](Self::main).
    pub fn new(editor: &str, view: &str, block: &str) -> Self {
        Self {
            editor: editor.into(),
            view: view.into(),
            block: block.into(),
            place: Place::Sidebar,
            label: String::new(),
        }
    }

    /// One of Studio's own views (`preview`).
    pub fn studio(view: &str) -> Self {
        Self::new("studio", view, "")
    }

    pub fn main(mut self) -> Self {
        self.place = Place::Main;
        self
    }

    /// Not shown at all (for Studio's own views, which otherwise go where Studio puts them).
    pub fn hidden(mut self) -> Self {
        self.place = Place::Hidden;
        self
    }

    pub fn labelled(mut self, label: &str) -> Self {
        self.label = label.into();
        self
    }
}

/// An adaptor that can produce a block from another block of the instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdaptorUse {
    /// Adaptor id, versioned like a type (`dpc/layout@1`).
    pub id: String,
    /// The block it reads (JSON Pointer).
    pub from: String,
    /// The type it reads.
    pub from_type: TypeRef,
}

/// A view of the gizmo: a slot the page shows, the viewer kind that shows it, and the block its
/// content comes from (if any).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewSlot {
    pub slot: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    /// The viewer's settings for every instance of the gizmo (an aspect ratio, axis labels).
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub props: serde_json::Map<String, Value>,
}

impl ViewSlot {
    pub fn new(slot: &str, kind: &str) -> Self {
        Self {
            slot: slot.into(),
            kind: kind.into(),
            label: String::new(),
            block: None,
            props: serde_json::Map::new(),
        }
    }

    /// A viewer setting for every instance (`aspect_ratio`, `xLabel`, …).
    pub fn prop(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.props.insert(key.into(), value.into());
        self
    }

    /// The block this view shows.
    pub fn showing(mut self, block: &str) -> Self {
        self.block = Some(block.into());
        self
    }

    pub fn labelled(mut self, label: &str) -> Self {
        self.label = label.into();
        self
    }
}

//! The manifest: what a package tells Studio about its instances.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::TypeRef;

/// Version of the package contract (the exported functions and this manifest format).
pub const CONTRACT: u32 = 1;

/// Everything Studio needs to set up instances of a package: their blocks, the views the gizmo
/// shows, and which editors and adaptors fill each block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub contract: u32,
    pub id: String,
    pub label: String,
    /// The package version (its crate's).
    pub version: String,
    pub blocks: Vec<BlockSpec>,
    pub views: Vec<ViewSlot>,
    /// The package has a demo instance (`demo`).
    #[serde(default)]
    pub demo: bool,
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
    /// Editors (URLs) the package suggests for this block's type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_editors: Vec<String>,
    /// For blocks that reference files (`gizmo/asset@1`): the file formats they accept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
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

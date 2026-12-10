//! The gizmo package contract (docs/packages.md): what a compiled gizmo tells Studio.
//!
//! A gizmo is one crate. It implements [`GizmoPackage`] (usually by building a [`Package`] from
//! components) and exports it with [`export!`]. Studio, the native `gizmo` and an uploaded module
//! all call the same functions:
//!
//! - `manifest`: the blocks an instance consists of (typed, at JSON Pointers), where their editors
//!   go, which adaptors can fill them, and the views;
//! - `validate`: problems, each at a JSON Pointer, so Studio can show them in the right editor;
//! - `generate`: the files derived from an instance, with their provenance;
//! - `interface`: what an instance provides and consumes;
//! - `create`: run an instance.
//!
//! A package may also bring editors for its blocks' types ([`Editor`]), which a Studio built with
//! it serves itself.

mod builder;
mod editor;
mod export;
pub mod instance;
pub mod interface;
pub mod issue;
pub mod manifest;
mod package;
pub mod tool;
pub mod types;

pub use builder::{Adaptor, Block, Component, DrawFn, LIVE, Package, adaptor, live_adaptor};
pub use editor::{Editor, EditorInfo};
pub use instance::{Adapted, AssetRef, Generated, Instance, Provenance};
pub use interface::Interface;
pub use issue::{Issue, Severity};
pub use manifest::{BlockSpec, CONTRACT, ExampleRef, Manifest, Panel, Place, ViewSlot};
pub use package::{GizmoPackage, Packages, instance_from, issues_json};
pub use tool::{Tool, ToolFn, ToolResult};
pub use types::TypeRef;

/// Re-exports for [`export!`]; not part of the API.
#[doc(hidden)]
pub mod __private {
    pub use gizmo_core;
    pub use serde_json;
    #[cfg(target_arch = "wasm32")]
    pub use {js_sys, wasm_bindgen, web_sys};

    /// `package_create_gpu`: a GizmoHandle on `canvas`, as a Promise.
    #[cfg(target_arch = "wasm32")]
    pub fn create_gpu_promise(
        packages: &'static crate::Packages,
        id: String,
        doc: String,
        assets: std::collections::BTreeMap<String, Vec<u8>>,
        view_id: String,
        canvas: web_sys::HtmlCanvasElement,
    ) -> js_sys::Promise {
        use wasm_bindgen::JsValue;
        wasm_bindgen_futures::future_to_promise(async move {
            let inst = crate::instance_from(&doc, assets).map_err(|e| JsValue::from_str(&e))?;
            #[cfg(feature = "gpu")]
            {
                let handle = gizmo_core::wasm::create_gizmo_with(view_id, canvas, |gpu| {
                    packages.create_gpu(&id, &inst, gpu)
                })
                .await?;
                Ok(JsValue::from(handle))
            }
            #[cfg(not(feature = "gpu"))]
            {
                let _ = (packages, id, inst, view_id, canvas);
                Err(JsValue::from_str(
                    "this package module was built without WebGPU (gizmo-package feature `gpu`)",
                ))
            }
        })
    }
}

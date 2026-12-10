//! The contract a compiled gizmo exposes, and a set of packages in one module.

use std::collections::BTreeMap;

use gizmo_core::Gizmo;
use serde_json::Value;

use crate::{Generated, Instance, Interface, Issue, Manifest};

/// A gizmo package: one gizmo, described to Studio. Implement it directly, or build one from
/// components with [`crate::Package`].
pub trait GizmoPackage: Send + Sync {
    /// The blocks of an instance, their types and editors, and the views.
    fn manifest(&self) -> Manifest;

    /// Editors it brings for its blocks' types (served by a Studio built with it).
    fn editors(&self) -> Vec<crate::Editor> {
        Vec::new()
    }

    /// Tools it offers agents for its blocks (see [`crate::tool`]).
    fn tools(&self) -> Vec<crate::Tool> {
        Vec::new()
    }

    /// Its drawing `name` of `value` (an SVG document), if it has one: what its editors and
    /// views draw with, so a domain is drawn by one piece of Rust.
    fn draw(&self, _name: &str, _value: &serde_json::Value) -> Option<Result<String, String>> {
        None
    }

    /// Example instance `id` (one of the manifest's `examples`).
    fn example(&self, _id: &str) -> Option<Instance> {
        None
    }

    /// The first example, if there is one.
    fn demo(&self) -> Option<Instance> {
        let id = self.manifest().examples.first()?.id.clone();
        self.example(&id)
    }

    /// A new, empty instance: every required block with a default holds it; the rest is missing.
    fn blank(&self) -> Instance {
        let m = self.manifest();
        let mut inst = Instance::new(&m.id, &m.version);
        for b in m.blocks {
            if let (false, Some(v)) = (b.optional, b.default) {
                inst.set(&b.at, v).expect("a block pointer");
            }
        }
        inst
    }

    /// Problems in `inst`, each at a JSON Pointer.
    fn validate(&self, inst: &Instance) -> Vec<Issue>;

    /// The files derived from `inst` (adapted blocks, drawings, keyframes), with provenance.
    fn generate(&self, inst: &Instance) -> Result<Generated, Vec<Issue>>;

    /// What `inst` provides and consumes.
    fn interface(&self, inst: &Instance) -> Result<Interface, Vec<Issue>>;

    /// `inst` with its adapted blocks filled in (what the engine and components see). Studio
    /// uses it to turn an adapted block into a held copy.
    fn resolve(&self, inst: &Instance) -> Result<Instance, Vec<Issue>> {
        Ok(inst.clone())
    }

    /// Run `inst` (an engine without a GPU).
    fn create(&self, inst: &Instance) -> Result<Box<dyn Gizmo>, Vec<Issue>>;

    /// Run `inst` with a WebGPU canvas (`gpu` feature); engines that need no GPU ignore it.
    #[cfg(feature = "gpu")]
    fn create_gpu(
        &self,
        inst: &Instance,
        _gpu: &gizmo_core::GpuContext,
    ) -> Result<Box<dyn Gizmo>, Vec<Issue>> {
        self.create(inst)
    }
}

/// The packages of one module (one for an uploaded gizmo, several for a Studio). The exported
/// functions (see [`crate::export`]) and the native `gizmo` go through this.
#[derive(Default)]
pub struct Packages {
    packages: Vec<Box<dyn GizmoPackage>>,
}

impl Packages {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a package; panics if one with the same id is already there.
    pub fn add(&mut self, p: impl GizmoPackage + 'static) -> &mut Self {
        let id = p.manifest().id;
        assert!(self.get(&id).is_none(), "package `{id}` added twice");
        self.packages.push(Box::new(p));
        self
    }

    pub fn get(&self, id: &str) -> Option<&dyn GizmoPackage> {
        self.packages
            .iter()
            .find(|p| p.manifest().id == id)
            .map(|p| p.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn GizmoPackage> {
        self.packages.iter().map(|p| p.as_ref())
    }

    pub fn manifests(&self) -> Vec<Manifest> {
        self.iter().map(|p| p.manifest()).collect()
    }

    fn package(&self, id: &str) -> Result<&dyn GizmoPackage, Vec<Issue>> {
        self.get(id)
            .ok_or_else(|| vec![Issue::error("/gizmo", format!("no package `{id}` here"))])
    }

    /// The package `inst` names in its `gizmo` field.
    pub fn for_instance(&self, inst: &Instance) -> Result<&dyn GizmoPackage, Vec<Issue>> {
        let (id, _) = inst.package().ok_or_else(|| {
            vec![Issue::error(
                "/gizmo",
                "expected `\"gizmo\": \"<package>@<version>\"`",
            )]
        })?;
        self.package(id)
    }

    // JSON-level entry points (shared by the WASM exports and the native CLI) -----------------

    /// The editors of all packages, each once (by id).
    pub fn editors(&self) -> Vec<crate::Editor> {
        let mut out: Vec<crate::Editor> = Vec::new();
        for p in self.iter() {
            for e in p.editors() {
                if !out.iter().any(|x| x.id == e.id) {
                    out.push(e);
                }
            }
        }
        out
    }

    /// Every package's tools, each name once (the first package's).
    pub fn tools(&self) -> Vec<crate::Tool> {
        let mut out: Vec<crate::Tool> = Vec::new();
        for p in self.iter() {
            for t in p.tools() {
                if !out.iter().any(|o| o.name == t.name) {
                    out.push(t);
                }
            }
        }
        out
    }

    /// Package `id`'s drawing `name` of `value_json`.
    pub fn draw(&self, id: &str, name: &str, value_json: &str) -> Result<String, String> {
        let p = self.get(id).ok_or_else(|| format!("no package `{id}`"))?;
        let value: serde_json::Value =
            serde_json::from_str(value_json).map_err(|e| e.to_string())?;
        p.draw(name, &value)
            .unwrap_or_else(|| Err(format!("`{id}` has no drawing `{name}`")))
    }

    pub fn editors_json(&self) -> String {
        let infos: Vec<_> = self.editors().iter().map(|e| e.info()).collect();
        serde_json::to_string(&infos).expect("editors serialize")
    }

    pub fn manifests_json(&self) -> String {
        serde_json::to_string(&self.manifests()).expect("manifests serialize")
    }

    /// A package's views (JSON array): what a page lays out.
    pub fn views_json(&self, id: &str) -> Option<String> {
        let views = self.get(id)?.manifest().views;
        Some(serde_json::to_string(&views).expect("views serialize"))
    }

    /// Package `id`'s example `example` (an instance document).
    pub fn example_json(&self, id: &str, example: &str) -> Option<String> {
        self.get(id)?.example(example).map(|i| i.doc.to_string())
    }

    /// Issues as JSON (an empty list when the instance is fine).
    pub fn validate_json(&self, id: &str, inst: &Instance) -> String {
        let issues = match self.package(id) {
            Ok(p) => p.validate(inst),
            Err(e) => e,
        };
        issues_json(&issues)
    }

    /// Generated files (with `provenance.json`), or the issues as JSON.
    pub fn generate(&self, id: &str, inst: &Instance) -> Result<BTreeMap<String, Vec<u8>>, String> {
        self.package(id)
            .and_then(|p| p.generate(inst))
            .map(Generated::into_files)
            .map_err(|e| issues_json(&e))
    }

    /// The interface as JSON, or the issues as JSON.
    pub fn interface_json(&self, id: &str, inst: &Instance) -> Result<String, String> {
        self.package(id)
            .and_then(|p| p.interface(inst))
            .map(|i| serde_json::to_string(&i).expect("interface serializes"))
            .map_err(|e| issues_json(&e))
    }

    /// The resolved instance document (JSON text).
    pub fn resolve_json(&self, id: &str, inst: &Instance) -> Result<String, String> {
        self.package(id)
            .and_then(|p| p.resolve(inst))
            .map(|r| r.doc.to_string())
            .map_err(|e| issues_json(&e))
    }

    pub fn create(&self, id: &str, inst: &Instance) -> Result<Box<dyn Gizmo>, String> {
        self.package(id)
            .and_then(|p| p.create(inst))
            .map_err(|e| issues_json(&e))
    }

    #[cfg(feature = "gpu")]
    pub fn create_gpu(
        &self,
        id: &str,
        inst: &Instance,
        gpu: &gizmo_core::GpuContext,
    ) -> Result<Box<dyn Gizmo>, String> {
        self.package(id)
            .and_then(|p| p.create_gpu(inst, gpu))
            .map_err(|e| issues_json(&e))
    }
}

/// Issues as a JSON array.
pub fn issues_json(issues: &[Issue]) -> String {
    serde_json::to_string(issues).expect("issues serialize")
}

/// An instance from a document's JSON text and its assets.
pub fn instance_from(
    doc_json: &str,
    assets: BTreeMap<String, Vec<u8>>,
) -> Result<Instance, String> {
    let doc: Value = serde_json::from_str(doc_json).map_err(|e| {
        issues_json(&[Issue::error(
            "",
            format!("instance document is not JSON: {e}"),
        )])
    })?;
    Ok(Instance { doc, assets })
}

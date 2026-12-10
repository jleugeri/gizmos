//! Building a package from components: blocks, adaptors, views, an engine, extra checks.
//!
//! ```ignore
//! Package::new("dpc-replay", "DPC trace replay", env!("CARGO_PKG_VERSION"))
//!     .block(Block::typed::<Network>("/network", "dpc/network@1", "Network").main())
//!     .block(Block::typed::<KeyedSvg>("/views/neuron", "gizmo/keyed-svg@1", "Neuron drawing").main())
//!     .adapt("/views/neuron", "/network", DpcLayout)
//!     .component(SvgViewer::new("neuron", "/views/neuron"))
//!     .engine(|inst| Ok(Box::new(Replayer::new(&inst.typed::<Engine>("/engine")?)?)))
//! ```

use std::collections::BTreeMap;
use std::sync::Arc;

use gizmo_core::{Gizmo, GizmoCapabilities};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::instance::{RESOLVED_INSTANCE, from_value};
use crate::issue::has_errors;
use crate::manifest::{AdaptorUse, BlockSpec, CONTRACT, Panel, Place, ViewSlot};
use crate::{Generated, GizmoPackage, Instance, Interface, Issue, Manifest, Provenance, TypeRef};

type Check = Arc<dyn Fn(&Value) -> Vec<Issue> + Send + Sync>;
type EngineFn = Arc<dyn Fn(&Instance) -> Result<Box<dyn Gizmo>, Vec<Issue>> + Send + Sync>;
type CapsFn = Arc<dyn Fn(&Instance) -> Result<GizmoCapabilities, Vec<Issue>> + Send + Sync>;
#[cfg(feature = "gpu")]
type GpuEngineFn = Arc<
    dyn Fn(&Instance, &gizmo_core::GpuContext) -> Result<Box<dyn Gizmo>, Vec<Issue>> + Send + Sync,
>;
type InstanceCheck = Arc<dyn Fn(&Instance, &mut Vec<Issue>) + Send + Sync>;
/// An instance with adapted blocks filled in, the adaptor used per block, and warnings.
type Ready = (Instance, BTreeMap<String, String>, Vec<Issue>);

/// One block: its description for the manifest, how to check a value, and a default value.
#[derive(Clone)]
pub struct Block {
    pub spec: BlockSpec,
    check: Option<Check>,
    default: Option<Value>,
}

impl Block {
    /// A block of type `ty` holding a `T`: its JSON Schema comes from `T`, and a value is checked
    /// by reading it as a `T` (errors point inside the block).
    pub fn typed<T: JsonSchema + DeserializeOwned>(at: &str, ty: &str, label: &str) -> Self {
        let schema = serde_json::to_value(schemars::schema_for!(T)).expect("schema serializes");
        let check: Check = Arc::new(|v: &Value| match from_value::<T>(v) {
            Ok(_) => Vec::new(),
            Err(i) => vec![i],
        });
        Self {
            spec: spec(at, TypeRef::new(ty), label, Some(schema)),
            check: Some(check),
            default: None,
        }
    }

    /// A plain form block (`gizmo/form@1`) holding a `T`.
    pub fn form<T: JsonSchema + DeserializeOwned>(at: &str, label: &str) -> Self {
        Self::typed::<T>(at, crate::types::FORM, label)
    }

    /// A block of type `ty` the package does not check itself (its editors and components do).
    pub fn opaque(at: &str, ty: &str, label: &str) -> Self {
        Self {
            spec: spec(at, TypeRef::new(ty), label, None),
            check: None,
            default: None,
        }
    }

    /// Edited in a tab of the main pane.
    pub fn main(mut self) -> Self {
        self.spec.place = Place::Main;
        self
    }

    /// Edited in a box of the sidebar (the default).
    pub fn sidebar(mut self) -> Self {
        self.spec.place = Place::Sidebar;
        self
    }

    /// The instance may leave it out.
    pub fn optional(mut self) -> Self {
        self.spec.optional = true;
        self
    }

    /// File formats a file-referencing block accepts (`event-trace@1`).
    pub fn accepts(mut self, formats: &[&str]) -> Self {
        self.spec.accepts = formats.iter().map(|f| f.to_string()).collect();
        self
    }

    /// The value a new instance starts with.
    pub fn default_value(mut self, v: Value) -> Self {
        self.default = Some(v);
        self
    }

    fn check(&self, v: &Value) -> Vec<Issue> {
        self.check.as_ref().map(|c| c(v)).unwrap_or_default()
    }
}

fn spec(at: &str, ty: TypeRef, label: &str, schema: Option<Value>) -> BlockSpec {
    assert!(
        at.starts_with('/'),
        "block pointer `{at}` must start with `/`"
    );
    BlockSpec {
        at: at.into(),
        label: label.into(),
        ty,
        schema,
        place: Place::Sidebar,
        optional: false,
        adaptors: Vec::new(),
        accepts: Vec::new(),
        default: None,
    }
}

/// Turns a block of one type into a value of another (`dpc/network@1` → `gizmo/keyed-svg@1`).
/// Runs without any editor: in `validate`, `generate`, and the native `gizmo`.
pub trait Adaptor: Send + Sync {
    /// Versioned like a type: `dpc/layout@1`.
    fn id(&self) -> String;
    fn from(&self) -> TypeRef;
    fn to(&self) -> TypeRef;
    /// Adapt `source`; issues point into `source` (they are moved below its block).
    fn adapt(&self, source: &Value, inst: &Instance) -> Result<Value, Vec<Issue>>;
}

/// An adaptor from a function.
pub fn adaptor(
    id: &str,
    from: &str,
    to: &str,
    f: impl Fn(&Value, &Instance) -> Result<Value, Vec<Issue>> + Send + Sync + 'static,
) -> impl Adaptor {
    struct FnAdaptor<F> {
        id: String,
        from: TypeRef,
        to: TypeRef,
        f: F,
    }
    impl<F: Fn(&Value, &Instance) -> Result<Value, Vec<Issue>> + Send + Sync> Adaptor for FnAdaptor<F> {
        fn id(&self) -> String {
            self.id.clone()
        }
        fn from(&self) -> TypeRef {
            self.from.clone()
        }
        fn to(&self) -> TypeRef {
            self.to.clone()
        }
        fn adapt(&self, source: &Value, inst: &Instance) -> Result<Value, Vec<Issue>> {
            (self.f)(source, inst)
        }
    }
    FnAdaptor {
        id: id.into(),
        from: TypeRef::new(from),
        to: TypeRef::new(to),
        f,
    }
}

/// A reusable part of a gizmo (a viewer, an engine wrapper, controls, a domain crate's blocks).
/// Every method sees the instance with adapted blocks already filled in; `validate` and `generate`
/// also see the instance's whole interface (the engine's plus every component's).
pub trait Component: Send + Sync {
    fn blocks(&self) -> Vec<Block> {
        Vec::new()
    }
    fn views(&self) -> Vec<ViewSlot> {
        Vec::new()
    }
    /// Ways it can fill blocks from other blocks: `(block, from, adaptor)`, as [`Package::adapt`].
    fn adaptors(&self) -> Vec<(String, String, Arc<dyn Adaptor>)> {
        Vec::new()
    }
    /// Editors it brings for its blocks' types.
    fn editors(&self) -> Vec<crate::Editor> {
        Vec::new()
    }
    /// Drawings it offers (see [`Package::drawing`]): `(name, function)`.
    fn drawings(&self) -> Vec<(String, DrawFn)> {
        Vec::new()
    }
    /// Tools it offers agents for its blocks (see [`crate::tool`]).
    fn tools(&self) -> Vec<crate::Tool> {
        Vec::new()
    }
    /// What this component adds to the instance's interface (signals it provides or consumes).
    fn interface(&self, _inst: &Instance, _iface: &mut Interface) {}
    /// Checks that need more than one block (or more than the block's type).
    fn validate(&self, _inst: &Instance, _iface: &Interface, _issues: &mut Vec<Issue>) {}
    /// Files this component derives (paths relative to the instance's `generated/`).
    fn generate(
        &self,
        _inst: &Instance,
        _iface: &Interface,
        _files: &mut BTreeMap<String, Vec<u8>>,
        _issues: &mut Vec<Issue>,
    ) {
    }
}

impl Component for Block {
    fn blocks(&self) -> Vec<Block> {
        vec![self.clone()]
    }
}

impl Component for ViewSlot {
    fn views(&self) -> Vec<ViewSlot> {
        vec![self.clone()]
    }
}

struct AdaptorBinding {
    block: String,
    from: String,
    adaptor: Arc<dyn Adaptor>,
}

/// A [`GizmoPackage`] built from components.
pub struct Package {
    id: String,
    label: String,
    version: String,
    components: Vec<Box<dyn Component>>,
    adaptors: Vec<AdaptorBinding>,
    engine: Option<EngineFn>,
    /// A GPU engine's capabilities (it cannot be created without a canvas).
    caps: Option<CapsFn>,
    #[cfg(feature = "gpu")]
    gpu_engine: Option<GpuEngineFn>,
    checks: Vec<InstanceCheck>,
    demo: Option<Value>,
    places: Vec<(String, Place)>,
    panels: Vec<Panel>,
    description: String,
    drawings: Vec<(String, DrawFn)>,
}

/// A drawing: a value in, an SVG document (or what the drawing promises) out.
pub type DrawFn = Arc<dyn Fn(&Value) -> Result<String, String> + Send + Sync>;

impl Package {
    /// `version` is usually `env!("CARGO_PKG_VERSION")`.
    pub fn new(id: &str, label: &str, version: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            version: version.into(),
            components: Vec::new(),
            adaptors: Vec::new(),
            engine: None,
            caps: None,
            #[cfg(feature = "gpu")]
            gpu_engine: None,
            checks: Vec::new(),
            demo: None,
            places: Vec::new(),
            panels: Vec::new(),
            description: String::new(),
            drawings: Vec::new(),
        }
    }

    /// What the gizmo is, in a sentence or two (Studio's gizmo menu shows it).
    pub fn description(mut self, text: &str) -> Self {
        self.description = text.into();
        self
    }

    pub fn component(mut self, c: impl Component + 'static) -> Self {
        for (block, from, adaptor) in c.adaptors() {
            self.adaptors.push(AdaptorBinding {
                block,
                from,
                adaptor,
            });
        }
        self.components.push(Box::new(c));
        self
    }

    pub fn block(self, b: Block) -> Self {
        self.component(b)
    }

    pub fn view(self, v: ViewSlot) -> Self {
        self.component(v)
    }

    /// Moves block `at`'s editor (whichever component defines the block).
    pub fn place(mut self, at: &str, place: Place) -> Self {
        self.places.push((at.into(), place));
        self
    }

    /// Shows no editor for block `at`: the package sets it, or it is generated.
    pub fn hide(self, at: &str) -> Self {
        self.place(at, Place::Hidden)
    }

    /// Places a view of a block's editor ([`Panel`]); panels appear in the order they are added.
    pub fn panel(mut self, p: Panel) -> Self {
        self.panels.push(p);
        self
    }

    /// Block `block` may be produced from block `from` by `adaptor`.
    pub fn adapt(mut self, block: &str, from: &str, adaptor: impl Adaptor + 'static) -> Self {
        self.adaptors.push(AdaptorBinding {
            block: block.into(),
            from: from.into(),
            adaptor: Arc::new(adaptor),
        });
        self
    }

    /// How to run an instance (it sees adapted blocks filled in).
    pub fn engine(
        mut self,
        f: impl Fn(&Instance) -> Result<Box<dyn Gizmo>, Vec<Issue>> + Send + Sync + 'static,
    ) -> Self {
        self.engine = Some(Arc::new(f));
        self
    }

    /// How to run an instance on a WebGPU canvas, and its capabilities (computed without a GPU,
    /// for `interface`, controls and validation). Instances then only run in a browser.
    #[cfg(feature = "gpu")]
    pub fn gpu_engine(
        mut self,
        caps: impl Fn(&Instance) -> Result<GizmoCapabilities, Vec<Issue>> + Send + Sync + 'static,
        create: impl Fn(&Instance, &gizmo_core::GpuContext) -> Result<Box<dyn Gizmo>, Vec<Issue>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.caps = Some(Arc::new(caps));
        self.gpu_engine = Some(Arc::new(create));
        self
    }

    /// A check across blocks, run after every block is valid.
    pub fn check(mut self, f: impl Fn(&Instance, &mut Vec<Issue>) + Send + Sync + 'static) -> Self {
        self.checks.push(Arc::new(f));
        self
    }

    /// A drawing `name` of a value (an SVG document): editors draw with it (`package_draw`), so
    /// a domain is drawn by one piece of Rust.
    pub fn drawing(
        mut self,
        name: &str,
        f: impl Fn(&Value) -> Result<String, String> + Send + Sync + 'static,
    ) -> Self {
        self.drawings.push((name.into(), Arc::new(f)));
        self
    }

    /// The demo instance document (JSON text, e.g. `include_str!`). Panics if it is not JSON.
    pub fn with_demo(mut self, json: &str) -> Self {
        self.demo = Some(
            serde_json::from_str(json).unwrap_or_else(|e| panic!("demo of `{}`: {e}", self.id)),
        );
        self
    }

    fn blocks(&self) -> Vec<Block> {
        self.components.iter().flat_map(|c| c.blocks()).collect()
    }

    fn binding(&self, block: &str, by: &str) -> Option<&AdaptorBinding> {
        self.adaptors
            .iter()
            .find(|a| a.block == block && a.adaptor.id() == by)
    }

    fn package_ref(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    /// The instance with every adapted block replaced by its adaptor's output, and which adaptor
    /// produced each.
    fn resolve(&self, inst: &Instance) -> Result<(Instance, BTreeMap<String, String>), Vec<Issue>> {
        let mut out = inst.clone();
        let mut used = BTreeMap::new();
        let mut issues = Vec::new();
        for b in self.blocks() {
            let Some(marker) = inst.adapted(&b.spec.at) else {
                continue;
            };
            let Some(bind) = self.binding(&b.spec.at, &marker.by) else {
                continue;
            };
            let Some(source) = inst.get(&bind.from) else {
                continue;
            };
            match bind.adaptor.adapt(source, inst) {
                Ok(v) => {
                    for i in b.check(&v) {
                        issues.push(Issue::error(
                            b.spec.at.clone(),
                            format!(
                                "{} produced an invalid value at {}{}: {}",
                                marker.by, b.spec.at, i.at, i.message
                            ),
                        ));
                    }
                    if let Err(i) = out.set(&b.spec.at, v) {
                        issues.push(i);
                    }
                    used.insert(b.spec.at.clone(), marker.by);
                }
                Err(e) => issues.extend(e.into_iter().map(|i| i.under(&bind.from))),
            }
        }
        if has_errors(&issues) {
            Err(issues)
        } else {
            Ok((out, used))
        }
    }

    /// The interface of a resolved instance: the engine's, then every component's additions.
    fn full_interface(&self, resolved: &Instance) -> Result<Interface, Vec<Issue>> {
        let mut iface = Interface::default();
        if let Some(caps) = &self.caps {
            iface.merge(caps(resolved)?.into());
        } else if let Some(engine) = &self.engine {
            let g = engine(resolved)?;
            if let Some(caps) = g.capabilities_json() {
                let caps: GizmoCapabilities = serde_json::from_str(&caps)
                    .map_err(|e| vec![Issue::error("", format!("engine capabilities: {e}"))])?;
                iface.merge(caps.into());
            }
        }
        for c in &self.components {
            c.interface(resolved, &mut iface);
        }
        Ok(iface)
    }

    /// Validate, then resolve; Err if anything is an error.
    fn ready(&self, inst: &Instance) -> Result<Ready, Vec<Issue>> {
        let issues = self.validate(inst);
        if has_errors(&issues) {
            return Err(issues);
        }
        let (resolved, used) = self.resolve(inst)?;
        Ok((resolved, used, issues))
    }
}

impl GizmoPackage for Package {
    fn editors(&self) -> Vec<crate::Editor> {
        self.components.iter().flat_map(|c| c.editors()).collect()
    }

    fn tools(&self) -> Vec<crate::Tool> {
        self.components.iter().flat_map(|c| c.tools()).collect()
    }

    fn draw(&self, name: &str, value: &Value) -> Option<Result<String, String>> {
        if let Some((_, f)) = self.drawings.iter().find(|(n, _)| n == name) {
            return Some(f(value));
        }
        self.components
            .iter()
            .flat_map(|c| c.drawings())
            .find(|(n, _)| n == name)
            .map(|(_, f)| f(value))
    }

    fn resolve(&self, inst: &Instance) -> Result<Instance, Vec<Issue>> {
        self.ready(inst).map(|(resolved, _, _)| resolved)
    }

    fn manifest(&self) -> Manifest {
        let mut blocks: Vec<BlockSpec> = self
            .blocks()
            .into_iter()
            .map(|b| BlockSpec {
                default: b.default,
                ..b.spec
            })
            .collect();
        for (at, place) in &self.places {
            if let Some(b) = blocks.iter_mut().find(|b| &b.at == at) {
                b.place = *place;
            }
        }
        for a in &self.adaptors {
            let from_type = blocks
                .iter()
                .find(|b| b.at == a.from)
                .map(|b| b.ty.clone())
                .unwrap_or_else(|| a.adaptor.from());
            if let Some(b) = blocks.iter_mut().find(|b| b.at == a.block) {
                b.adaptors.push(AdaptorUse {
                    id: a.adaptor.id(),
                    from: a.from.clone(),
                    from_type,
                });
            }
        }
        Manifest {
            contract: CONTRACT,
            id: self.id.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            version: self.version.clone(),
            blocks,
            views: self.components.iter().flat_map(|c| c.views()).collect(),
            panels: self.panels.clone(),
            demo: self.demo.is_some(),
        }
    }

    fn demo(&self) -> Option<Instance> {
        let mut inst = Instance::from_doc(self.demo.clone()?);
        inst.set("/gizmo", Value::String(self.package_ref())).ok()?;
        Some(inst)
    }

    fn validate(&self, inst: &Instance) -> Vec<Issue> {
        let mut issues = Vec::new();
        if !inst.doc.is_object() {
            return vec![Issue::error(
                "",
                "the instance document must be a JSON object",
            )];
        }
        match inst.package() {
            None => issues.push(Issue::error(
                "/gizmo",
                format!("expected \"{}\"", self.package_ref()),
            )),
            Some((id, _)) if id != self.id => {
                issues.push(Issue::error(
                    "/gizmo",
                    format!("this instance is for `{id}`, not `{}`", self.id),
                ));
                return issues;
            }
            Some((_, v)) if v != self.version => issues.push(Issue::warning(
                "/gizmo",
                format!("written by version {v}; this is {}", self.version),
            )),
            Some(_) => {}
        }
        for b in self.blocks() {
            let at = &b.spec.at;
            let Some(v) = inst.get(at) else {
                if !b.spec.optional {
                    issues.push(Issue::error(
                        at.clone(),
                        format!("{} is missing", b.spec.label),
                    ));
                }
                continue;
            };
            if let Some(marker) = inst.adapted(at) {
                match self.binding(at, &marker.by) {
                    None => issues.push(Issue::error(
                        format!("{at}/adapted/by"),
                        format!("no adaptor `{}` for {}", marker.by, b.spec.label),
                    )),
                    Some(bind) if bind.from != marker.from => issues.push(Issue::error(
                        format!("{at}/adapted/from"),
                        format!("{} reads {}, not {}", marker.by, bind.from, marker.from),
                    )),
                    Some(bind) if inst.adapted(&bind.from).is_some() => issues.push(Issue::error(
                        format!("{at}/adapted/from"),
                        format!("{} is adapted itself; adaptors take one step", bind.from),
                    )),
                    Some(bind) if inst.get(&bind.from).is_none() => issues.push(Issue::error(
                        format!("{at}/adapted/from"),
                        format!("{} is missing", bind.from),
                    )),
                    Some(_) => {}
                }
                continue;
            }
            issues.extend(b.check(v).into_iter().map(|i| i.under(at)));
        }
        if has_errors(&issues) {
            return issues;
        }
        let resolved = match self.resolve(inst) {
            Ok((r, _)) => r,
            Err(e) => {
                issues.extend(e);
                return issues;
            }
        };
        let iface = match self.full_interface(&resolved) {
            Ok(i) => i,
            Err(e) => {
                issues.extend(e);
                return issues;
            }
        };
        for c in &self.components {
            c.validate(&resolved, &iface, &mut issues);
        }
        for check in &self.checks {
            check(&resolved, &mut issues);
        }
        issues
    }

    fn generate(&self, inst: &Instance) -> Result<Generated, Vec<Issue>> {
        let (resolved, adapted, _) = self.ready(inst)?;
        let iface = self.full_interface(&resolved)?;
        let mut files = BTreeMap::new();
        // The instance as a page runs it: adapted blocks filled in, so a page needs no adaptor.
        files.insert(
            RESOLVED_INSTANCE.to_string(),
            serde_json::to_vec_pretty(&resolved.doc).expect("a document serializes"),
        );
        let mut issues = Vec::new();
        for c in &self.components {
            c.generate(&resolved, &iface, &mut files, &mut issues);
        }
        if has_errors(&issues) {
            return Err(issues);
        }
        Ok(Generated {
            files,
            provenance: Provenance {
                package: self.package_ref(),
                fingerprint: inst.fingerprint(),
                adapted,
            },
        })
    }

    fn interface(&self, inst: &Instance) -> Result<Interface, Vec<Issue>> {
        let (resolved, _, _) = self.ready(inst)?;
        self.full_interface(&resolved)
    }

    fn create(&self, inst: &Instance) -> Result<Box<dyn Gizmo>, Vec<Issue>> {
        let (resolved, _, _) = self.ready(inst)?;
        let engine = self.engine.as_ref().ok_or_else(|| {
            let why = if self.caps.is_some() {
                "runs only on a WebGPU canvas"
            } else {
                "has no engine"
            };
            vec![Issue::error("", format!("`{}` {why}", self.id))]
        })?;
        engine(&resolved)
    }

    #[cfg(feature = "gpu")]
    fn create_gpu(
        &self,
        inst: &Instance,
        gpu: &gizmo_core::GpuContext,
    ) -> Result<Box<dyn Gizmo>, Vec<Issue>> {
        match &self.gpu_engine {
            Some(engine) => {
                let (resolved, _, _) = self.ready(inst)?;
                engine(&resolved, gpu)
            }
            None => self.create(inst),
        }
    }
}

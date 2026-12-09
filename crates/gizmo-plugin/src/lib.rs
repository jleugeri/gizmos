//! Plugin interface for Gizmo Studio (see `docs/plugins.md`).
//!
//! A plugin is a crate that implements [`Plugin`] and says which [`Role`]s it plays:
//! - [`Role::Engine`] / [`Role::ViewKind`]: the runtime side, which owns a config format and
//!   validates it;
//! - [`Role::Studio`]: the Studio tab that configures one engine or view kind;
//! - [`Role::InstanceEditor`]: a domain editor (a schematic, a neuron) that keeps its own source
//!   file in an instance and generates some of the instance's files from it.
//!
//! Plugins are compiled in, never loaded at runtime. A composing crate puts them into a
//! [`Registry`]; Studio's backend (native in `gizmo studio`, WASM in the hosted Studio) answers
//! [`Registry::call`] so a plugin's UI can reach its Rust half the same way in both.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

/// A problem found while validating or generating. `path` points into the instance
/// (`engine/config.json`, `views/schema/view.svg`, a JSON pointer, …) when known.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Issue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
}

impl Issue {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            path: None,
            message: message.into(),
        }
    }

    pub fn at(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: Some(path.into()),
            message: message.into(),
        }
    }
}

/// What a [`Role::Studio`] tab configures.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Target {
    Engine(String),
    ViewKind(String),
}

/// One thing a plugin provides. A crate may play several roles (a view kind with its tab).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Role {
    /// An engine runtime; `config_version` is the version of its `engine/config.json` format.
    /// The plugin creates the engine ([`Plugin::create_gizmo`]), so it runs inside the Studio
    /// that includes the plugin. `runtime`: a smaller WASM module with just this engine for
    /// published pages, relative to the web root (`engines/player/pkg/site_wasm.js`), if the
    /// Studio's web folder has one; Studio exports then ship it instead of Studio's own module.
    Engine {
        id: String,
        label: String,
        config_version: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
    },
    /// A view-kind runtime (`svg`, `timeline`, `nav`, …).
    ViewKind { kind: String },
    /// The Studio tab for one engine or view kind.
    Studio { target: Target },
    /// An editor for instance content of a given gizmo type, keeping its own source file.
    InstanceEditor {
        works_on: GizmoType,
        source: SourceSpec,
    },
}

/// The source file of an instance editor: which files it takes, and where it keeps one.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SourceSpec {
    /// File names the editor reads as a source (Studio hands it such a dropped file), e.g.
    /// `.schematic.json`.
    pub suffix: String,
    /// Where the source is kept in the instance, with `{role}` standing for the slot attached to
    /// that role, e.g. `views/{drawing}/view.schematic.json`.
    pub path: String,
}

impl SourceSpec {
    pub fn new(suffix: &str, path: &str) -> Self {
        Self {
            suffix: suffix.into(),
            path: path.into(),
        }
    }

    /// The source path for a role→slot mapping.
    pub fn path_for(&self, roles: &BTreeMap<String, String>) -> String {
        roles.iter().fold(self.path.clone(), |p, (role, slot)| {
            p.replace(&format!("{{{role}}}"), slot)
        })
    }
}

/// The instances an instance editor works on, as requirements.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GizmoType {
    /// Engines whose config the editor reads or writes. Empty: any engine.
    pub engines: Vec<EngineReq>,
    /// Views the editor fills, by role name and required kind.
    pub views: Vec<ViewReq>,
    /// Engine channels the generated content binds to.
    pub channels: ChannelReq,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngineReq {
    pub id: String,
    /// Supported `engine/config.json` format versions, inclusive.
    pub config_versions: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ViewReq {
    /// The editor's name for this view (`drawing`); mapped to an instance slot when attached.
    pub role: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "type", content = "ids", rename_all = "snake_case")]
pub enum ChannelReq {
    #[default]
    Any,
    /// The engine must provide all of these channels.
    All(Vec<String>),
}

/// What an instance looks like to the matcher.
#[derive(Clone, Debug, Default)]
pub struct InstanceInfo {
    pub engine_id: String,
    /// The engine's config format version, if the engine plugin is known.
    pub engine_config_version: Option<u32>,
    /// `(slot, kind)` for each view.
    pub views: Vec<(String, String)>,
    /// Channels the engine provides (from its capabilities); `None` when unknown (not checked).
    pub channels: Option<Vec<String>>,
}

impl GizmoType {
    /// The slots each view role could be attached to, or why the instance doesn't fit.
    pub fn candidates(&self, inst: &InstanceInfo) -> Result<RoleSlots, String> {
        if !self.engines.is_empty() {
            let req = self
                .engines
                .iter()
                .find(|e| e.id == inst.engine_id)
                .ok_or_else(|| format!("engine `{}` is not supported", inst.engine_id))?;
            if let Some(v) = inst.engine_config_version
                && !(req.config_versions.0..=req.config_versions.1).contains(&v)
            {
                return Err(format!(
                    "`{}` config version {v} is not supported",
                    inst.engine_id
                ));
            }
        }
        let mut out = BTreeMap::new();
        for want in &self.views {
            let slots: Vec<String> = inst
                .views
                .iter()
                .filter(|(_, kind)| *kind == want.kind)
                .map(|(slot, _)| slot.clone())
                .collect();
            if slots.is_empty() {
                return Err(format!("no `{}` view for `{}`", want.kind, want.role));
            }
            out.insert(want.role.clone(), slots);
        }
        if let (ChannelReq::All(ids), Some(have)) = (&self.channels, &inst.channels) {
            let missing: Vec<&str> = ids
                .iter()
                .filter(|c| !have.contains(c))
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                return Err(format!("engine lacks channels {}", missing.join(", ")));
            }
        }
        Ok(out)
    }
}

/// A backend operation a plugin exposes to its UI, called as `<plugin id>/<name>`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OpInfo {
    pub name: String,
    pub summary: String,
}

impl OpInfo {
    pub fn new(name: &str, summary: &str) -> Self {
        Self {
            name: name.into(),
            summary: summary.into(),
        }
    }
}

/// View role → the instance slots it could be attached to.
pub type RoleSlots = BTreeMap<String, Vec<String>>;

/// A plugin's Studio UI: ES modules served at `studio/plugins/<plugin id>/<path>` (natively by
/// `gizmo studio`, exported into `web/studio/plugins/` for the hosted Studio). Studio imports
/// `entry` at startup; the module registers its editors (`registerEngineEditor`,
/// `registerViewEditor`) and may import Studio's helpers from `../../ui.js`, `../../registry.js`,
/// `../../backend.js`, `../../sources.js`.
#[derive(Clone, Copy, Debug)]
pub struct UiAssets {
    pub entry: &'static str,
    /// `(path, source)`; embed them with `include_str!`.
    pub files: &'static [(&'static str, &'static str)],
}

/// Input to [`Plugin::generate`].
pub struct GenerateCtx<'a> {
    /// Editor view role → the instance slot it is attached to.
    pub roles: &'a BTreeMap<String, String>,
}

/// A file an instance editor generates, relative to the instance folder.
pub type GeneratedFile = (String, Vec<u8>);

/// A Gizmo Studio plugin. Every method but [`id`](Plugin::id) and [`roles`](Plugin::roles) is
/// optional; the defaults mean "not provided".
pub trait Plugin: Send + Sync {
    /// Unique id; also the prefix of its operations.
    fn id(&self) -> &str;

    fn label(&self) -> &str {
        self.id()
    }

    fn roles(&self) -> Vec<Role>;

    /// Backend operations for the plugin's UI.
    fn ops(&self) -> Vec<OpInfo> {
        Vec::new()
    }

    /// Run operation `op` with JSON `args` and an optional binary/text payload `data`.
    fn call(&self, op: &str, _args: &Value, _data: &[u8]) -> Result<Value, String> {
        Err(format!("`{}` has no operation `{op}`", self.id()))
    }

    /// The plugin's Studio UI, if it has one.
    fn ui(&self) -> Option<UiAssets> {
        None
    }

    /// A new gizmo of engine `engine` (one of this plugin's [`Role::Engine`] ids). Pure-SVG
    /// engines only, for now (a WebGPU engine needs the canvas's GPU context).
    fn create_gizmo(&self, _engine: &str) -> Option<Box<dyn gizmo_core::Gizmo>> {
        None
    }

    /// Validate an `engine/config.json` (for [`Role::Engine`]). By default: load it into a new
    /// gizmo, the way the runtime does.
    fn validate_engine_config(&self, engine: &str, config: &Value) -> Vec<Issue> {
        match self.create_gizmo(engine) {
            Some(mut g) => match g.load_config(&config.to_string()) {
                Ok(()) => Vec::new(),
                Err(e) => vec![Issue::new(e)],
            },
            None => Vec::new(),
        }
    }

    /// Generate instance files from the editor's source (for [`Role::InstanceEditor`]).
    fn generate(
        &self,
        _source: &[u8],
        _ctx: &GenerateCtx,
    ) -> Result<Vec<GeneratedFile>, Vec<Issue>> {
        Err(vec![Issue::new(format!(
            "`{}` does not generate files",
            self.id()
        ))])
    }
}

/// A Studio tab that is only UI: the editors for some engines or view kinds, no Rust operations.
pub struct StudioTab {
    pub id: &'static str,
    pub label: &'static str,
    pub targets: &'static [StaticTarget],
    pub ui: UiAssets,
}

/// [`Target`] in a `const`.
#[derive(Clone, Copy, Debug)]
pub enum StaticTarget {
    Engine(&'static str),
    ViewKind(&'static str),
}

impl Plugin for StudioTab {
    fn id(&self) -> &str {
        self.id
    }

    fn label(&self) -> &str {
        self.label
    }

    fn roles(&self) -> Vec<Role> {
        self.targets
            .iter()
            .map(|t| Role::Studio {
                target: match *t {
                    StaticTarget::Engine(id) => Target::Engine(id.into()),
                    StaticTarget::ViewKind(kind) => Target::ViewKind(kind.into()),
                },
            })
            .collect()
    }

    fn ui(&self) -> Option<UiAssets> {
        Some(self.ui)
    }
}

/// The plugins one Studio build includes.
#[derive(Default)]
pub struct Registry {
    plugins: Vec<Box<dyn Plugin>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a plugin. Panics on a duplicate id: that is a composition error.
    pub fn register(&mut self, plugin: impl Plugin + 'static) -> &mut Self {
        assert!(
            self.get(plugin.id()).is_none(),
            "plugin `{}` registered twice",
            plugin.id()
        );
        self.plugins.push(Box::new(plugin));
        self
    }

    pub fn get(&self, id: &str) -> Option<&dyn Plugin> {
        self.plugins
            .iter()
            .find(|p| p.id() == id)
            .map(|p| p.as_ref())
    }

    pub fn plugins(&self) -> impl Iterator<Item = &dyn Plugin> {
        self.plugins.iter().map(|p| p.as_ref())
    }

    /// `[{ id, label, roles, ops }]`, what Studio's UI reads to know what is installed.
    pub fn describe(&self) -> Value {
        self.plugins()
            .map(|p| {
                serde_json::json!({
                    "id": p.id(),
                    "label": p.label(),
                    "roles": p.roles(),
                    "ops": p.ops(),
                    "ui": p.ui().map(|u| u.entry),
                })
            })
            .collect()
    }

    /// A file of plugin `id`'s UI.
    pub fn ui_file(&self, id: &str, path: &str) -> Option<&'static str> {
        let ui = self.get(id)?.ui()?;
        ui.files
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, text)| *text)
    }

    /// Call `<plugin>/<op>`.
    pub fn call(&self, path: &str, args: &Value, data: &[u8]) -> Result<Value, String> {
        let (id, op) = path
            .split_once('/')
            .ok_or_else(|| format!("`{path}`: expected <plugin>/<op>"))?;
        let plugin = self.get(id).ok_or_else(|| format!("no plugin `{id}`"))?;
        plugin.call(op, args, data)
    }

    /// The engine plugin for `engine`, if installed.
    pub fn engine(&self, engine: &str) -> Option<(&dyn Plugin, u32)> {
        self.plugins().find_map(|p| {
            p.roles().into_iter().find_map(|r| match r {
                Role::Engine {
                    id, config_version, ..
                } if id == engine => Some((p, config_version)),
                _ => None,
            })
        })
    }

    /// Ids of every engine the plugins provide.
    pub fn engine_ids(&self) -> Vec<String> {
        self.plugins()
            .flat_map(|p| p.roles())
            .filter_map(|r| match r {
                Role::Engine { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    }

    /// A new gizmo of engine `engine`, from the plugin that provides it.
    pub fn create_gizmo(&self, engine: &str) -> Option<Box<dyn gizmo_core::Gizmo>> {
        self.engine(engine)?.0.create_gizmo(engine)
    }

    /// The instance editor `id` and the gizmo type it works on.
    pub fn editor(&self, id: &str) -> Option<(&dyn Plugin, GizmoType)> {
        let p = self.get(id)?;
        p.roles().into_iter().find_map(|r| match r {
            Role::InstanceEditor { works_on, .. } => Some((p, works_on)),
            _ => None,
        })
    }

    /// Run instance editor `id` for the backend: `args` is `{ "roles": { role: slot } }`, the
    /// reply `{ "files": { path: text } }`. Generated files must be UTF-8 to cross the backend.
    pub fn generate_json(&self, id: &str, args: &Value, source: &[u8]) -> Result<Value, String> {
        let (p, _) = self
            .editor(id)
            .ok_or_else(|| format!("no instance editor `{id}`"))?;
        let roles: BTreeMap<String, String> = match args.get("roles") {
            Some(r) => {
                serde_json::from_value(r.clone()).map_err(|e| format!("Invalid roles: {e}"))?
            }
            None => BTreeMap::new(),
        };
        let files = p
            .generate(source, &GenerateCtx { roles: &roles })
            .map_err(|issues| {
                issues
                    .iter()
                    .map(|i| i.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            })?;
        let mut out = serde_json::Map::new();
        for (path, bytes) in files {
            let text = String::from_utf8(bytes)
                .map_err(|_| format!("{path}: generated file is not UTF-8"))?;
            out.insert(path, Value::String(text));
        }
        Ok(serde_json::json!({ "files": out }))
    }

    /// Instance editors that fit `inst`, with the slots each view role could use.
    pub fn editors_for(&self, inst: &InstanceInfo) -> Vec<(&dyn Plugin, RoleSlots)> {
        self.plugins()
            .filter_map(|p| {
                p.roles()
                    .into_iter()
                    .find_map(|r| match r {
                        Role::InstanceEditor { works_on, .. } => works_on.candidates(inst).ok(),
                        _ => None,
                    })
                    .map(|c| (p, c))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Neuron;
    impl Plugin for Neuron {
        fn id(&self) -> &str {
            "neuron"
        }
        fn roles(&self) -> Vec<Role> {
            vec![Role::InstanceEditor {
                works_on: GizmoType {
                    engines: vec![EngineReq {
                        id: "dpc-svg".into(),
                        config_versions: (1, 1),
                    }],
                    views: vec![ViewReq {
                        role: "drawing".into(),
                        kind: "svg".into(),
                    }],
                    channels: ChannelReq::Any,
                },
                source: SourceSpec::new(".neuron.json", "neuron.json"),
            }]
        }
        fn ops(&self) -> Vec<OpInfo> {
            vec![OpInfo::new("echo", "Return the args")]
        }
        fn call(&self, op: &str, args: &Value, data: &[u8]) -> Result<Value, String> {
            match op {
                "echo" => Ok(serde_json::json!({ "args": args, "len": data.len() })),
                _ => Err(format!("no op {op}")),
            }
        }
    }

    struct Drawing;
    impl Plugin for Drawing {
        fn id(&self) -> &str {
            "drawing"
        }
        fn roles(&self) -> Vec<Role> {
            vec![Role::InstanceEditor {
                works_on: GizmoType {
                    engines: vec![],
                    views: vec![ViewReq {
                        role: "drawing".into(),
                        kind: "svg".into(),
                    }],
                    channels: ChannelReq::All(vec!["v(x)".into()]),
                },
                source: SourceSpec::new(".drawing", "views/{drawing}/src.drawing"),
            }]
        }
    }

    fn inst(engine: &str, channels: &[&str]) -> InstanceInfo {
        InstanceInfo {
            engine_id: engine.into(),
            engine_config_version: Some(1),
            views: vec![
                ("schema".into(), "svg".into()),
                ("nav".into(), "nav".into()),
            ],
            channels: Some(channels.iter().map(|c| c.to_string()).collect()),
        }
    }

    #[test]
    fn matches_editors_to_instances() {
        let mut reg = Registry::new();
        reg.register(Neuron).register(Drawing);

        let found = reg.editors_for(&inst("dpc-svg", &[]));
        assert_eq!(
            found.iter().map(|(p, _)| p.id()).collect::<Vec<_>>(),
            ["neuron"]
        );
        assert_eq!(found[0].1["drawing"], ["schema"]);

        let found = reg.editors_for(&inst("fsm", &["v(x)"]));
        assert_eq!(
            found.iter().map(|(p, _)| p.id()).collect::<Vec<_>>(),
            ["drawing"]
        );

        let mut old = inst("dpc-svg", &[]);
        old.engine_config_version = Some(2);
        assert!(reg.editors_for(&old).is_empty());
    }

    #[test]
    fn dispatches_calls_and_describes() {
        let mut reg = Registry::new();
        reg.register(Neuron);
        let out = reg
            .call("neuron/echo", &serde_json::json!({ "a": 1 }), b"xyz")
            .unwrap();
        assert_eq!(out["len"], 3);
        assert!(reg.call("neuron/nope", &Value::Null, b"").is_err());
        assert!(reg.call("other/echo", &Value::Null, b"").is_err());
        let d = reg.describe();
        assert_eq!(d[0]["roles"][0]["role"], "instance_editor");
        assert_eq!(d[0]["roles"][0]["works_on"]["engines"][0]["id"], "dpc-svg");
        assert_eq!(d[0]["ops"][0]["name"], "echo");
    }
}

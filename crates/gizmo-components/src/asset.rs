//! `gizmo/asset@1`: a block that references a file of the instance (a recorded trace).

use gizmo_package::{AssetRef, Block, Component, Instance, Interface, Issue};

/// The type name.
pub const ASSET: &str = "gizmo/asset@1";

/// Folder of an instance's files.
pub const ASSETS_DIR: &str = "assets/";

/// A file input at `at`: `{ "asset": "assets/run3.bin", "type": "event-trace@1" }`. Checks the
/// file is there and is of an accepted format.
pub struct FileInput {
    at: String,
    label: String,
    accepts: Vec<String>,
    optional: bool,
}

impl FileInput {
    pub fn new(at: &str, label: &str) -> Self {
        Self {
            at: at.into(),
            label: label.into(),
            accepts: Vec::new(),
            optional: false,
        }
    }

    /// The file formats it takes (`event-trace@1`); any when empty.
    pub fn accepts(mut self, formats: &[&str]) -> Self {
        self.accepts = formats.iter().map(|f| f.to_string()).collect();
        self
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// The file's bytes in `inst`, once validated.
    pub fn bytes<'a>(&self, inst: &'a Instance) -> Option<&'a [u8]> {
        let r: AssetRef = inst.typed(&self.at).ok()?;
        inst.assets.get(&r.asset).map(Vec::as_slice)
    }
}

impl Component for FileInput {
    fn blocks(&self) -> Vec<Block> {
        let formats: Vec<&str> = self.accepts.iter().map(String::as_str).collect();
        let b = Block::typed::<AssetRef>(&self.at, ASSET, &self.label).accepts(&formats);
        vec![if self.optional { b.optional() } else { b }]
    }

    fn validate(&self, inst: &Instance, _iface: &Interface, issues: &mut Vec<Issue>) {
        let Ok(r) = inst.typed::<AssetRef>(&self.at) else {
            return;
        };
        let at = &self.at;
        if !r.asset.starts_with(ASSETS_DIR) || r.asset.split('/').any(|p| p == ".." || p.is_empty())
        {
            issues.push(Issue::error(
                format!("{at}/asset"),
                format!("files live in {ASSETS_DIR}, not at {}", r.asset),
            ));
        } else if !inst.assets.contains_key(&r.asset) {
            issues.push(Issue::error(
                format!("{at}/asset"),
                format!("no file {}", r.asset),
            ));
        }
        match &r.ty {
            Some(t) if !self.accepts.is_empty() && !self.accepts.contains(t) => {
                issues.push(Issue::error(
                    format!("{at}/type"),
                    format!("{} takes {}, not {t}", self.label, self.accepts.join(", ")),
                ))
            }
            None if !self.accepts.is_empty() => issues.push(Issue::warning(
                format!("{at}/type"),
                format!(
                    "no format given; {} takes {}",
                    self.label,
                    self.accepts.join(", ")
                ),
            )),
            _ => {}
        }
    }
}

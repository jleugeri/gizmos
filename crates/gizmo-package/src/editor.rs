//! Editors that come with a package: a block editor for the types a crate defines. Its web files
//! are a folder in the crate's repository, which the crate declares in its Cargo.toml
//! (`[package.metadata.gizmo.editors.<id>]`, `path` and optional `exclude`); a Studio's build
//! copies it next to its module (gizmo-studio's scripts/copy-web.py).

use serde::Serialize;

/// An editor for blocks of `types`: a JS module (`module`, relative to the editor's folder) that
/// Studio imports and whose views it mounts in its own page
/// (docs/packages.md). It can use the exports of the package module that brought it (e.g. schem's
/// layout session).
#[derive(Clone, Copy, Debug)]
pub struct Editor {
    pub id: &'static str,
    pub label: &'static str,
    pub types: &'static [&'static str],
    pub module: &'static str,
}

/// What Studio learns about an editor (`package_editors`).
#[derive(Clone, Debug, Serialize)]
pub struct EditorInfo {
    pub id: String,
    pub label: String,
    pub types: Vec<String>,
    pub module: String,
}

impl Editor {
    pub fn info(&self) -> EditorInfo {
        EditorInfo {
            id: self.id.into(),
            label: self.label.into(),
            types: self.types.iter().map(|t| t.to_string()).collect(),
            module: self.module.into(),
        }
    }
}

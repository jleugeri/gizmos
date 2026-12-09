//! Editors that come with a package: a block editor's web files, embedded in the crate that
//! defines the block's type, so a Studio built with that crate serves the editor itself.

use serde::Serialize;

/// A frame editor (protocol v1, docs/packages.md) for blocks of `types`. Its files are relative
/// to its folder; `entry` is the page Studio opens. Studio serves the folder from its own origin
/// and passes its package module's URL as `?module=<url>`, so an editor that needs Rust (e.g.
/// schem's layout session) can use the module's exports instead of a module of its own.
#[derive(Clone, Copy, Debug)]
pub struct Editor {
    pub id: &'static str,
    pub label: &'static str,
    pub types: &'static [&'static str],
    pub entry: &'static str,
    pub files: &'static [(&'static str, &'static [u8])],
}

/// What Studio learns about an editor (`package_editors`); the files are written out at build
/// time (`gizmo editors <dir>`).
#[derive(Clone, Debug, Serialize)]
pub struct EditorInfo {
    pub id: String,
    pub label: String,
    pub types: Vec<String>,
    pub entry: String,
}

impl Editor {
    pub fn info(&self) -> EditorInfo {
        EditorInfo {
            id: self.id.into(),
            label: self.label.into(),
            types: self.types.iter().map(|t| t.to_string()).collect(),
            entry: self.entry.into(),
        }
    }
}

//! `gizmo init --example <name>`: scaffold one of gizmos' example projects (embedded when `gizmo`
//! is built with feature `examples`, e.g. `cargo install --path crates/gizmo-cli --features
//! examples`).

use std::path::{Path, PathBuf};

/// Where a scaffolded example gets gizmos' crates from by default.
pub const DEFAULT_GIT_URL: &str = "https://github.com/jleugeri/gizmos";

include!(concat!(env!("OUT_DIR"), "/examples.rs"));

/// Names of the embedded examples (empty without feature `examples`).
pub fn names() -> Vec<&'static str> {
    EXAMPLES.iter().map(|(n, _)| *n).collect()
}

/// How a scaffolded example depends on the gizmos crates.
pub enum GizmosDep<'a> {
    Git(&'a str),
    /// The folder holding gizmos' crates (`…/gizmos/crates`).
    Path(&'a Path),
}

/// Write example `name` into `dir` (which must not exist or be empty); its path dependencies on
/// gizmos' crates (`../../crates/<crate>`) become `dep`. Returns the written files.
pub fn scaffold(name: &str, dir: &Path, dep: GizmosDep) -> Result<Vec<PathBuf>, String> {
    let Some((_, files)) = EXAMPLES.iter().find(|(n, _)| *n == name) else {
        return Err(if EXAMPLES.is_empty() {
            "This `gizmo` was built without examples; reinstall it with `--features examples`"
                .to_string()
        } else {
            format!("No example `{name}` (available: {})", names().join(", "))
        });
    };
    if dir.exists() && dir.read_dir().map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("`{}` exists and is not empty", dir.display()));
    }
    let mut written = Vec::new();
    for (rel, bytes) in *files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let data = if *rel == "Cargo.toml" {
            rewrite_deps(std::str::from_utf8(bytes).map_err(|e| e.to_string())?, &dep).into_bytes()
        } else {
            bytes.to_vec()
        };
        std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

/// `path = "../../crates/<crate>"` → `git = "<url>"` or `path = "<crates>/<crate>"`.
fn rewrite_deps(toml: &str, dep: &GizmosDep) -> String {
    const PREFIX: &str = "path = \"../../crates/";
    let mut out = String::with_capacity(toml.len());
    let mut rest = toml;
    while let Some(i) = rest.find(PREFIX) {
        out.push_str(&rest[..i]);
        let after = &rest[i + PREFIX.len()..];
        let end = after.find('"').unwrap_or(after.len());
        let krate = &after[..end];
        match dep {
            GizmosDep::Git(url) => out.push_str(&format!("git = \"{url}\"")),
            GizmosDep::Path(crates) => {
                out.push_str(&format!("path = \"{}\"", crates.join(krate).display()))
            }
        }
        rest = &after[(end + 1).min(after.len())..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deps_point_at_git_or_a_checkout() {
        let toml = r#"gizmo-core = { path = "../../crates/gizmo-core", features = ["gpu"] }"#;
        assert_eq!(
            rewrite_deps(toml, &GizmosDep::Git("https://x/gizmos")),
            r#"gizmo-core = { git = "https://x/gizmos", features = ["gpu"] }"#
        );
        assert_eq!(
            rewrite_deps(toml, &GizmosDep::Path(Path::new("/g/crates"))),
            r#"gizmo-core = { path = "/g/crates/gizmo-core", features = ["gpu"] }"#
        );
    }
}

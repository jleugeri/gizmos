//! The `gizmo` CLI as a library. A gizmo's repository builds its own `gizmo` with its packages
//! compiled in (`src/bin/gizmo.rs`, see docs/packages.md):
//!
//! ```ignore
//! fn main() -> std::process::ExitCode {
//!     gizmo_cli::run_with_packages(my_gizmo::packages())
//! }
//! ```
//!
//! Any `gizmo` run on such a repository hands `new`, `packages`, `validate`, `generate`, `dev` and
//! `bundle` to that one. `gizmo studio` serves the Studio web files of the gizmos checkout this
//! crate was built from (or `--web <dir>`).

mod cli;
mod dev;
mod examples;
mod packages;
mod studio;
mod tarball;
mod validate;

use gizmo_author::{eval, svg_xml, trace_convert};

use std::process::ExitCode;

use gizmo_package::Packages;

/// Run `gizmo` (process arguments) without packages of its own.
pub fn run() -> ExitCode {
    cli::run()
}

/// Run `gizmo` with `packages` compiled in: a gizmo's own `gizmo` (`src/bin/gizmo.rs`), or a
/// Studio's. `validate`, `generate`, `new`, `dev` and `bundle` then work on their instances.
pub fn run_with_packages(packages: Packages) -> ExitCode {
    packages::set_packages(packages);
    cli::run()
}

/// Run the `gizmo` of a Studio: its `packages`, and `gizmo studio` serving `web`, the Studio's
/// built site (its page, its module, its editors).
pub fn run_studio(packages: Packages, web: std::path::PathBuf) -> ExitCode {
    studio::set_web_dir(web);
    run_with_packages(packages)
}

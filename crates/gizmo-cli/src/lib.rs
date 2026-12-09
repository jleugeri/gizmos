//! The `gizmo` CLI as a library, so a composing crate can build its own `gizmo` with more plugins:
//!
//! ```ignore
//! fn main() -> std::process::ExitCode {
//!     let mut reg = gizmo_studio::builtin_registry();
//!     reg.register(my_editor::MyEditor);
//!     gizmo_cli::run_with(reg)
//! }
//! ```
//!
//! `gizmo generate`, `validate`, `studio`, `dev`, `bundle` and `export-plugins` then use that
//! registry; `gizmo studio` serves the Studio web files of the gizmos checkout this crate was built
//! from (or `--web <dir>`).

mod cli;
mod dev;
mod examples;
mod project;
mod sources;
mod studio;
mod tarball;
mod validate;

use gizmo_author::{eval, svg_xml, trace_convert};

use std::process::ExitCode;

use gizmo_plugin::Registry;

/// Run `gizmo` (process arguments) with gizmos' built-in plugins.
pub fn run() -> ExitCode {
    cli::run()
}

/// Run `gizmo` (process arguments) with `plugins` instead of the built-in set.
pub fn run_with(plugins: Registry) -> ExitCode {
    sources::set_plugins(plugins);
    cli::run()
}

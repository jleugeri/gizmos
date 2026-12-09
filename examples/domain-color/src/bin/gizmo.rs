//! This gizmo's own `gizmo`: `gizmo validate`, `generate`, `bundle` and `dev` with its package.

fn main() -> std::process::ExitCode {
    gizmo_cli::run_with_packages(gizmo_domain_color::packages())
}

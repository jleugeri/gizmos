//! `gizmo` with this Studio's packages.

fn main() -> std::process::ExitCode {
    gizmo_cli::run_with_packages(studio::packages())
}

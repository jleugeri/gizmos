//! `gizmo` with this Studio's plugins.

fn main() -> std::process::ExitCode {
    gizmo_cli::run_with(studio::registry())
}

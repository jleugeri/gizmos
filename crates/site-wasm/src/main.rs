//! `gizmo` with the player packages (the gallery's instances: scripts/build-gallery.sh).

fn main() -> std::process::ExitCode {
    gizmo_cli::run_with_packages(site_wasm::packages())
}

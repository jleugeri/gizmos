//! The runtime module of gizmos' player packages (`keyframe-inspector`, `fsm`, `trace-player`):
//! `web/packages/player/`, which the gallery's figures load (`data-package`). Studio's module has
//! the same packages; this one is smaller.

/// The player packages.
pub fn packages() -> gizmo_package::Packages {
    let mut ps = gizmo_package::Packages::new();
    for p in gizmo_player::package::packages() {
        ps.add(p);
    }
    ps
}

gizmo_package::export!(crate::packages);

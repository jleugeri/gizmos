//! Johannes' Gizmo Studio: the packages it has built in. The same packages run natively (`gizmo`,
//! see `main.rs`) and in the hosted Studio's WASM module.

use gizmo_package::{Package, Packages};
use schem_gizmo::SchemDrawing;

/// A package whose drawing (`/views/schema`) a schematic can also make.
fn drawn_by_schem(p: Package) -> Package {
    p.component(SchemDrawing::new("schema"))
}

/// The gizmo packages this Studio has built in.
pub fn packages() -> Packages {
    let mut ps = Packages::new();
    for p in gizmo_player::package::packages() {
        ps.add(drawn_by_schem(p));
    }
    ps.add(drawn_by_schem(gizmo_dpc::package::svg_package()));
    ps.add(schem_gizmo::circuit_fsm());
    ps
}

gizmo_package::export!(crate::packages);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_fit_together() {
        let ps = packages();
        let ids: Vec<String> = ps.manifests().into_iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            [
                "keyframe-inspector",
                "fsm",
                "trace-player",
                "dpc-svg",
                "circuit-fsm"
            ]
        );
        // Every drawing can come from a schematic.
        for m in ps.manifests() {
            let view = m.block("/views/schema").expect("a drawing");
            assert_eq!(view.adaptors[0].id, "schem/keyed-svg@1", "{}", m.id);
        }
        // The editors of schem and dpc come along.
        let editors: Vec<&str> = ps.editors().iter().map(|e| e.id).collect();
        assert_eq!(editors, ["schem", "dpc-network"]);
        // … and every demo is valid.
        for id in ids {
            let p = ps.get(&id).unwrap();
            let issues = p.validate(&p.demo().unwrap());
            assert!(issues.iter().all(|i| !i.is_error()), "{id}: {issues:?}");
        }
    }
}

//! Johannes' Gizmo Studio: which plugins it has. The same registry runs natively (`gizmo`, see
//! `main.rs`) and as the hosted Studio's WASM module, which also runs every plugin engine.

use gizmo_plugin::Registry;

/// gizmos' own plugins plus this Studio's.
pub fn registry() -> Registry {
    let mut reg = gizmo_studio::builtin_registry();
    reg.register(schem_gizmo_editor::Schem)
        .register(gizmo_dpc::plugin::DpcEngine)
        .register(gizmo_dpc_studio::DPC);
    reg
}

gizmo_studio::wasm_backend!(crate::registry);

#[cfg(test)]
mod tests {
    #[test]
    fn plugins_fit_together() {
        let reg = super::registry();
        assert!(reg.create_gizmo("dpc-svg").is_some());
        assert!(reg.editor("schem").is_some());
        // Every plugin's UI files are there (gizmos' 5 + the Dendrites tab).
        assert_eq!(gizmo_studio::check_plugin_ui(&reg), Ok(6));
    }
}

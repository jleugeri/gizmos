//! `export!`: a module's packages as WASM functions.

/// Export the packages of this module (`$packages`: a `fn() -> Packages`) as WASM functions.
/// Studio calls the same functions for packages compiled into it, uploaded, or loaded by URL:
///
/// | Function | Returns |
/// |---|---|
/// | `package_contract()` | [`CONTRACT`](crate::CONTRACT) |
/// | `package_manifests()` | the manifests (JSON array) |
/// | `package_views(id)` | a package's views (JSON array), what a page lays out |
/// | `package_editors()` | the editors the packages bring (JSON array of `{ id, label, types, module }`) |
/// | `package_example(id, example)` | an example's instance document, if there is that one |
/// | `package_draw(id, name, value)` | the package's drawing `name` of `value` (SVG), or throws |
/// | `package_validate(id, doc, assets)` | the issues (JSON array) |
/// | `package_generate(id, doc, assets)` | `Map` path → `Uint8Array`, or throws the issues (JSON) |
/// | `package_interface(id, doc, assets)` | the interface (JSON), or throws the issues |
/// | `package_resolve(id, doc, assets)` | the document with adapted blocks filled in (JSON), or throws the issues |
/// | `package_create(id, doc, assets)` | a `GizmoHandle`, or throws the issues |
/// | `package_create_gpu(id, doc, assets, view_id, canvas)` | a Promise of a `GizmoHandle` drawing on `canvas` (feature `gpu`) |
///
/// `export!(packages, runtime)` exports only what a page runs: `package_contract`,
/// `package_views`, `package_create` and `package_create_gpu`.
///
/// `doc` is the instance document's JSON text, `assets` a `Map` of path → `Uint8Array`.
/// GPU engines (`Package::gpu_engine`) need `package_create_gpu`; more canvases attach with the
/// handle's `add_canvas`.
///
/// ```ignore
/// fn packages() -> gizmo_package::Packages {
///     let mut p = gizmo_package::Packages::new();
///     p.add(my_gizmo::package());
///     p
/// }
/// gizmo_package::export!(packages);
/// ```
#[macro_export]
macro_rules! export {
    ($packages:path) => {
        $crate::export!(@module $packages, {
            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_manifests() -> String {
                __gizmo_packages().manifests_json()
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_editors() -> String {
                __gizmo_packages().editors_json()
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_draw(id: &str, name: &str, value: &str) -> Result<String, JsValue> {
                __gizmo_packages().draw(id, name, value).map_err(|e| JsValue::from_str(&e))
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_example(id: &str, example: &str) -> Option<String> {
                __gizmo_packages().example_json(id, example)
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_validate(id: &str, doc: &str, assets: &js_sys::Map) -> String {
                match instance(doc, assets) {
                    Ok(inst) => __gizmo_packages().validate_json(id, &inst),
                    Err(e) => e.as_string().unwrap_or_default(),
                }
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_generate(
                id: &str,
                doc: &str,
                assets: &js_sys::Map,
            ) -> Result<js_sys::Map, JsValue> {
                let files = __gizmo_packages()
                    .generate(id, &instance(doc, assets)?)
                    .map_err(|e| JsValue::from_str(&e))?;
                let out = js_sys::Map::new();
                for (path, bytes) in files {
                    out.set(
                        &JsValue::from_str(&path),
                        &js_sys::Uint8Array::from(bytes.as_slice()),
                    );
                }
                Ok(out)
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_interface(
                id: &str,
                doc: &str,
                assets: &js_sys::Map,
            ) -> Result<String, JsValue> {
                __gizmo_packages()
                    .interface_json(id, &instance(doc, assets)?)
                    .map_err(|e| JsValue::from_str(&e))
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_resolve(
                id: &str,
                doc: &str,
                assets: &js_sys::Map,
            ) -> Result<String, JsValue> {
                __gizmo_packages()
                    .resolve_json(id, &instance(doc, assets)?)
                    .map_err(|e| JsValue::from_str(&e))
            }
        });
    };
    // Only what a page runs (`package_contract`, `package_views`, `package_create`,
    // `package_create_gpu`): the module published with figures, without validation or generation.
    ($packages:path, runtime) => {
        $crate::export!(@module $packages, {});
    };
    (@module $packages:path, { $($authoring:tt)* }) => {
        #[cfg(target_arch = "wasm32")]
        mod __gizmo_package_exports {
            // The caller's names, so a relative `$packages` resolves (local items shadow them).
            #[allow(unused_imports)]
            use super::*;

            use std::collections::BTreeMap;
            use std::sync::OnceLock;

            use $crate::__private::js_sys;
            use $crate::__private::wasm_bindgen::prelude::*;
            use $crate::Packages;

            fn __gizmo_packages() -> &'static Packages {
                static P: OnceLock<Packages> = OnceLock::new();
                P.get_or_init($packages)
            }

            fn assets(map: &js_sys::Map) -> BTreeMap<String, Vec<u8>> {
                let mut out = BTreeMap::new();
                map.for_each(&mut |value, key| {
                    if let Some(k) = key.as_string() {
                        out.insert(k, js_sys::Uint8Array::new(&value).to_vec());
                    }
                });
                out
            }

            fn instance(doc: &str, a: &js_sys::Map) -> Result<$crate::Instance, JsValue> {
                $crate::instance_from(doc, assets(a)).map_err(|e| JsValue::from_str(&e))
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_contract() -> u32 {
                $crate::CONTRACT
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_views(id: &str) -> Option<String> {
                __gizmo_packages().views_json(id)
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_create(
                id: &str,
                doc: &str,
                assets: &js_sys::Map,
            ) -> Result<$crate::__private::gizmo_core::wasm::GizmoHandle, JsValue> {
                let inst = instance(doc, assets)?;
                $crate::__private::gizmo_core::wasm::create_svg_gizmo_with(|| {
                    __gizmo_packages().create(id, &inst)
                })
            }

            #[wasm_bindgen(wasm_bindgen = $crate::__private::wasm_bindgen)]
            pub fn package_create_gpu(
                id: String,
                doc: String,
                files: &js_sys::Map,
                view_id: String,
                canvas: $crate::__private::web_sys::HtmlCanvasElement,
            ) -> js_sys::Promise {
                $crate::__private::create_gpu_promise(
                    __gizmo_packages(),
                    id,
                    doc,
                    assets(files),
                    view_id,
                    canvas,
                )
            }

            $($authoring)*
        }
    };
}

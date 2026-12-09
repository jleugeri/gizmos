//! Deterministic validator checking SVG ↔ Keyframes ↔ Manifest integrity.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use gizmo_keyframes::Keyframes;
use serde::Serialize;

use crate::svg_xml::collect_svg_ids;

#[derive(Debug, Serialize)]
pub struct ValidationReport {
    pub ok: bool,
    pub checked_views: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Validate a single SVG string + keyframes JSON string pair.
pub fn validate_svg_keyframes_pair(
    view_name: &str,
    svg_str: &str,
    kf_str: &str,
) -> ValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    let (svg_ids, dupes, _filters, view_box) = match collect_svg_ids(svg_str) {
        Ok(res) => res,
        Err(e) => {
            return ValidationReport {
                ok: false,
                checked_views: vec![view_name.to_string()],
                errors: vec![format!("[{view_name}] Invalid SVG XML: {e}")],
                warnings,
            };
        }
    };

    if view_box.is_none() {
        warnings.push(format!("[{view_name}] SVG root has no `viewBox` attribute"));
    }
    for d in dupes {
        errors.push(format!(
            "[{view_name}] Duplicate element id `{d}` inside SVG"
        ));
    }

    let kf = match Keyframes::from_json(kf_str) {
        Ok(k) => k,
        Err(e) => {
            errors.push(format!("[{view_name}] {e}"));
            return ValidationReport {
                ok: false,
                checked_views: vec![view_name.to_string()],
                errors,
                warnings,
            };
        }
    };

    // Verify every parameter target `<id>.<attr>` in `base` and `keys` exists in the SVG
    let raw: serde_json::Value = serde_json::from_str(kf_str).unwrap_or_default();
    let mut referenced_ids = BTreeSet::new();
    let mut collect_params = |map_val: &serde_json::Value| {
        if let Some(obj) = map_val.as_object() {
            for param in obj.keys() {
                if let Some((el_id, attr)) = param.rsplit_once('.') {
                    if el_id.starts_with("@ann:") && !ANNOTATION_PROPS.contains(&attr) {
                        errors.push(format!(
                            "[{view_name}] `{param}`: annotations support {}",
                            ANNOTATION_PROPS.join(", ")
                        ));
                    }
                    referenced_ids.insert(el_id.to_string());
                } else {
                    errors.push(format!(
                        "[{view_name}] Parameter `{param}` must have `<element-id>.<attr>` format"
                    ));
                }
            }
        }
    };
    if let Some(base) = raw.get("base") {
        collect_params(base);
    }
    if let Some(keys) = raw.get("keys").and_then(|k| k.as_object()) {
        for (kname, stops) in keys {
            if let Some(arr) = stops.as_array() {
                if arr.is_empty() {
                    warnings.push(format!("[{view_name}] Key `{kname}` has no stops"));
                }
                for stop in arr {
                    if let Some(vals) = stop.get("values") {
                        collect_params(vals);
                    }
                }
            }
        }
    }

    // Annotation overlay: unique ids, known kinds; `@ann:<id>.<prop>` targets must name one.
    let ann_ids = validate_annotations(view_name, &raw, &mut errors, &mut warnings);

    for id in referenced_ids {
        if let Some(ann) = id.strip_prefix("@ann:") {
            if !ann_ids.contains(ann) {
                errors.push(format!(
                    "[{view_name}] Keyframes target `@ann:{ann}` names no annotation"
                ));
            }
            continue;
        }
        if !svg_ids.contains(&id) {
            errors.push(format!(
                "[{view_name}] Keyframes target missing SVG element id `#{id}`"
            ));
        }
    }

    // Check format keys exist in base
    for fmt_key in kf.format.keys() {
        if let Some((el_id, _)) = fmt_key.rsplit_once('.')
            && !svg_ids.contains(el_id)
        {
            errors.push(format!(
                "[{view_name}] Format template `{fmt_key}` targets missing SVG element `#{el_id}`"
            ));
        }
    }

    ValidationReport {
        ok: errors.is_empty(),
        checked_views: vec![view_name.to_string()],
        errors,
        warnings,
    }
}

/// Annotation kinds the `svg` viewer draws (see `docs/annotations.md`).
const ANNOTATION_KINDS: &[&str] = &["note", "label", "text", "line", "arrow", "rect", "axis"];
/// Properties keyframes may drive through `@ann:<id>.<prop>`.
const ANNOTATION_PROPS: &[&str] = &["visible", "opacity", "active", "x", "y", "value", "rotate"];

fn validate_annotations(
    view_name: &str,
    raw: &serde_json::Value,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Some(list) = raw.get("annotations") else {
        return ids;
    };
    let Some(list) = list.as_array() else {
        errors.push(format!("[{view_name}] `annotations` must be an array"));
        return ids;
    };
    for (i, a) in list.iter().enumerate() {
        let id = match a.get("id") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => {
                errors.push(format!("[{view_name}] Annotation #{i} has no `id`"));
                continue;
            }
        };
        if !ids.insert(id.clone()) {
            errors.push(format!("[{view_name}] Duplicate annotation id `{id}`"));
        }
        let kind = a.get("kind").and_then(|k| k.as_str()).unwrap_or("label");
        if !ANNOTATION_KINDS.contains(&kind) {
            errors.push(format!(
                "[{view_name}] Annotation `{id}` has unknown kind `{kind}` (expected one of {})",
                ANNOTATION_KINDS.join(", ")
            ));
        }
        let has = |k: &str| a.get(k).is_some();
        let missing = match kind {
            "note" | "label" | "text" | "rect" if !has("at") => Some("at"),
            "line" | "arrow" if !has("points") && !(has("from") && has("to")) => Some("points"),
            "axis" if !(has("from") && has("to")) => Some("from/to"),
            _ => None,
        };
        if let Some(m) = missing {
            errors.push(format!(
                "[{view_name}] Annotation `{id}` ({kind}) needs `{m}`"
            ));
        }
        if matches!(kind, "note" | "label" | "text") && !has("tex") && !has("text") {
            warnings.push(format!(
                "[{view_name}] Annotation `{id}` ({kind}) has no `tex` or `text`"
            ));
        }
    }
    ids
}

/// Checks on a view entry that do not need its files: known kind, nav markup.
fn check_view_entry(
    label: &str,
    vdef: &crate::project::ViewManifest,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let kind = vdef.kind.as_str();
    if !matches!(kind, "svg" | "timeline" | "gpu" | "nav") {
        warnings.push(format!(
            "[{label}] View kind `{kind}` is not built in; it needs a viewer registered on the page"
        ));
    }
    if kind != "nav" && (vdef.html.is_some() || vdef.items.is_some()) {
        warnings.push(format!(
            "[{label}] `html` / `items` only apply to `nav` views"
        ));
    }
    if kind == "nav" && vdef.html.is_some() && vdef.items.is_some() {
        warnings.push(format!(
            "[{label}] Both `html` and `items` set; `html` wins"
        ));
    }
    if let Some(m) = vdef.html.as_ref().filter(|_| kind == "nav")
        && !["data-ui-value", "data-action", "data-readout"]
            .iter()
            .any(|a| m.contains(a))
    {
        warnings.push(format!(
            "[{label}] Nav markup has no `data-ui-value`, `data-action` or `data-readout` element"
        ));
    }
    if vdef.channel.as_deref() == Some("") {
        errors.push(format!("[{label}] `channel` must not be empty"));
    }
}

/// Validate a project (`instances/<slug>/…`) or a single instance folder: manifests, engine
/// configs, and every svg view's drawing against its keyframes.
pub fn validate_project_dir(dir: &Path, run_cargo_tests: bool) -> ValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut checked_views = Vec::new();
    let mut filter_owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut engine_ids: BTreeSet<String> = BTreeSet::new();

    let instances = match crate::project::instance_dirs(dir) {
        Ok(v) => v,
        Err(e) => {
            errors.push(e);
            Vec::new()
        }
    };
    for (slug, inst_dir) in &instances {
        let manifest = match crate::project::read_manifest(inst_dir) {
            Ok(m) => m,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        engine_ids.insert(manifest.engine.id.clone());
        let cfg_path = inst_dir.join("engine/config.json");
        match std::fs::read_to_string(&cfg_path) {
            Ok(s) => {
                match serde_json::from_str::<serde_json::Value>(&s) {
                    Err(e) => errors.push(format!("[{slug}] Invalid engine/config.json: {e}")),
                    // A built-in engine checks its config the way its runtime loads it.
                    Ok(cfg) => {
                        if let Some((p, _)) = crate::sources::plugins().engine(&manifest.engine.id)
                        {
                            for issue in p.validate_engine_config(&manifest.engine.id, &cfg) {
                                errors.push(format!(
                                    "[{slug}] engine/config.json: {}",
                                    issue.message
                                ));
                            }
                        }
                    }
                }
            }
            Err(_) => warnings.push(format!(
                "[{slug}] No engine/config.json (bundles write `{{}}`)"
            )),
        }
        // Sources: entries, editors, and generated files up to date.
        errors.extend(
            crate::sources::check_sources(&manifest)
                .into_iter()
                .map(|e| format!("[{slug}] {e}")),
        );
        for src in &manifest.sources {
            if !inst_dir.join(&src.file).is_file() {
                errors.push(format!("[{slug}] Missing source file {}", src.file));
                continue;
            }
            match crate::sources::generate(inst_dir, src) {
                Ok(None) => warnings.push(format!(
                    "[{slug}] Instance editor `{}` is not in this gizmo build; {} not checked against {}",
                    src.editor,
                    src.generates.join(", "),
                    src.file
                )),
                Ok(Some(files)) => {
                    for (rel, data) in files {
                        if std::fs::read(inst_dir.join(&rel)).ok().as_deref() != Some(data.as_slice()) {
                            errors.push(format!(
                                "[{slug}] {rel} is out of date with {} (run `gizmo generate`)",
                                src.file
                            ));
                        }
                    }
                }
                Err(e) => errors.push(format!("[{slug}] {e}")),
            }
        }
        for vname in manifest.views.keys() {
            for p in std::fs::read_dir(inst_dir.join("views").join(vname))
                .into_iter()
                .flatten()
                .flatten()
            {
                let rel = format!("views/{vname}/{}", p.file_name().to_string_lossy());
                if rel.ends_with(".src.svg") && !manifest.sources.iter().any(|s| s.file == rel) {
                    warnings.push(format!(
                        "[{slug}] {rel} is not a source in gizmo.json (add a `layered-svg` entry to `sources` to have it generate the view)"
                    ));
                }
            }
        }
        for (vname, vdef) in &manifest.views {
            let label = format!("{slug}/{vname}");
            check_view_entry(&label, vdef, &mut errors, &mut warnings);
            checked_views.push(label.clone());
            if vdef.kind != "svg" {
                continue;
            }
            let view_dir = inst_dir.join("views").join(vname);
            let Ok(svg_str) = std::fs::read_to_string(view_dir.join("view.svg")) else {
                errors.push(format!("[{label}] Missing views/{vname}/view.svg"));
                continue;
            };
            let kf_str = std::fs::read_to_string(view_dir.join("keyframes.json"))
                .unwrap_or_else(|_| crate::project::EMPTY_KEYFRAMES.to_string());
            if let Ok((_, _, filters, _)) = collect_svg_ids(&svg_str) {
                for f in filters {
                    filter_owners.entry(f).or_default().push(label.clone());
                }
            }
            let rep = validate_svg_keyframes_pair(&label, &svg_str, &kf_str);
            errors.extend(rep.errors);
            warnings.extend(rep.warnings);
        }
    }
    if engine_ids.len() > 1 {
        errors.push(format!(
            "Instances use different engines ({}); a project bundles one engine",
            engine_ids.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    // Warn/error if multiple views define the exact same SVG <filter id> (DOM collision when embedded together)
    for (fid, owners) in filter_owners {
        if owners.len() > 1 {
            warnings.push(format!(
                "Duplicate SVG <filter id=\"{fid}\"> across views [{}]; give each view a unique filter id to avoid DOM collisions",
                owners.join(", ")
            ));
        }
    }

    if run_cargo_tests && dir.join("Cargo.toml").exists() {
        let status = Command::new("cargo").arg("test").current_dir(dir).output();
        match status {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                errors.push(format!("`cargo test` failed:\n{stderr}"));
            }
            Err(e) => errors.push(format!("Failed to execute `cargo test`: {e}")),
        }
    }

    ValidationReport {
        ok: errors.is_empty(),
        checked_views,
        errors,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_engine_checks_its_config() {
        let dir = std::env::temp_dir().join(format!("gizmo-cfg-validate-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("engine")).unwrap();
        std::fs::write(
            dir.join("gizmo.json"),
            r#"{"version":1,"engine":{"id":"fsm","wasm":"x.js"},"views":{}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("engine/config.json"), "[1, 2]").unwrap();
        let rep = validate_project_dir(&dir, false);
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            rep.errors
                .iter()
                .any(|e| e.contains("engine/config.json: Invalid FSM")),
            "{:?}",
            rep.errors
        );
    }

    #[test]
    fn checks_nav_views_channels_and_version() {
        let dir = std::env::temp_dir().join(format!("gizmo-nav-validate-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("engine")).unwrap();
        std::fs::write(dir.join("engine/config.json"), "{}").unwrap();
        let write = |json: &str| std::fs::write(dir.join("gizmo.json"), json).unwrap();
        let head = r#""version":1,"engine":{"id":"n","wasm":"n.js"}"#;

        write(&format!(
            r#"{{{head},"views":{{
                "nav":{{"kind":"nav","html":"<button data-action=\"next\">Next</button>"}},
                "caption":{{"kind":"nav","channel":"nav","items":["caption"]}}}}}}"#
        ));
        let rep = validate_project_dir(&dir, false);
        assert!(
            rep.ok && rep.warnings.is_empty(),
            "{:?} {:?}",
            rep.errors,
            rep.warnings
        );

        write(&format!(
            r#"{{{head},"views":{{
                "main":{{"kind":"svg"}},
                "t":{{"kind":"timeline","html":"<b>x</b>","channel":""}}}}}}"#
        ));
        let rep = validate_project_dir(&dir, false);
        let all = format!("{:?} {:?}", rep.errors, rep.warnings);
        for needle in [
            "views/main/view.svg",
            "only apply to `nav`",
            "must not be empty",
        ] {
            assert!(all.contains(needle), "expected `{needle}` in {all}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn validates_all_dpc_pairs_cleanly() {
        let rep = validate_svg_keyframes_pair(
            "dpc-neuron",
            include_str!("../../../web/assets/dpc-neuron.svg"),
            include_str!("../../../web/assets/dpc-neuron.keyframes.json"),
        );
        assert!(rep.ok, "unexpected errors: {:?}", rep.errors);
    }

    #[test]
    fn catches_missing_svg_target_id() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><circle id="a" cx="50" cy="50" r="10"/></svg>"#;
        let kf = r#"{"base":{"ghost.opacity":0.0},"keys":{"k":[{"name":"off","coord":0,"values":{"ghost.opacity":0.0}},{"name":"on","coord":1,"values":{"ghost.opacity":1.0}}]}}"#;
        let rep = validate_svg_keyframes_pair("broken", svg, kf);
        assert!(!rep.ok);
        assert!(rep.errors.iter().any(|e| e.contains("#ghost")));
    }

    #[test]
    fn checks_annotations_and_their_targets() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><circle id="a" r="1"/></svg>"#;
        let ok = r#"{"annotations":[{"id":"n1","kind":"note","at":[10,10],"text":"hi $x_1$"},
            {"id":"ax","kind":"axis","from":[0,90],"to":[90,90],"domain":[0,5],"label":"t"}],
            "keys":{"ann(n1):active":[{"name":"off","coord":0,"values":{"@ann:n1.active":0}},
                                      {"name":"on","coord":1,"values":{"@ann:n1.active":1}}]}}"#;
        let rep = validate_svg_keyframes_pair("ok", svg, ok);
        assert!(rep.ok, "unexpected errors: {:?}", rep.errors);

        let bad = r#"{"annotations":[{"id":"n1","kind":"bubble","at":[1,1]},{"id":"n1","kind":"axis"}],
            "keys":{"k":[{"name":"on","coord":1,"values":{"@ann:ghost.visible":1,"@ann:n1.color":1}}]}}"#;
        let rep = validate_svg_keyframes_pair("bad", svg, bad);
        let all = rep.errors.join("\n");
        for needle in [
            "unknown kind `bubble`",
            "Duplicate annotation id `n1`",
            "needs `from/to`",
            "`@ann:ghost` names no annotation",
            "annotations support",
        ] {
            assert!(all.contains(needle), "missing `{needle}` in:\n{all}");
        }
    }
}

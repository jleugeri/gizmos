//! Deterministic validator checking SVG ↔ Keyframes ↔ Manifest integrity.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use gizmo_keyframes::Keyframes;
use serde::Serialize;

use crate::project::GizmoManifest;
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
        errors.push(format!("[{view_name}] Duplicate element id `{d}` inside SVG"));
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
                if let Some((el_id, _attr)) = param.rsplit_once('.') {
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

    for id in referenced_ids {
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

/// Validate a gizmo project directory (reads `gizmo.json` if present, or discovers `assets/*.svg`).
pub fn validate_project_dir(dir: &Path, run_cargo_tests: bool) -> ValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut checked_views = Vec::new();
    let mut filter_owners: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let manifest_path = dir.join("gizmo.json");
    let mut pairs: Vec<(String, std::path::PathBuf, Option<std::path::PathBuf>)> = Vec::new();

    if manifest_path.exists() {
        match std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read gizmo.json: {e}"))
            .and_then(|s| {
                serde_json::from_str::<GizmoManifest>(&s)
                    .map_err(|e| format!("Invalid gizmo.json: {e}"))
            }) {
            Ok(manifest) => {
                let mut check_cfg = |cfg_rel: &str| {
                    let cfg_path = dir.join(cfg_rel);
                    match std::fs::read_to_string(&cfg_path) {
                        Ok(s) => {
                            if let Err(e) = serde_json::from_str::<serde_json::Value>(&s) {
                                errors.push(format!("Invalid config JSON `{cfg_rel}`: {e}"));
                            }
                        }
                        Err(e) => errors.push(format!("Missing config file `{cfg_rel}`: {e}")),
                    }
                };

                for (vname, vdef) in &manifest.views {
                    if matches!(vdef.kind.as_str(), "timeline" | "gpu" | "nav") {
                        checked_views.push(vname.clone());
                        continue;
                    }
                    if let Some(svg_rel) = &vdef.svg {
                        let svg_path = dir.join(svg_rel);
                        let kf_path = vdef.keyframes.as_ref().map(|k| dir.join(k));
                        pairs.push((vname.clone(), svg_path, kf_path));
                    }
                }
                if let Some(cfg_rel) = &manifest.config {
                    check_cfg(cfg_rel);
                }
                for (sc_id, sc) in &manifest.scenarios {
                    for (vname, vdef) in &sc.views {
                        if matches!(vdef.kind.as_str(), "timeline" | "gpu" | "nav") {
                            checked_views.push(format!("{sc_id}/{vname}"));
                            continue;
                        }
                        if let Some(svg_rel) = &vdef.svg {
                            let svg_path = dir.join(svg_rel);
                            let kf_path = vdef.keyframes.as_ref().map(|k| dir.join(k));
                            pairs.push((format!("{sc_id}/{vname}"), svg_path, kf_path));
                        }
                    }
                    if let Some(cfg_rel) = &sc.config {
                        check_cfg(cfg_rel);
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    } else {
        // Fallback: auto-discover assets/*.svg + matching *.keyframes.json
        let assets_dir = dir.join("assets");
        if let Ok(entries) = std::fs::read_dir(&assets_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if fname.ends_with(".svg") && !fname.ends_with(".src.svg") {
                    let stem = fname.trim_end_matches(".svg");
                    let kf = assets_dir.join(format!("{stem}.keyframes.json"));
                    pairs.push((
                        stem.to_string(),
                        p,
                        if kf.exists() { Some(kf) } else { None },
                    ));
                }
            }
        }
    }

    for (vname, svg_path, kf_path) in pairs {
        checked_views.push(vname.clone());
        let svg_str = match std::fs::read_to_string(&svg_path) {
            Ok(s) => s,
            Err(e) => {
                errors.push(format!("[{vname}] Missing SVG `{}`: {e}", svg_path.display()));
                continue;
            }
        };

        if let Ok((_, _, filters, _)) = collect_svg_ids(&svg_str) {
            for f in filters {
                filter_owners.entry(f).or_default().push(vname.clone());
            }
        }

        if let Some(kf_p) = kf_path {
            match std::fs::read_to_string(&kf_p) {
                Ok(kf_str) => {
                    let rep = validate_svg_keyframes_pair(&vname, &svg_str, &kf_str);
                    errors.extend(rep.errors);
                    warnings.extend(rep.warnings);
                }
                Err(e) => {
                    errors.push(format!(
                        "[{vname}] Missing keyframes `{}`: {e}",
                        kf_p.display()
                    ));
                }
            }
        } else {
            let rep = validate_svg_keyframes_pair(&vname, &svg_str, "{}");
            errors.extend(rep.errors);
            warnings.extend(rep.warnings);
        }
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
        let status = Command::new("cargo")
            .arg("test")
            .current_dir(dir)
            .output();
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
}

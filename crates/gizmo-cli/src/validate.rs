//! `gizmo validate <base.svg> <keyframes.json>`: a drawing and its keyframes, checked together.

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ValidationReport {
    pub ok: bool,
    pub checked_views: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Validate a single SVG string + keyframes JSON string pair (the checks of
/// `gizmo_components::svg::check`, labelled with the view's name).
pub fn validate_svg_keyframes_pair(
    view_name: &str,
    svg_str: &str,
    kf_str: &str,
) -> ValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    match serde_json::from_str::<serde_json::Value>(kf_str) {
        Err(e) => errors.push(format!("[{view_name}] Invalid keyframes JSON: {e}")),
        Ok(kf) => {
            for i in gizmo_components::svg::check(svg_str, &kf) {
                let line = format!("[{view_name}] {}", i.message);
                if i.is_error() {
                    errors.push(line);
                } else {
                    warnings.push(line);
                }
            }
        }
    }
    ValidationReport {
        ok: errors.is_empty(),
        checked_views: vec![view_name.to_string()],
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

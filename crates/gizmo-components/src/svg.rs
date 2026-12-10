//! `gizmo/keyed-svg@1`: an SVG drawing and the keyframes that animate it, shown by an `svg` view.

use std::collections::{BTreeMap, BTreeSet};

use gizmo_author::svg_xml::collect_svg_ids;
use gizmo_keyframes::Keyframes;
use gizmo_package::issue::escape_token;
use gizmo_package::{AssetRef, Block, Component, Instance, Interface, Issue, ViewSlot};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The type name.
pub const KEYED_SVG: &str = "gizmo/keyed-svg@1";

/// A drawing and its keyframes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyedSvg {
    /// The SVG: its text, or a file of the instance.
    pub svg: SvgSource,
    /// The keyframes (`base`, `keys`, `format`, `annotations`; see docs/annotations.md).
    #[serde(default = "empty_keyframes")]
    pub keyframes: Value,
}

fn empty_keyframes() -> Value {
    json!({ "base": {}, "keys": {} })
}

/// An SVG's text, or a reference to a file of the instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SvgSource {
    Text(String),
    Asset(AssetRef),
}

impl KeyedSvg {
    /// The SVG text (from the instance's assets for a file reference).
    pub fn svg_text<'a>(&'a self, inst: &'a Instance) -> Result<&'a str, Issue> {
        match &self.svg {
            SvgSource::Text(t) => Ok(t),
            SvgSource::Asset(r) => {
                let bytes = inst
                    .asset(r)
                    .ok_or_else(|| Issue::error("/svg/asset", format!("no file {}", r.asset)))?;
                std::str::from_utf8(bytes)
                    .map_err(|_| Issue::error("/svg/asset", format!("{} is not UTF-8", r.asset)))
            }
        }
    }

    /// Names of the keyframe keys (the signals the drawing follows).
    pub fn key_names(&self) -> Vec<String> {
        self.keyframes
            .get("keys")
            .and_then(Value::as_object)
            .map(|k| k.keys().cloned().collect())
            .unwrap_or_default()
    }
}

/// Annotation kinds the `svg` viewer draws (see `docs/annotations.md`).
pub const ANNOTATION_KINDS: &[&str] = &["note", "label", "text", "line", "arrow", "rect", "axis"];
/// Properties keyframes may drive through `@ann:<id>.<prop>`.
pub const ANNOTATION_PROPS: &[&str] =
    &["visible", "opacity", "active", "x", "y", "value", "rotate"];

/// Check an SVG against its keyframes: well-formed SVG, unique ids, every keyframe target names an
/// element (or an annotation), annotations complete. Issues point into a keyed-svg value (`/svg`,
/// `/keyframes/keys/v(x)/0/values/x.opacity`).
pub fn check(svg: &str, keyframes: &Value) -> Vec<Issue> {
    let mut issues = Vec::new();
    let (svg_ids, dupes, _filters, view_box) = match collect_svg_ids(svg) {
        Ok(r) => r,
        Err(e) => return vec![Issue::error("/svg", format!("Invalid SVG XML: {e}"))],
    };
    if view_box.is_none() {
        issues.push(Issue::warning(
            "/svg",
            "SVG root has no `viewBox` attribute",
        ));
    }
    for d in dupes {
        issues.push(Issue::error(
            "/svg",
            format!("Duplicate element id `{d}` inside SVG"),
        ));
    }
    let kf = match Keyframes::from_json(&keyframes.to_string()) {
        Ok(k) => k,
        Err(e) => {
            issues.push(Issue::error("/keyframes", e));
            return issues;
        }
    };

    // Every `<id>.<attr>` parameter, with where it is.
    let mut targets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut params = |values: &Value, at: String, issues: &mut Vec<Issue>| {
        for param in values.as_object().into_iter().flat_map(|o| o.keys()) {
            let here = format!("{at}/{}", escape_token(param));
            match param.rsplit_once('.') {
                Some((id, attr)) => {
                    if id.starts_with("@ann:") && !ANNOTATION_PROPS.contains(&attr) {
                        issues.push(Issue::error(
                            here.clone(),
                            format!(
                                "`{param}`: annotations support {}",
                                ANNOTATION_PROPS.join(", ")
                            ),
                        ));
                    }
                    targets.entry(id.to_string()).or_default().push(here);
                }
                None => issues.push(Issue::error(
                    here,
                    format!("Parameter `{param}` must have `<element-id>.<attr>` format"),
                )),
            }
        }
    };
    if let Some(base) = keyframes.get("base") {
        params(base, "/keyframes/base".into(), &mut issues);
    }
    for (name, stops) in keyframes
        .get("keys")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let key_at = format!("/keyframes/keys/{}", escape_token(name));
        let Some(stops) = stops.as_array() else {
            continue;
        };
        if stops.is_empty() {
            issues.push(Issue::warning(
                key_at.clone(),
                format!("Key `{name}` has no stops"),
            ));
        }
        for (i, stop) in stops.iter().enumerate() {
            if let Some(values) = stop.get("values") {
                params(values, format!("{key_at}/{i}/values"), &mut issues);
            }
        }
    }

    let ann_ids = check_annotations(keyframes, &mut issues);
    for (id, places) in targets {
        let missing = match id.strip_prefix("@ann:") {
            Some(ann) => (!ann_ids.contains(ann))
                .then(|| format!("Keyframes target `@ann:{ann}` names no annotation")),
            None => (!svg_ids.contains(&id))
                .then(|| format!("Keyframes target missing SVG element id `#{id}`")),
        };
        if let Some(msg) = missing {
            issues.push(Issue::error(places[0].clone(), msg));
        }
    }
    for fmt_key in kf.format.keys() {
        if let Some((id, _)) = fmt_key.rsplit_once('.')
            && !svg_ids.contains(id)
        {
            issues.push(Issue::error(
                format!("/keyframes/format/{}", escape_token(fmt_key)),
                format!("Format template `{fmt_key}` targets missing SVG element `#{id}`"),
            ));
        }
    }
    issues
}

fn check_annotations(keyframes: &Value, issues: &mut Vec<Issue>) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Some(list) = keyframes.get("annotations") else {
        return ids;
    };
    let Some(list) = list.as_array() else {
        issues.push(Issue::error(
            "/keyframes/annotations",
            "`annotations` must be an array",
        ));
        return ids;
    };
    for (i, a) in list.iter().enumerate() {
        let at = format!("/keyframes/annotations/{i}");
        let id = match a.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => {
                issues.push(Issue::error(at, format!("Annotation #{i} has no `id`")));
                continue;
            }
        };
        if !ids.insert(id.clone()) {
            issues.push(Issue::error(
                format!("{at}/id"),
                format!("Duplicate annotation id `{id}`"),
            ));
        }
        let kind = a.get("kind").and_then(Value::as_str).unwrap_or("label");
        if !ANNOTATION_KINDS.contains(&kind) {
            issues.push(Issue::error(
                format!("{at}/kind"),
                format!(
                    "Annotation `{id}` has unknown kind `{kind}` (expected one of {})",
                    ANNOTATION_KINDS.join(", ")
                ),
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
            issues.push(Issue::error(
                at.clone(),
                format!("Annotation `{id}` ({kind}) needs `{m}`"),
            ));
        }
        if matches!(kind, "note" | "label" | "text") && !has("tex") && !has("text") {
            issues.push(Issue::warning(
                at,
                format!("Annotation `{id}` ({kind}) has no `tex` or `text`"),
            ));
        }
    }
    ids
}

/// An `svg` view showing a keyed-svg block at `/views/<slot>`. It writes the drawing to
/// `views/<slot>/view.svg` and `keyframes.json`, and consumes the keyframes' keys.
pub struct SvgView {
    slot: String,
    label: String,
    optional: bool,
    view: ViewSlot,
}

impl SvgView {
    pub fn new(slot: &str) -> Self {
        Self {
            slot: slot.into(),
            label: slot.into(),
            optional: false,
            view: ViewSlot::new(slot, "svg").showing(&format!("/views/{slot}")),
        }
    }

    pub fn label(mut self, label: &str) -> Self {
        self.label = label.into();
        self.view = self.view.labelled(label);
        self
    }

    /// A viewer setting for every instance (`aspect_ratio`, …).
    pub fn prop(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.view = self.view.prop(key, value);
        self
    }

    /// Instances may leave the view without a drawing.
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// The block's JSON Pointer.
    pub fn at(&self) -> String {
        format!("/views/{}", escape_token(&self.slot))
    }

    fn drawing(&self, inst: &Instance) -> Option<Result<KeyedSvg, Vec<Issue>>> {
        inst.get(&self.at())?;
        Some(inst.typed(&self.at()))
    }
}

/// A drawing's values with its keys at given places, as the engine computes them: `value` is
/// `{ keyframes, at: { <key>: <coord> } }`; the result is a JSON object of `"<id>.<attr>"` → value
/// (base and keys, the patch a page applies). The keyed-SVG editor shows a drawing's looks with
/// it, so the editor and the engine interpolate with the same code (gizmo-keyframes).
pub fn frame_at(value: &Value) -> Result<String, String> {
    let kf = Keyframes::from_json(
        &value
            .get("keyframes")
            .cloned()
            .unwrap_or(json!({}))
            .to_string(),
    )?;
    let mut state = gizmo_keyframes::State::new();
    if let Some(at) = value.get("at").and_then(Value::as_object) {
        for (k, c) in at {
            state.set(k.clone(), coord(c));
        }
    }
    let mut frame = kf.eval(&state);
    frame.mark_all_dirty();
    Ok(frame
        .flush_dirty_attrs(&kf.format)
        .unwrap_or_else(|| "{}".into()))
}

/// A key's coordinate as given: a number, or floating (`NaN`) for `null`, `"Z"` and other text.
fn coord(c: &Value) -> f32 {
    c.as_f64().map_or(f32::NAN, |x| x as f32)
}

impl Component for SvgView {
    fn drawings(&self) -> Vec<(String, gizmo_package::DrawFn)> {
        vec![("frame".into(), std::sync::Arc::new(frame_at))]
    }

    fn blocks(&self) -> Vec<Block> {
        let b = Block::typed::<KeyedSvg>(&self.at(), KEYED_SVG, &self.label).main();
        vec![if self.optional { b.optional() } else { b }]
    }

    fn views(&self) -> Vec<ViewSlot> {
        vec![self.view.clone()]
    }

    fn interface(&self, inst: &Instance, iface: &mut Interface) {
        if let Some(Ok(d)) = self.drawing(inst) {
            iface.consumes.extend(d.key_names());
        }
    }

    fn validate(&self, inst: &Instance, _iface: &Interface, issues: &mut Vec<Issue>) {
        let at = self.at();
        let Some(Ok(d)) = self.drawing(inst) else {
            return;
        };
        match d.svg_text(inst) {
            Ok(svg) => issues.extend(check(svg, &d.keyframes).into_iter().map(|i| i.under(&at))),
            Err(i) => issues.push(i.under(&at)),
        }
    }

    fn generate(
        &self,
        inst: &Instance,
        _iface: &Interface,
        files: &mut BTreeMap<String, Vec<u8>>,
        issues: &mut Vec<Issue>,
    ) {
        let Some(d) = self.drawing(inst) else { return };
        let d = match d {
            Ok(d) => d,
            Err(e) => return issues.extend(e),
        };
        match d.svg_text(inst) {
            Ok(svg) => {
                let dir = format!("views/{}", self.slot);
                files.insert(format!("{dir}/view.svg"), svg.as_bytes().to_vec());
                let kf =
                    serde_json::to_string_pretty(&d.keyframes).expect("keyframes serialize") + "\n";
                files.insert(format!("{dir}/keyframes.json"), kf.into_bytes());
            }
            Err(i) => issues.push(i.under(&self.at())),
        }
    }
}

/// `svg` as a page shows it with its keys at `at` (`{ <key>: <coord> }`, `null` or `"Z"` for
/// floating): the drawing's frame ([`frame_at`]) written into its elements. For pictures without
/// a page (`gizmo mcp`'s `render_png`, schem's `render_schematic`).
pub fn render_frame(svg: &str, keyframes: &Value, at: &Value) -> Result<String, String> {
    let attrs: serde_json::Map<String, Value> =
        serde_json::from_str(&frame_at(&json!({ "keyframes": keyframes, "at": at }))?)
            .map_err(|e| e.to_string())?;
    let mut doc = gizmo_author::svg_xml::parse_svg(svg)?;
    let mut by_id: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (k, v) in attrs {
        if let (Some((id, attr)), Some(text)) = (k.rsplit_once('.'), v.as_str())
            && !id.starts_with('@')
        {
            by_id
                .entry(id.to_string())
                .or_default()
                .push((attr.to_string(), text.to_string()));
        }
    }
    fn walk(
        e: &mut gizmo_author::svg_xml::XmlElement,
        by_id: &BTreeMap<String, Vec<(String, String)>>,
    ) {
        if let Some(sets) = e.attr("id").and_then(|id| by_id.get(id)) {
            for (attr, text) in sets.clone() {
                if attr == "text" {
                    e.set_text_content(text);
                } else {
                    e.set_attr(&attr, text);
                }
            }
        }
        for c in &mut e.children {
            if let gizmo_author::svg_xml::XmlNode::Element(c) = c {
                walk(c, by_id);
            }
        }
    }
    walk(&mut doc.root, &by_id);
    Ok(doc.serialize())
}

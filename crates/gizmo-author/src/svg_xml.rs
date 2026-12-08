//! Lightweight zero-dependency SVG XML DOM parser, inspector, multi-layer Inkscape keyframe
//! compiler, and static SVG snapshot renderer.

use std::collections::{BTreeMap, BTreeSet};

use gizmo_keyframes::Frame;
use serde::Serialize;
use serde_json::{Map, Value as JsonValue};

use crate::eval::format_svg_attr;

#[derive(Clone, Debug)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
    Comment(String),
    Raw(String), // <?xml ...?> or <!DOCTYPE ...>
}

#[derive(Clone, Debug)]
pub struct XmlElement {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    pub fn local_tag(&self) -> &str {
        self.tag
            .rsplit_once(':')
            .map(|(_, t)| t)
            .unwrap_or(&self.tag)
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, name: &str, value: String) {
        if let Some((_, v)) = self.attrs.iter_mut().find(|(k, _)| k == name) {
            *v = value;
        } else {
            self.attrs.push((name.to_string(), value));
        }
    }

    pub fn remove_attr(&mut self, name: &str) {
        self.attrs.retain(|(k, _)| k != name);
    }

    pub fn text_content(&self) -> String {
        let mut out = String::new();
        for ch in &self.children {
            match ch {
                XmlNode::Text(t) => out.push_str(t),
                XmlNode::Element(e) => out.push_str(&e.text_content()),
                _ => {}
            }
        }
        out
    }

    pub fn set_text_content(&mut self, text: String) {
        self.children = vec![XmlNode::Text(text)];
    }
}

pub struct XmlDocument {
    pub preamble: Vec<XmlNode>,
    pub root: XmlElement,
}

impl XmlDocument {
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for n in &self.preamble {
            serialize_node(n, &mut out);
        }
        serialize_element(&self.root, &mut out);
        out
    }
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        rest = &rest[idx + 1..];
        if let Some(semi) = rest.find(';') {
            let ent = &rest[..semi];
            match ent {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&ent[2..], 16)
                        && let Some(c) = char::from_u32(code)
                    {
                        out.push(c);
                    }
                }
                _ if ent.starts_with('#') => {
                    if let Ok(code) = ent[1..].parse::<u32>()
                        && let Some(c) = char::from_u32(code)
                    {
                        out.push(c);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(ent);
                    out.push(';');
                }
            }
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
        }
    }
    out.push_str(rest);
    out
}

fn serialize_node(node: &XmlNode, out: &mut String) {
    match node {
        XmlNode::Element(el) => serialize_element(el, out),
        XmlNode::Text(t) => out.push_str(&escape_text(t)),
        XmlNode::Comment(c) => {
            out.push_str("<!--");
            out.push_str(c);
            out.push_str("-->");
        }
        XmlNode::Raw(r) => out.push_str(r),
    }
}

fn serialize_element(el: &XmlElement, out: &mut String) {
    out.push('<');
    out.push_str(&el.tag);
    for (k, v) in &el.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape_attr(v));
        out.push('"');
    }
    if el.children.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        for ch in &el.children {
            serialize_node(ch, out);
        }
        out.push_str("</");
        out.push_str(&el.tag);
        out.push('>');
    }
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if c.is_whitespace() {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_name(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(c) = self.rest().chars().next() {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.') {
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("Expected XML name at byte {}", self.pos));
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn parse_attr_value(&mut self) -> Result<String, String> {
        self.skip_ws();
        let quote = self
            .rest()
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| format!("Expected quote for attribute value at byte {}", self.pos))?;
        self.pos += 1;
        let start = self.pos;
        let end_rel = self
            .rest()
            .find(quote)
            .ok_or_else(|| format!("Unterminated attribute value at byte {start}"))?;
        let raw = &self.src[start..start + end_rel];
        self.pos = start + end_rel + 1;
        Ok(unescape_xml(raw))
    }

    fn parse_element(&mut self) -> Result<XmlElement, String> {
        if !self.starts_with("<") {
            return Err(format!("Expected '<' at byte {}", self.pos));
        }
        self.pos += 1;
        let tag = self.parse_name()?;
        let mut attrs = Vec::new();

        loop {
            self.skip_ws();
            if self.starts_with("/>") {
                self.pos += 2;
                return Ok(XmlElement {
                    tag,
                    attrs,
                    children: Vec::new(),
                });
            }
            if self.starts_with(">") {
                self.pos += 1;
                break;
            }
            let name = self.parse_name()?;
            self.skip_ws();
            if !self.starts_with("=") {
                return Err(format!(
                    "Expected '=' after attribute `{name}` at byte {}",
                    self.pos
                ));
            }
            self.pos += 1;
            let value = self.parse_attr_value()?;
            attrs.push((name, value));
        }

        let mut children = Vec::new();
        loop {
            if self.rest().is_empty() {
                return Err(format!("Unclosed XML element `<{tag}>`"));
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close_tag = self.parse_name()?;
                self.skip_ws();
                if !self.starts_with(">") {
                    return Err(format!("Expected '>' closing `</{close_tag}>`"));
                }
                self.pos += 1;
                if close_tag != tag {
                    return Err(format!(
                        "Mismatched XML closing tag: expected `</{tag}>`, got `</{close_tag}>`"
                    ));
                }
                break;
            } else if self.starts_with("<!--") {
                self.pos += 4;
                let end = self
                    .rest()
                    .find("-->")
                    .ok_or_else(|| "Unterminated XML comment".to_string())?;
                let c = self.rest()[..end].to_string();
                self.pos += end + 3;
                children.push(XmlNode::Comment(c));
            } else if self.starts_with("<![CDATA[") {
                self.pos += 9;
                let end = self
                    .rest()
                    .find("]]>")
                    .ok_or_else(|| "Unterminated CDATA section".to_string())?;
                let t = self.rest()[..end].to_string();
                self.pos += end + 3;
                children.push(XmlNode::Text(t));
            } else if self.starts_with("<?") {
                let end = self
                    .rest()
                    .find("?>")
                    .ok_or_else(|| "Unterminated processing instruction".to_string())?;
                let raw = self.rest()[..end + 2].to_string();
                self.pos += end + 2;
                children.push(XmlNode::Raw(raw));
            } else if self.starts_with("<") {
                children.push(XmlNode::Element(self.parse_element()?));
            } else {
                let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
                let raw = &self.rest()[..next_lt];
                self.pos += next_lt;
                children.push(XmlNode::Text(unescape_xml(raw)));
            }
        }

        Ok(XmlElement {
            tag,
            attrs,
            children,
        })
    }

    fn parse_document(&mut self) -> Result<XmlDocument, String> {
        let mut preamble = Vec::new();
        // Strip UTF-8 BOM if present
        if self.starts_with("\u{feff}") {
            self.pos += 3;
        }
        loop {
            let ws_start = self.pos;
            self.skip_ws();
            if self.pos > ws_start && !preamble.is_empty() {
                preamble.push(XmlNode::Text(self.src[ws_start..self.pos].to_string()));
            }
            if self.starts_with("<?") {
                let end = self
                    .rest()
                    .find("?>")
                    .ok_or_else(|| "Unterminated XML declaration".to_string())?;
                preamble.push(XmlNode::Raw(self.rest()[..end + 2].to_string()));
                self.pos += end + 2;
            } else if self.starts_with("<!--") {
                self.pos += 4;
                let end = self
                    .rest()
                    .find("-->")
                    .ok_or_else(|| "Unterminated XML comment".to_string())?;
                preamble.push(XmlNode::Comment(self.rest()[..end].to_string()));
                self.pos += end + 3;
            } else if self.starts_with("<!DOCTYPE") {
                let end = self
                    .rest()
                    .find('>')
                    .ok_or_else(|| "Unterminated DOCTYPE".to_string())?;
                preamble.push(XmlNode::Raw(self.rest()[..end + 1].to_string()));
                self.pos += end + 1;
            } else if self.starts_with("<") {
                let root = self.parse_element()?;
                return Ok(XmlDocument { preamble, root });
            } else {
                return Err("No root XML element found".to_string());
            }
        }
    }
}

pub fn parse_svg(svg_str: &str) -> Result<XmlDocument, String> {
    Parser::new(svg_str).parse_document()
}

// ---------------------------------------------------------------------------
// Style, Color, and Transform Helpers (matching tools/svg_keyframes.py)
// ---------------------------------------------------------------------------

const COLOR_ATTRS: &[&str] = &["fill", "stroke", "stop-color"];
const SCALAR_ATTRS: &[&str] = &[
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "stroke-width",
    "stroke-dashoffset",
    "r",
    "rx",
    "ry",
    "cx",
    "cy",
    "x",
    "y",
    "width",
    "height",
    "font-size",
];

fn parse_style(style_str: Option<&str>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(s) = style_str else {
        return out;
    };
    for part in s.split(';') {
        if let Some((k, v)) = part.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if !k.is_empty() && !v.is_empty() {
                out.insert(k.to_string(), v.to_string());
            }
        }
    }
    out
}

fn format_style(map: &BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(";")
}

fn get_prop(el: &XmlElement, prop: &str) -> Option<String> {
    let style = parse_style(el.attr("style"));
    if let Some(v) = style.get(prop) {
        return Some(v.clone());
    }
    el.attr(prop).map(str::to_string)
}

fn parse_color(raw: &str) -> Option<[f32; 4]> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s == "none" || s.starts_with("url(") {
        return None;
    }
    match s.as_str() {
        "black" => return Some([0.0, 0.0, 0.0, 1.0]),
        "white" => return Some([1.0, 1.0, 1.0, 1.0]),
        "red" => return Some([1.0, 0.0, 0.0, 1.0]),
        "green" => return Some([0.0, 0.502, 0.0, 1.0]),
        "blue" => return Some([0.0, 0.0, 1.0, 1.0]),
        "yellow" => return Some([1.0, 1.0, 0.0, 1.0]),
        "cyan" => return Some([0.0, 1.0, 1.0, 1.0]),
        "magenta" => return Some([1.0, 0.0, 1.0, 1.0]),
        "gray" | "grey" => return Some([0.502, 0.502, 0.502, 1.0]),
        "orange" => return Some([1.0, 0.647, 0.0, 1.0]),
        "purple" => return Some([0.502, 0.0, 0.502, 1.0]),
        "transparent" => return Some([0.0, 0.0, 0.0, 0.0]),
        _ => {}
    }
    if let Some(hex) = s.strip_prefix('#') {
        let parse_byte = |h: &str| {
            u8::from_str_radix(h, 16)
                .ok()
                .map(|b| round4(b as f32 / 255.0))
        };
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                return Some([
                    round4(r as f32 / 255.0),
                    round4(g as f32 / 255.0),
                    round4(b as f32 / 255.0),
                    1.0,
                ]);
            }
            6 => {
                return Some([
                    parse_byte(&hex[0..2])?,
                    parse_byte(&hex[2..4])?,
                    parse_byte(&hex[4..6])?,
                    1.0,
                ]);
            }
            8 => {
                return Some([
                    parse_byte(&hex[0..2])?,
                    parse_byte(&hex[2..4])?,
                    parse_byte(&hex[4..6])?,
                    parse_byte(&hex[6..8])?,
                ]);
            }
            _ => return None,
        }
    }
    if (s.starts_with("rgb(") || s.starts_with("rgba(")) && s.ends_with(')') {
        let inner = s.split_once('(')?.1.strip_suffix(')')?;
        let nums = parse_numbers(inner);
        if nums.len() >= 3 {
            let a = if nums.len() >= 4 { nums[3] } else { 1.0 };
            return Some([
                round4((nums[0] / 255.0).clamp(0.0, 1.0)),
                round4((nums[1] / 255.0).clamp(0.0, 1.0)),
                round4((nums[2] / 255.0).clamp(0.0, 1.0)),
                round4(a.clamp(0.0, 1.0)),
            ]);
        }
    }
    None
}

fn parse_scalar(raw: &str) -> Option<f32> {
    let s = raw.trim().trim_end_matches("px").trim();
    s.parse::<f32>().ok().map(round4)
}

fn parse_numbers(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let is_sign = matches!(c, '+' | '-');
        let prev_exp = i > 0 && matches!(chars[i - 1], 'e' | 'E');
        if c.is_ascii_digit()
            || c == '.'
            || (matches!(c, 'e' | 'E') && !cur.is_empty())
            || (is_sign && (cur.is_empty() || prev_exp))
        {
            cur.push(c);
        } else if is_sign && !cur.is_empty() {
            if let Ok(v) = cur.parse::<f32>() {
                out.push(v);
            }
            cur.clear();
            cur.push(c);
        } else if !cur.is_empty() {
            if let Ok(v) = cur.parse::<f32>() {
                out.push(v);
            }
            cur.clear();
        }
    }
    if !cur.is_empty()
        && let Ok(v) = cur.parse::<f32>()
    {
        out.push(v);
    }
    out
}

fn round4(x: f32) -> f32 {
    (x * 10_000.0).round() / 10_000.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Transform2d {
    tx: f32,
    ty: f32,
    rot: f32,
    sx: f32,
    sy: f32,
    px: f32,
    py: f32,
}

impl Default for Transform2d {
    fn default() -> Self {
        Self {
            tx: 0.0,
            ty: 0.0,
            rot: 0.0,
            sx: 1.0,
            sy: 1.0,
            px: 0.0,
            py: 0.0,
        }
    }
}

impl Transform2d {
    fn to_json(self) -> JsonValue {
        serde_json::json!({
            "tx": round4(self.tx),
            "ty": round4(self.ty),
            "rot": round4(self.rot),
            "sx": round4(self.sx),
            "sy": round4(self.sy),
            "px": round4(self.px),
            "py": round4(self.py),
        })
    }

    fn approx_eq(self, other: Self) -> bool {
        (self.tx - other.tx).abs() < 1e-4
            && (self.ty - other.ty).abs() < 1e-4
            && (self.rot - other.rot).abs() < 1e-4
            && (self.sx - other.sx).abs() < 1e-4
            && (self.sy - other.sy).abs() < 1e-4
            && (self.px - other.px).abs() < 1e-4
            && (self.py - other.py).abs() < 1e-4
    }
}

fn mat_mul(m1: [f32; 6], m2: [f32; 6]) -> [f32; 6] {
    let [a1, b1, c1, d1, e1, f1] = m1;
    let [a2, b2, c2, d2, e2, f2] = m2;
    [
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    ]
}

fn parse_svg_transform(raw: Option<&str>) -> Option<Transform2d> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let mut ops: Vec<(String, Vec<f32>)> = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_ascii_lowercase();
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else {
            break;
        };
        let nums = parse_numbers(&after[..close]);
        ops.push((name, nums));
        rest = &after[close + 1..];
    }
    if ops.is_empty() {
        return None;
    }

    // Fast path for clean non-matrix SVG transforms preserving explicit pivot
    if !ops.iter().any(|(n, _)| n == "matrix") {
        let mut tr = Transform2d::default();
        for (name, nums) in &ops {
            match name.as_str() {
                "translate" => {
                    tr.tx += nums.first().copied().unwrap_or(0.0);
                    tr.ty += nums.get(1).copied().unwrap_or(0.0);
                }
                "rotate" => {
                    tr.rot += nums.first().copied().unwrap_or(0.0);
                    if nums.len() >= 3 {
                        tr.px = nums[1];
                        tr.py = nums[2];
                    }
                }
                "scale" => {
                    let sx = nums.first().copied().unwrap_or(1.0);
                    let sy = nums.get(1).copied().unwrap_or(sx);
                    tr.sx *= sx;
                    tr.sy *= sy;
                }
                _ => {}
            }
        }
        return Some(tr);
    }

    // General matrix composition & QR decomposition
    let mut m = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    for (name, nums) in &ops {
        let step = match name.as_str() {
            "matrix" if nums.len() >= 6 => [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]],
            "translate" => [
                1.0,
                0.0,
                0.0,
                1.0,
                nums.first().copied().unwrap_or(0.0),
                nums.get(1).copied().unwrap_or(0.0),
            ],
            "scale" => {
                let sx = nums.first().copied().unwrap_or(1.0);
                let sy = nums.get(1).copied().unwrap_or(sx);
                [sx, 0.0, 0.0, sy, 0.0, 0.0]
            }
            "rotate" => {
                let ang = nums.first().copied().unwrap_or(0.0).to_radians();
                let (sn, cs) = ang.sin_cos();
                if nums.len() >= 3 {
                    let (px, py) = (nums[1], nums[2]);
                    let t1 = [1.0, 0.0, 0.0, 1.0, px, py];
                    let r = [cs, sn, -sn, cs, 0.0, 0.0];
                    let t2 = [1.0, 0.0, 0.0, 1.0, -px, -py];
                    mat_mul(mat_mul(t1, r), t2)
                } else {
                    [cs, sn, -sn, cs, 0.0, 0.0]
                }
            }
            _ => continue,
        };
        m = mat_mul(m, step);
    }

    let [a, b, c, d, e, f] = m;
    let sx = a.hypot(b);
    let det = a * d - b * c;
    let sy = if sx > 1e-8 { det / sx } else { c.hypot(d) };
    let rot = b.atan2(a).to_degrees();
    Some(Transform2d {
        tx: round4(e),
        ty: round4(f),
        rot: round4(rot),
        sx: round4(sx),
        sy: round4(sy),
        px: 0.0,
        py: 0.0,
    })
}

/// Parse Inkscape layer naming convention: `key:<key_name>[:<stop_name>]=<coord>`.
pub fn parse_key_layer_label(label: &str) -> Option<(String, String, f32)> {
    let rest = label.trim().strip_prefix("key:")?;
    let (lhs, coord_str) = rest.split_once('=')?;
    let coord: f32 = coord_str.trim().parse().ok()?;
    let (key_name, stop_name) = match lhs.split_once(':') {
        Some((k, s)) => (k.trim(), s.trim()),
        None => (lhs.trim(), coord_str.trim()),
    };
    if key_name.is_empty() {
        return None;
    }
    Some((key_name.to_string(), stop_name.to_string(), coord))
}

fn is_inkscape_layer(el: &XmlElement) -> bool {
    el.local_tag() == "g" && el.attr("inkscape:groupmode") == Some("layer")
}

// ---------------------------------------------------------------------------
// Inspection API (`gizmo inspect`)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct LayerInfo {
    pub id: Option<String>,
    pub label: String,
    pub key_spec: Option<KeyLayerSpec>,
}

#[derive(Debug, Serialize)]
pub struct KeyLayerSpec {
    pub key: String,
    pub stop: String,
    pub coord: f32,
}

#[derive(Debug, Serialize)]
pub struct ElementInfo {
    pub id: Option<String>,
    pub label: Option<String>,
    pub tag: String,
    pub layer: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SvgInspection {
    pub view_box: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
    pub filters: Vec<String>,
    pub duplicate_ids: Vec<String>,
    pub layers: Vec<LayerInfo>,
    pub elements: Vec<ElementInfo>,
}

pub fn inspect_svg(svg_str: &str) -> Result<SvgInspection, String> {
    let doc = parse_svg(svg_str)?;
    let mut filters = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut duplicate_ids = Vec::new();
    let mut layers = Vec::new();
    let mut elements = Vec::new();

    fn walk(
        el: &XmlElement,
        cur_layer: Option<&str>,
        filters: &mut Vec<String>,
        seen_ids: &mut BTreeSet<String>,
        duplicate_ids: &mut Vec<String>,
        layers: &mut Vec<LayerInfo>,
        elements: &mut Vec<ElementInfo>,
    ) {
        if let Some(id) = el.attr("id")
            && !seen_ids.insert(id.to_string())
        {
            duplicate_ids.push(id.to_string());
        }
        if el.local_tag() == "filter"
            && let Some(id) = el.attr("id")
        {
            filters.push(id.to_string());
        }

        if is_inkscape_layer(el) {
            let label = el
                .attr("inkscape:label")
                .or_else(|| el.attr("id"))
                .unwrap_or("layer")
                .to_string();
            let key_spec = parse_key_layer_label(&label).map(|(key, stop, coord)| KeyLayerSpec {
                key,
                stop,
                coord,
            });
            layers.push(LayerInfo {
                id: el.attr("id").map(str::to_string),
                label: label.clone(),
                key_spec,
            });
            for ch in &el.children {
                if let XmlNode::Element(child) = ch {
                    walk(
                        child,
                        Some(&label),
                        filters,
                        seen_ids,
                        duplicate_ids,
                        layers,
                        elements,
                    );
                }
            }
            return;
        }

        let tag = el.local_tag();
        if tag != "svg" && tag != "defs" && tag != "metadata" && tag != "namedview" {
            let id = el.attr("id").map(str::to_string);
            let label = el.attr("inkscape:label").map(str::to_string);
            if id.is_some() || label.is_some() {
                let mut props = BTreeMap::new();
                for &p in COLOR_ATTRS.iter().chain(SCALAR_ATTRS.iter()) {
                    if let Some(v) = get_prop(el, p) {
                        props.insert(p.to_string(), v);
                    }
                }
                let text = if tag == "text" {
                    let t = el.text_content().trim().to_string();
                    if t.is_empty() { None } else { Some(t) }
                } else {
                    None
                };
                elements.push(ElementInfo {
                    id,
                    label,
                    tag: tag.to_string(),
                    layer: cur_layer.map(str::to_string),
                    props,
                    transform: el.attr("transform").map(str::to_string),
                    text,
                });
            }
        }

        for ch in &el.children {
            if let XmlNode::Element(child) = ch {
                walk(
                    child,
                    cur_layer,
                    filters,
                    seen_ids,
                    duplicate_ids,
                    layers,
                    elements,
                );
            }
        }
    }

    walk(
        &doc.root,
        None,
        &mut filters,
        &mut seen_ids,
        &mut duplicate_ids,
        &mut layers,
        &mut elements,
    );

    Ok(SvgInspection {
        view_box: doc.root.attr("viewBox").map(str::to_string),
        width: doc.root.attr("width").map(str::to_string),
        height: doc.root.attr("height").map(str::to_string),
        filters,
        duplicate_ids,
        layers,
        elements,
    })
}

pub type CollectedSvgIds = (BTreeSet<String>, Vec<String>, Vec<String>, Option<String>);

/// Collect all element `id`s and `<filter id>`s in a runtime SVG.
pub fn collect_svg_ids(svg_str: &str) -> Result<CollectedSvgIds, String> {
    let doc = parse_svg(svg_str)?;
    let mut ids = BTreeSet::new();
    let mut dupes = Vec::new();
    let mut filters = Vec::new();

    fn walk(
        el: &XmlElement,
        ids: &mut BTreeSet<String>,
        dupes: &mut Vec<String>,
        filters: &mut Vec<String>,
    ) {
        if let Some(id) = el.attr("id")
            && !ids.insert(id.to_string())
        {
            dupes.push(id.to_string());
        }
        if el.local_tag() == "filter"
            && let Some(id) = el.attr("id")
        {
            filters.push(id.to_string());
        }
        for ch in &el.children {
            if let XmlNode::Element(c) = ch {
                walk(c, ids, dupes, filters);
            }
        }
    }
    walk(&doc.root, &mut ids, &mut dupes, &mut filters);
    Ok((
        ids,
        dupes,
        filters,
        doc.root.attr("viewBox").map(str::to_string),
    ))
}

// ---------------------------------------------------------------------------
// Multi-Layer Inkscape SVG Compiler (`gizmo compile-svg`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum ExtractedVal {
    Color([f32; 4]),
    Scalar(f32),
    Transform(Transform2d),
}

impl ExtractedVal {
    fn approx_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Color(a), Self::Color(b)) => a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4),
            (Self::Scalar(a), Self::Scalar(b)) => (a - b).abs() < 1e-4,
            (Self::Transform(a), Self::Transform(b)) => a.approx_eq(*b),
            _ => false,
        }
    }

    fn to_json(&self) -> JsonValue {
        match self {
            Self::Color(c) => serde_json::json!(c),
            Self::Scalar(x) => serde_json::json!(round4(*x)),
            Self::Transform(t) => t.to_json(),
        }
    }
}

fn extract_element_props(el: &XmlElement) -> (BTreeMap<String, ExtractedVal>, Option<String>) {
    let mut props = BTreeMap::new();
    for &attr in COLOR_ATTRS {
        if let Some(raw) = get_prop(el, attr)
            && let Some(rgba) = parse_color(&raw)
        {
            props.insert(attr.to_string(), ExtractedVal::Color(rgba));
        }
    }
    for &attr in SCALAR_ATTRS {
        if let Some(raw) = get_prop(el, attr)
            && let Some(val) = parse_scalar(&raw)
        {
            props.insert(attr.to_string(), ExtractedVal::Scalar(val));
        }
    }
    if let Some(tr) = parse_svg_transform(el.attr("transform")) {
        props.insert("transform".to_string(), ExtractedVal::Transform(tr));
    }
    let mut text_fmt = None;
    if el.local_tag() == "text" {
        let raw_text = el.text_content().trim().to_string();
        let nums = parse_numbers(&raw_text);
        if nums.len() == 1 {
            props.insert("text".to_string(), ExtractedVal::Scalar(round4(nums[0])));
            // Build template replacing the single numeric span with `{}`
            if let Some((start, end)) = find_first_number_span(&raw_text) {
                let tpl = format!("{}{{}}{}", &raw_text[..start], &raw_text[end..]);
                if tpl != "{}" {
                    text_fmt = Some(tpl);
                }
            }
        }
    }
    (props, text_fmt)
}

fn find_first_number_span(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_digit()
            || ((c == '-' || c == '+')
                && i + 1 < bytes.len()
                && (bytes[i + 1] as char).is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < bytes.len() && matches!(bytes[i] as char, '0'..='9' | '.') {
                i += 1;
            }
            return Some((start, i));
        }
        i += 1;
    }
    None
}

fn canonical_name(el: &XmlElement) -> Option<String> {
    el.attr("inkscape:label")
        .or_else(|| el.attr("id"))
        .map(str::to_string)
}

fn strip_editor_metadata(el: &mut XmlElement) {
    el.attrs.retain(|(k, _)| {
        !k.starts_with("inkscape:")
            && !k.starts_with("sodipodi:")
            && k != "xmlns:inkscape"
            && k != "xmlns:sodipodi"
    });
    el.children.retain(|n| match n {
        XmlNode::Element(c) => c.local_tag() != "namedview" && c.local_tag() != "metadata",
        _ => true,
    });
    for ch in &mut el.children {
        if let XmlNode::Element(c) = ch {
            strip_editor_metadata(c);
        }
    }
}

/// Compile a multi-layer Inkscape SVG into `(clean_runtime_svg, keyframes_json)`.
pub fn compile_multilayer_svg(svg_str: &str) -> Result<(String, JsonValue), String> {
    let mut doc = parse_svg(svg_str)?;

    // Collect key layers vs base layers from direct children of <svg>
    let mut key_layers: Vec<(String, String, f32, XmlElement)> = Vec::new();
    let mut kept_children = Vec::new();

    for node in doc.root.children.drain(..) {
        match node {
            XmlNode::Element(el) if is_inkscape_layer(&el) => {
                let label = el.attr("inkscape:label").unwrap_or("");
                if let Some((key_name, stop_name, coord)) = parse_key_layer_label(label) {
                    key_layers.push((key_name, stop_name, coord, el));
                } else {
                    kept_children.push(XmlNode::Element(el));
                }
            }
            other => kept_children.push(other),
        }
    }
    doc.root.children = kept_children;

    // Index base elements by canonical name (inkscape:label or id) and normalize their `id`
    let mut base_props: BTreeMap<String, (String, BTreeMap<String, ExtractedVal>)> =
        BTreeMap::new();
    let mut format_map: BTreeMap<String, String> = BTreeMap::new();

    fn index_base(
        el: &mut XmlElement,
        base_props: &mut BTreeMap<String, (String, BTreeMap<String, ExtractedVal>)>,
        format_map: &mut BTreeMap<String, String>,
    ) {
        let tag = el.local_tag();
        if tag != "svg"
            && tag != "defs"
            && tag != "metadata"
            && tag != "namedview"
            && !is_inkscape_layer(el)
            && let Some(name) = canonical_name(el)
        {
            let target_id = el
                .attr("id")
                .map(str::to_string)
                .unwrap_or_else(|| name.clone());
            // If inkscape:label was provided and differs from Inkscape auto-id, normalize id to label
            let final_id = if let Some(lbl) = el.attr("inkscape:label").map(str::to_string) {
                el.set_attr("id", lbl.clone());
                lbl
            } else {
                target_id
            };
            let (props, fmt) = extract_element_props(el);
            if let Some(tpl) = fmt {
                format_map.insert(format!("{final_id}.text"), tpl);
            }
            base_props.insert(name, (final_id, props));
        }
        for ch in &mut el.children {
            if let XmlNode::Element(c) = ch {
                index_base(c, base_props, format_map);
            }
        }
    }
    index_base(&mut doc.root, &mut base_props, &mut format_map);

    // Extract stops per key
    type StopEntry = (String, f32, BTreeMap<String, ExtractedVal>);
    let mut raw_keys: BTreeMap<String, Vec<StopEntry>> = BTreeMap::new();
    let mut referenced_params: BTreeSet<String> = BTreeSet::new();

    fn collect_layer_elements<'a>(el: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
        if !is_inkscape_layer(el) {
            out.push(el);
        }
        for ch in &el.children {
            if let XmlNode::Element(c) = ch {
                collect_layer_elements(c, out);
            }
        }
    }

    for (key_name, stop_name, coord, layer_el) in &key_layers {
        let mut els = Vec::new();
        collect_layer_elements(layer_el, &mut els);
        let mut stop_vals: BTreeMap<String, ExtractedVal> = BTreeMap::new();
        for el in els {
            let Some(name) = canonical_name(el) else {
                continue;
            };
            let Some((target_id, b_props)) = base_props.get(&name) else {
                continue;
            };
            let (s_props, fmt) = extract_element_props(el);
            if let Some(tpl) = fmt {
                format_map.entry(format!("{target_id}.text")).or_insert(tpl);
            }
            for (attr, val) in s_props {
                let param = format!("{target_id}.{attr}");
                let changed = match b_props.get(&attr) {
                    Some(bv) => !bv.approx_eq(&val),
                    None => true,
                };
                if changed {
                    referenced_params.insert(param.clone());
                    stop_vals.insert(param, val);
                }
            }
        }
        raw_keys
            .entry(key_name.clone())
            .or_default()
            .push((stop_name.clone(), *coord, stop_vals));
    }

    // Build sparse `base` map containing every referenced parameter
    let mut base_json = Map::new();
    let mut base_lookup: BTreeMap<String, ExtractedVal> = BTreeMap::new();
    for (target_id, props) in base_props.values() {
        for (attr, val) in props {
            let param = format!("{target_id}.{attr}");
            if referenced_params.contains(&param) {
                base_lookup.insert(param.clone(), val.clone());
                base_json.insert(param, val.to_json());
            }
        }
    }

    // Ensure defaults exist in `base` for params only appearing on key layers (e.g. opacity=1, transform=identity)
    for param in &referenced_params {
        if !base_lookup.contains_key(param) {
            let attr = param.rsplit_once('.').map(|(_, a)| a).unwrap_or("");
            let default_val = match attr {
                "transform" => ExtractedVal::Transform(Transform2d::default()),
                "opacity" => ExtractedVal::Scalar(1.0),
                _ => ExtractedVal::Scalar(0.0),
            };
            base_json.insert(param.clone(), default_val.to_json());
            base_lookup.insert(param.clone(), default_val);
        }
    }

    // Build `keys` map, synthesizing a `base` stop at coord=0.0 if a key has only 1 stop
    let mut keys_json = Map::new();
    for (key_name, mut stops) in raw_keys {
        if stops.len() == 1 {
            let mut touched: BTreeSet<String> = BTreeSet::new();
            for (_, _, vals) in &stops {
                touched.extend(vals.keys().cloned());
            }
            let mut synth = BTreeMap::new();
            for p in touched {
                if let Some(bv) = base_lookup.get(&p) {
                    synth.insert(p, bv.clone());
                }
            }
            let synth_coord = if stops[0].1.abs() < 1e-6 { -1.0 } else { 0.0 };
            stops.push(("base".to_string(), synth_coord, synth));
        }
        stops.sort_by(|a, b| a.1.total_cmp(&b.1));

        // Ensure every stop in the key populates all params touched by any stop in that key
        let mut all_key_params: BTreeSet<String> = BTreeSet::new();
        for (_, _, vals) in &stops {
            all_key_params.extend(vals.keys().cloned());
        }

        let stop_arr: Vec<JsonValue> = stops
            .into_iter()
            .map(|(sname, coord, mut vals)| {
                let mut vmap = Map::new();
                for p in &all_key_params {
                    if let Some(v) = vals.remove(p).or_else(|| base_lookup.get(p).cloned()) {
                        vmap.insert(p.clone(), v.to_json());
                    }
                }
                serde_json::json!({
                    "name": sname,
                    "coord": coord,
                    "values": JsonValue::Object(vmap),
                })
            })
            .collect();
        keys_json.insert(key_name, JsonValue::Array(stop_arr));
    }

    strip_editor_metadata(&mut doc.root);
    let mut root_obj = Map::new();
    root_obj.insert("base".to_string(), JsonValue::Object(base_json));
    if !format_map.is_empty() {
        let mut fmap = Map::new();
        for (k, v) in format_map {
            fmap.insert(k, JsonValue::String(v));
        }
        root_obj.insert("format".to_string(), JsonValue::Object(fmap));
    }
    root_obj.insert("keys".to_string(), JsonValue::Object(keys_json));

    Ok((doc.serialize(), JsonValue::Object(root_obj)))
}

// ---------------------------------------------------------------------------
// Static SVG Snapshot Renderer (`gizmo render-svg`)
// ---------------------------------------------------------------------------

/// Apply an evaluated `gizmo_core::Frame` onto an SVG string and return the updated SVG.
pub fn apply_frame_to_svg(
    svg_str: &str,
    frame: &Frame,
    format_templates: &BTreeMap<String, String>,
) -> Result<String, String> {
    let mut doc = parse_svg(svg_str)?;

    // Group formatted updates by element id
    let mut by_id: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (param, val) in frame.iter() {
        let Some((id, attr)) = param.rsplit_once('.') else {
            continue;
        };
        let tpl = format_templates.get(param).map(String::as_str);
        let formatted = format_svg_attr(attr, val, tpl);
        by_id
            .entry(id.to_string())
            .or_default()
            .push((attr.to_string(), formatted));
    }

    fn apply_rec(el: &mut XmlElement, by_id: &BTreeMap<String, Vec<(String, String)>>) {
        if let Some(id) = el.attr("id").map(str::to_string)
            && let Some(updates) = by_id.get(&id)
        {
            let mut style_map = parse_style(el.attr("style"));
            let had_style = !style_map.is_empty();
            for (attr, val) in updates {
                if attr == "text" {
                    el.set_text_content(val.clone());
                } else if had_style && style_map.contains_key(attr) {
                    style_map.insert(attr.clone(), val.clone());
                } else if val.is_empty() && attr == "transform" {
                    el.remove_attr("transform");
                } else {
                    el.set_attr(attr, val.clone());
                }
            }
            if had_style {
                el.set_attr("style", format_style(&style_map));
            }
        }
        for ch in &mut el.children {
            if let XmlNode::Element(c) = ch {
                apply_rec(c, by_id);
            }
        }
    }

    apply_rec(&mut doc.root, &by_id);
    Ok(doc.serialize())
}

#[cfg(test)]
mod tests {
    use gizmo_keyframes::{Keyframes, State};

    use super::*;

    #[test]
    fn inspects_dpc_neuron_svg() {
        let svg = include_str!("../../../web/assets/dpc-neuron.svg");
        let rep = inspect_svg(svg).unwrap();
        assert_eq!(rep.view_box.as_deref(), Some("0 0 220 380"));
        assert_eq!(rep.filters, vec!["dpc-glow"]);
        assert!(rep.duplicate_ids.is_empty());
        assert!(
            rep.elements
                .iter()
                .any(|e| e.id.as_deref() == Some("seg-a-body"))
        );
    }

    #[test]
    fn compiles_multilayer_inkscape_svg_and_renders_snapshot() {
        let src = r#"<svg xmlns="http://www.w3.org/2000/svg"
          xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
          viewBox="0 0 200 200">
          <g inkscape:groupmode="layer" inkscape:label="base" id="l-base">
            <circle id="dot" inkscape:label="dot" cx="100" cy="100" r="20" style="fill:#cccccc;opacity:0.5"/>
          </g>
          <g inkscape:groupmode="layer" inkscape:label="key:active:on=1" id="l-on">
            <circle id="dot-on" inkscape:label="dot" cx="100" cy="100" r="35" style="fill:#26a269;opacity:1.0"/>
          </g>
        </svg>"#;

        let (runtime_svg, kf_json) = compile_multilayer_svg(src).unwrap();
        assert!(!runtime_svg.contains("key:active"));
        assert!(!runtime_svg.contains("inkscape:"));

        let kf = Keyframes::from_json(&kf_json.to_string()).unwrap();
        let mut st = State::new();
        st.set("active", 1.0);
        let frame = kf.eval(&st);
        let rendered = apply_frame_to_svg(&runtime_svg, &frame, &kf.format).unwrap();
        assert!(rendered.contains("r=\"35\""));
        assert!(rendered.contains("rgb(38,162,105)"));
    }
}

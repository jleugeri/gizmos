//! Lightweight zero-dependency SVG XML DOM parser, and the ids an SVG declares.

use std::collections::BTreeSet;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_ids_and_filters() {
        let svg = include_str!("../../../web/assets/dpc-neuron.svg");
        let (ids, dupes, filters, view_box) = collect_svg_ids(svg).unwrap();
        assert_eq!(view_box.as_deref(), Some("0 0 220 380"));
        assert_eq!(filters, vec!["dpc-glow"]);
        assert!(dupes.is_empty());
        assert!(ids.contains("seg-a-body"));
    }
}

//! `gizmo mcp [folder]`: an MCP server (stdio, JSON-RPC 2.0) on a project's instances, with the
//! packages of this `gizmo`. Without a page it builds, edits, inspects, validates and renders
//! instances; `open_studio` serves Studio on the same instances, live: the page shows every change
//! made here, and its edits are what the tools see next.
//!
//! Tools: Studio's own (instances, blocks, validate, render, undo) and every package's
//! ([`gizmo_package::Tool`]) for its block types, each taking `instance` and optionally `at`.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gizmo_package::{Instance, Severity, Tool};
use serde_json::{Value, json};

use crate::packages::{ASSETS_DIR, packages};
use crate::workspace::{Workspace, get_at, set_at};

struct Server {
    ws: Arc<Workspace>,
    tools: Vec<Tool>,
    web: PathBuf,
    studio: Option<u16>,
}

/// Run the MCP server on the instances of `root` until stdin closes.
pub fn run(root: &Path) -> Result<(), String> {
    let mut s = Server {
        ws: Arc::new(Workspace::open(root)?),
        tools: packages().tools(),
        web: crate::studio::web_dir(),
        studio: None,
    };
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(req) => s.request(&req),
            Err(e) => Some(
                json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }),
            ),
        };
        if let Some(r) = resp {
            writeln!(out, "{r}").map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

impl Server {
    fn request(&mut self, req: &Value) -> Option<Value> {
        let id = req.get("id")?.clone();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let result = match method {
            "initialize" => json!({
                "protocolVersion": req.pointer("/params/protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "gizmo", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.list() }),
            "tools/call" => {
                let name = req
                    .pointer("/params/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = req
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or(json!({}));
                match self.call(name, &args) {
                    Ok(r) => r,
                    Err(e) => {
                        json!({ "isError": true, "content": [{ "type": "text", "text": e }] })
                    }
                }
            }
            _ => {
                return Some(
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("no method `{method}`") } }),
                );
            }
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    fn list(&self) -> Vec<Value> {
        let inst = json!({ "type": "string", "description": "The instance (its slug, from list_instances)." });
        let at = json!({ "type": "string", "description": "A JSON Pointer into the instance (`/schematics/schema`)." });
        let mut out = vec![
            tool(
                "list_instances",
                "The project's instances (slug, gizmo, problems), the gizmos this server has (their blocks and views), and Studio's address if it is open.",
                json!({}),
            ),
            tool(
                "new_instance",
                "Create instance `slug` of gizmo `gizmo` (one of list_instances' gizmos): empty, or one of its examples (`example`: its id, from list_instances).",
                json!({
                "slug": { "type": "string" }, "gizmo": { "type": "string" }, "example": { "type": "string" } }),
            ),
            tool(
                "get_instance",
                "An instance's document, or the value at `at`, with its problems.",
                json!({ "instance": inst, "at": at }),
            ),
            tool(
                "set_block",
                "Set the value at `at` (a block, or anything inside one) to `value`; null removes it. One undo step; returns the problems after.",
                json!({
                "instance": inst, "at": at, "value": {} }),
            ),
            tool(
                "add_file",
                "Copy a file from this computer (`path`) into the instance's assets/ (as `name`, default its file name), and point the file block at `at` (a `gizmo/asset@1` block, e.g. `/recording`) to it. One undo step; returns the problems after.",
                json!({
                "instance": inst, "path": { "type": "string", "description": "The file on this computer (absolute)." },
                "name": { "type": "string" }, "at": at }),
            ),
            tool(
                "validate",
                "An instance's problems (errors and warnings, each with where).",
                json!({ "instance": inst }),
            ),
            tool(
                "render_png",
                "A picture of one of the instance's views as the page draws it, with its keys at `values` (`{\"v(x)\": 1.8}`; others at their first keyframe).",
                json!({
                "instance": inst, "view": { "type": "string", "description": "The view slot (default: the first drawn one)." },
                "values": { "type": "object" }, "width": { "type": "integer" } }),
            ),
            tool(
                "undo",
                "Undo the last change to an instance (from here or from the page).",
                json!({ "instance": inst }),
            ),
            tool(
                "redo",
                "Redo the last undone change to an instance.",
                json!({ "instance": inst }),
            ),
            tool(
                "open_studio",
                "Open Gizmo Studio on these instances (a local address for the user's browser); it shows changes made here live, and its edits are saved to the same files.",
                json!({
                "instance": { "type": "string", "description": "The instance to show first." }, "port": { "type": "integer" } }),
            ),
        ];
        for t in &self.tools {
            let mut schema = t.input_schema.clone();
            if !schema.is_object() {
                schema = json!({ "type": "object" });
            }
            schema["type"] = json!("object");
            let props = schema["properties"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let mut all = serde_json::Map::new();
            all.insert("instance".into(), inst.clone());
            all.insert("at".into(), json!({ "type": "string", "description": format!("The {} block (default: the instance's first).", t.block_type) }));
            all.extend(props);
            schema["properties"] = Value::Object(all);
            let mut req: Vec<Value> = schema["required"].as_array().cloned().unwrap_or_default();
            req.insert(0, json!("instance"));
            schema["required"] = json!(req);
            out.push(json!({ "name": t.name, "description": format!("{} (on a `{}` block)", t.description, t.block_type), "inputSchema": schema }));
        }
        out
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let slug = || {
            args.get("instance")
                .and_then(Value::as_str)
                .ok_or("which instance? `instance`")
        };
        match name {
            "list_instances" => {
                let instances: Vec<Value> = self
                    .ws
                    .list()
                    .into_iter()
                    .map(|(slug, gizmo, _)| {
                        let (inst, _) = self.ws.get(&slug).unwrap();
                        json!({ "slug": slug, "gizmo": gizmo, "problems": problems(&inst) })
                    })
                    .collect();
                let gizmos: Vec<Value> = packages()
                    .manifests()
                    .into_iter()
                    .map(|m| {
                        json!({
                            "id": m.id, "version": m.version, "label": m.label, "examples": m.examples,
                            "blocks": m.blocks.iter().map(|b| json!({ "at": b.at, "type": b.ty.to_string(), "label": b.label, "optional": b.optional })).collect::<Vec<_>>(),
                            "views": m.views.iter().map(|v| json!({ "slot": v.slot, "kind": v.kind })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                text(
                    json!({ "root": self.ws.root.display().to_string(), "instances": instances, "gizmos": gizmos, "studio": self.url(None) }),
                )
            }
            "new_instance" => {
                let s = args.get("slug").and_then(Value::as_str).ok_or("`slug`")?;
                let id = args.get("gizmo").and_then(Value::as_str);
                // An id, or `true` for the first.
                let example = match args.get("example") {
                    Some(Value::String(e)) => Some(e.as_str()),
                    Some(Value::Bool(true)) => Some(""),
                    _ => None,
                };
                self.ws.create(s, id, example)?;
                let (inst, _) = self.ws.get(s)?;
                text(json!({ "instance": s, "document": inst.doc, "problems": problems(&inst) }))
            }
            "get_instance" => {
                let (inst, version) = self.ws.get(slug()?)?;
                let at = args.get("at").and_then(Value::as_str).unwrap_or("");
                let value = get_at(&inst.doc, at)
                    .cloned()
                    .ok_or(format!("nothing at `{at}`"))?;
                text(
                    json!({ "at": at, "value": value, "version": version, "assets": inst.assets.keys().collect::<Vec<_>>(), "problems": problems(&inst) }),
                )
            }
            "set_block" => {
                let at = args.get("at").and_then(Value::as_str).ok_or("`at`")?;
                let value = args.get("value").cloned().unwrap_or(Value::Null);
                let s = slug()?;
                let ((), version) = self.ws.change(s, |i| set_at(&mut i.doc, at, value))?;
                text(self.after(s, version, json!({})))
            }
            "add_file" => {
                let path = args.get("path").and_then(Value::as_str).ok_or("`path`")?;
                let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
                let name = match args.get("name").and_then(Value::as_str) {
                    Some(n) => n.to_string(),
                    None => Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or("`name`")?
                        .to_string(),
                };
                if name.is_empty() || name.contains('/') || name.starts_with('.') {
                    return Err(format!("`{name}`: a file name, without folders"));
                }
                let rel = format!("{ASSETS_DIR}/{name}");
                let at = args.get("at").and_then(Value::as_str);
                let s = slug()?;
                let ((), version) = self.ws.change(s, |i| {
                    i.assets.insert(rel.clone(), bytes);
                    match at {
                        Some(at) => set_at(&mut i.doc, at, json!({ "asset": rel })),
                        None => Ok(()),
                    }
                })?;
                text(self.after(s, version, json!({ "asset": rel })))
            }
            "validate" => {
                let (inst, _) = self.ws.get(slug()?)?;
                text(json!({ "problems": problems(&inst) }))
            }
            "undo" | "redo" => {
                let s = slug()?;
                let version = self.ws.step(s, name == "redo")?;
                text(self.after(s, version, json!({})))
            }
            "render_png" => self.render(slug()?, args),
            "open_studio" => {
                if self.studio.is_none() {
                    let port = args.get("port").and_then(Value::as_u64).unwrap_or(4174) as u16;
                    self.studio = Some(crate::studio::spawn_studio(
                        self.web.clone(),
                        port,
                        self.ws.clone(),
                    )?);
                }
                let first = args.get("instance").and_then(Value::as_str);
                text(
                    json!({ "url": self.url(first), "note": "Open it in the browser. Edits there are saved to the instance files and seen here; changes here show there." }),
                )
            }
            _ => {
                let t = self
                    .tools
                    .iter()
                    .find(|t| t.name == name)
                    .cloned()
                    .ok_or(format!("no tool `{name}`"))?;
                self.package_tool(&t, slug()?, args)
            }
        }
    }

    fn url(&self, first: Option<&str>) -> Option<String> {
        self.studio.map(|p| match first {
            Some(s) => format!("http://127.0.0.1:{p}/studio.html?workspace=1&instance={s}"),
            None => format!("http://127.0.0.1:{p}/studio.html?workspace=1"),
        })
    }

    /// A change's summary: `extra`, the version, and the instance's problems now.
    fn after(&self, slug: &str, version: u64, mut extra: Value) -> Value {
        if let Ok((inst, _)) = self.ws.get(slug) {
            extra["problems"] = problems(&inst);
        }
        extra["version"] = json!(version);
        extra
    }

    fn package_tool(&self, t: &Tool, slug: &str, args: &Value) -> Result<Value, String> {
        let (inst, _) = self.ws.get(slug)?;
        let at = match args.get("at").and_then(Value::as_str) {
            Some(a) => a.to_string(),
            None => block_of_type(&inst, &t.block_type).ok_or(format!(
                "`{slug}` has no `{}` block: name one with `at`",
                t.block_type
            ))?,
        };
        let (r, version) = self.ws.change(slug, |i| {
            let mut v = get_at(&i.doc, &at).cloned().unwrap_or(Value::Null);
            let r = (t.run)(&mut v, args)?;
            if r.changed {
                set_at(&mut i.doc, &at, v)?;
            }
            Ok(r)
        })?;
        let summary = if r.changed {
            self.after(slug, version, r.summary)
        } else {
            r.summary
        };
        let mut content = vec![json!({ "type": "text", "text": pretty(&summary) })];
        if let Some(svg) = r.svg {
            let width = args.get("width").and_then(Value::as_u64).unwrap_or(1400) as u32;
            content.insert(0, json!({ "type": "image", "data": base64(&svg_to_png(&svg, width)?), "mimeType": "image/png" }));
        }
        Ok(json!({ "content": content }))
    }

    fn render(&self, slug: &str, args: &Value) -> Result<Value, String> {
        let (inst, _) = self.ws.get(slug)?;
        let pkg = packages().for_instance(&inst).map_err(issues_text)?;
        let resolved = pkg.resolve(&inst).map_err(issues_text)?;
        let views = resolved
            .doc
            .get("views")
            .and_then(Value::as_object)
            .ok_or("this instance has no views")?;
        let (slot, view) = match args.get("view").and_then(Value::as_str) {
            Some(v) => (
                v.to_string(),
                views.get(v).ok_or(format!(
                    "no view `{v}` (there are: {})",
                    views.keys().cloned().collect::<Vec<_>>().join(", ")
                ))?,
            ),
            None => views
                .iter()
                .find(|(_, v)| v.get("svg").is_some())
                .map(|(k, v)| (k.clone(), v))
                .ok_or("no drawn view (one with an svg)")?,
        };
        let svg = view
            .get("svg")
            .and_then(Value::as_str)
            .ok_or(format!("view `{slot}` is not a drawing"))?;
        let empty = json!({});
        let kf = view.get("keyframes").unwrap_or(&empty);
        let at = args.get("values").cloned().unwrap_or(json!({}));
        let frame = gizmo_components::render_frame(svg, kf, &at)?;
        let width = args.get("width").and_then(Value::as_u64).unwrap_or(900) as u32;
        let png = svg_to_png(&frame, width)?;
        let keys: Vec<&String> = kf
            .get("keys")
            .and_then(Value::as_object)
            .map(|m| m.keys().collect())
            .unwrap_or_default();
        Ok(json!({ "content": [
            { "type": "image", "data": base64(&png), "mimeType": "image/png" },
            { "type": "text", "text": pretty(&json!({ "view": slot, "keys": keys })) }
        ] }))
    }
}

/// The first block of type `ty` the instance's gizmo declares.
fn block_of_type(inst: &Instance, ty: &str) -> Option<String> {
    let pkg = packages().for_instance(inst).ok()?;
    pkg.manifest()
        .blocks
        .iter()
        .find(|b| b.ty.to_string() == ty)
        .map(|b| b.at.clone())
}

fn problems(inst: &Instance) -> Value {
    let issues = match packages().for_instance(inst) {
        Ok(p) => p.validate(inst),
        Err(i) => i,
    };
    let list: Vec<Value> = issues
        .iter()
        .map(|i| json!({ "severity": if i.severity == Severity::Error { "error" } else { "warning" }, "at": i.at, "message": i.message }))
        .collect();
    json!(list)
}

fn issues_text(issues: Vec<gizmo_package::Issue>) -> String {
    issues
        .iter()
        .map(|i| format!("{}: {}", i.at, i.message))
        .collect::<Vec<_>>()
        .join("\n")
}

fn tool(name: &str, description: &str, props: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": { "type": "object", "properties": props } })
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn text(v: Value) -> Result<Value, String> {
    Ok(json!({ "content": [{ "type": "text", "text": pretty(&v) }], "structuredContent": v }))
}

const INSTRUCTIONS: &str = "Gizmo instances of one project folder. list_instances first: it names the instances, the gizmos and their blocks. Package tools work on one block of an instance (`instance`, and `at` when it has several of that type). Every change is saved to the instance's files (one undo step) and returns its problems. render_png shows a view; open_studio gives the user a live page on the same instances.";

/// `svg` as a PNG `width` pixels wide, by the first converter found (`rsvg-convert`, `resvg`).
pub fn svg_to_png(svg: &str, width: u32) -> Result<Vec<u8>, String> {
    let dir = std::env::temp_dir().join(format!("gizmo-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (inp, out) = (dir.join("in.svg"), dir.join("out.png"));
    std::fs::write(&inp, svg).map_err(|e| e.to_string())?;
    let w = width.to_string();
    let tries: [(&str, Vec<&str>); 2] = [
        (
            "rsvg-convert",
            vec![
                "-w",
                &w,
                "-b",
                "white",
                "-o",
                out.to_str().unwrap(),
                inp.to_str().unwrap(),
            ],
        ),
        (
            "resvg",
            vec![
                "-w",
                &w,
                "--background",
                "white",
                inp.to_str().unwrap(),
                out.to_str().unwrap(),
            ],
        ),
    ];
    let dirs = ["", "/opt/homebrew/bin/", "/usr/local/bin/", "/usr/bin/"];
    for (bin, a) in tries
        .iter()
        .flat_map(|(b, a)| dirs.iter().map(move |d| (format!("{d}{b}"), a)))
    {
        if let Ok(s) = std::process::Command::new(&bin)
            .args(a)
            .stderr(std::process::Stdio::null())
            .status()
            && s.success()
        {
            return std::fs::read(&out).map_err(|e| e.to_string());
        }
    }
    Err("no SVG → PNG converter: install librsvg (`brew install librsvg`) or resvg".into())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for ch in data.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= ch.len() {
                B64[(n >> shift) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

pub fn unbase64(s: &str) -> Result<Vec<u8>, String> {
    let val: BTreeMap<u8, u32> = B64
        .iter()
        .enumerate()
        .map(|(i, c)| (*c, i as u32))
        .collect();
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for ch in bytes.chunks(4) {
        let mut n = 0u32;
        let mut k = 0u32;
        for &c in ch {
            if c == b'=' {
                break;
            }
            n |= val.get(&c).ok_or("not base64")? << (18 - 6 * k);
            k += 1;
        }
        for i in 0..k.saturating_sub(1) {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with the inspector's example, driven as an agent would.
    #[test]
    fn tools_edit_instances_on_disk() {
        crate::packages::set_packages({
            let mut p = gizmo_package::Packages::new();
            p.add(gizmo_player::package::inspector());
            p
        });
        let d = std::env::temp_dir().join(format!("gizmo-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let caption = Tool::new(
            "caption",
            "gizmo/caption@1",
            "Shout it.",
            json!({}),
            |v, _| {
                *v = json!(v.as_str().unwrap_or("").to_uppercase());
                Ok(gizmo_package::ToolResult::changed(json!({ "ok": true })))
            },
        );
        let mut s = Server {
            ws: Arc::new(Workspace::open(&d).unwrap()),
            tools: vec![caption],
            web: d.clone(),
            studio: None,
        };
        let ok = |r: Result<Value, String>| -> Value {
            let r = r.unwrap();
            assert!(r.get("isError").is_none(), "{r}");
            r
        };
        let gizmo = packages().manifests()[0].id.clone();
        ok(s.call(
            "new_instance",
            &json!({ "slug": "lamp", "gizmo": gizmo, "example": true }),
        ));
        ok(s.call(
            "set_block",
            &json!({ "instance": "lamp", "at": "/caption", "value": "hello" }),
        ));
        let on_disk = std::fs::read_to_string(d.join("instances/lamp/instance.json")).unwrap();
        assert!(on_disk.contains("\"hello\""), "{on_disk}");
        ok(s.call("caption", &json!({ "instance": "lamp", "at": "/caption" })));
        assert_eq!(s.ws.get("lamp").unwrap().0.doc["caption"], "HELLO");
        ok(s.call("undo", &json!({ "instance": "lamp" })));
        ok(s.call("undo", &json!({ "instance": "lamp" })));
        assert_ne!(s.ws.get("lamp").unwrap().0.doc["caption"], "hello");
        ok(s.call("redo", &json!({ "instance": "lamp" })));
        assert_eq!(s.ws.get("lamp").unwrap().0.doc["caption"], "hello");
        let listed = ok(s.call("list_instances", &json!({})));
        assert!(listed.to_string().contains("lamp"));
        assert!(
            s.list()
                .iter()
                .any(|t| t["name"] == "caption" && t["inputSchema"]["required"][0] == "instance")
        );
        // A new instance from the page is a new folder.
        let (inst, _) = s.ws.get("lamp").unwrap();
        s.ws.put("lamp-2", inst).unwrap();
        assert!(d.join("instances/lamp-2/instance.json").is_file());
        assert_eq!(Workspace::open(&d).unwrap().list().len(), 2);
        // A file from this computer goes into the instance's assets, and a block points at it.
        let src = d.join("run.csv");
        std::fs::write(&src, "time,v(x)\n0,0\n1,1\n").unwrap();
        ok(s.call(
            "add_file",
            &json!({ "instance": "lamp", "path": src.to_str().unwrap(), "at": "/recording" }),
        ));
        let (inst, _) = s.ws.get("lamp").unwrap();
        assert_eq!(inst.doc["recording"]["asset"], "assets/run.csv");
        assert!(inst.assets.contains_key("assets/run.csv"));
        assert!(d.join("instances/lamp/assets/run.csv").is_file());
        let bad = s.call(
            "add_file",
            &json!({ "instance": "lamp", "path": src.to_str().unwrap(), "name": "../x" }),
        );
        assert!(
            bad.map_or(true, |r| r.get("isError").is_some()),
            "a name with folders is refused"
        );
        // Changes made on disk are read back in: an edit (one undo step), a removed folder, a new one.
        let doc = d.join("instances/lamp/instance.json");
        let mut on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&doc).unwrap()).unwrap();
        on_disk["caption"] = json!("from disk");
        std::fs::write(&doc, serde_json::to_string(&on_disk).unwrap()).unwrap();
        assert_eq!(s.ws.get("lamp").unwrap().0.doc["caption"], "from disk");
        ok(s.call("undo", &json!({ "instance": "lamp" })));
        assert_eq!(s.ws.get("lamp").unwrap().0.doc["caption"], "hello");
        std::fs::remove_dir_all(d.join("instances/lamp-2")).unwrap();
        std::fs::create_dir_all(d.join("instances/lamp-3")).unwrap();
        std::fs::copy(&doc, d.join("instances/lamp-3/instance.json")).unwrap();
        let slugs: Vec<String> = s.ws.list().into_iter().map(|(s, _, _)| s).collect();
        assert_eq!(slugs, ["lamp", "lamp-3"]);
        // Removing one moves its folder to the Trash (in tests: the project's `.trash/`).
        let (_, to) = s.ws.remove("lamp-3").unwrap();
        assert!(to.join("instance.json").is_file() && !d.join("instances/lamp-3").exists());
        let slugs: Vec<String> = s.ws.list().into_iter().map(|(s, _, _)| s).collect();
        assert_eq!(slugs, ["lamp"]);
        // The page's wait notices too.
        let v = s.ws.version();
        on_disk["caption"] = json!("again");
        std::fs::write(&doc, serde_json::to_string(&on_disk).unwrap()).unwrap();
        assert!(s.ws.wait(v, std::time::Duration::from_secs(3)) > v);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn base64_round_trips() {
        for s in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 7, 128, 9]] {
            assert_eq!(super::unbase64(&super::base64(s)).unwrap(), s);
        }
        assert_eq!(super::base64(b"ab"), "YWI=");
    }
}

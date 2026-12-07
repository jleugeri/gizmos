//! Zero-dependency localhost HTTP/1.1 server for `gizmo editor`, backed directly by the same
//! Rust SVG compiler, `gizmo-core::Keyframes` evaluator, validator, WASM dev builder, and ZIP bundler as the CLI.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::thread;

use gizmo_keyframes::Keyframes;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::eval::{evaluate_to_json, state_from_json};
use crate::project::{
    EMBEDDED_GIZMO_CSS, EMBEDDED_GIZMO_HOST_JS, GizmoManifest, build_dev_wasm, bundle_project,
    find_wasm_js_in_dir, render_embed_html, render_preview_html,
};
use crate::svg_xml::{compile_multilayer_svg, inspect_svg};
use crate::validate::{validate_project_dir, validate_svg_keyframes_pair};
use crate::zip::ZipWriter;

const EMBEDDED_EDITOR_HTML: &str = include_str!("../../../web/editor.html");

pub fn run_editor_server(root: PathBuf, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener =
        TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;
    println!("Gizmo editor running at http://{addr}/");
    println!("Workspace: {}", root.display());
    println!("Press Ctrl+C to stop.");

    let root = Arc::new(root);
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let root_clone = Arc::clone(&root);
        thread::spawn(move || {
            let _ = handle_connection(stream, &root_clone);
        });
    }
    Ok(())
}

struct HttpRequest {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn read_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>, String> {
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(None);
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(None);
    }
    let method = parts[0].to_string();
    let (raw_path, raw_query) = parts[1].split_once('?').unwrap_or((parts[1], ""));
    let path = percent_decode(raw_path);
    let query = parse_query(raw_query);

    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|e| e.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
    }

    if content_len > 25 * 1024 * 1024 {
        return Err("Request body too large".to_string());
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    }

    Ok(Some(HttpRequest {
        method,
        path,
        query,
        body,
    }))
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> Result<(), String> {
    let mut hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        hdr.push_str(&format!("{k}: {v}\r\n"));
    }
    hdr.push_str("\r\n");
    stream
        .write_all(hdr.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.write_all(body).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

fn send_json(stream: &mut TcpStream, status: u16, val: &JsonValue) -> Result<(), String> {
    let reason = if status == 200 { "OK" } else { "Bad Request" };
    let bytes = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
    write_response(
        stream,
        status,
        reason,
        "application/json; charset=utf-8",
        &bytes,
        &[],
    )
}

fn send_error(stream: &mut TcpStream, status: u16, msg: &str) -> Result<(), String> {
    send_json(stream, status, &serde_json::json!({ "error": msg }))
}

/// Resolve a project ID (`"."` or relative subpath like `"my-demo"`) safely inside `root`.
fn resolve_project_dir(root: &Path, project_id: Option<&str>) -> Result<(String, PathBuf), String> {
    let id = project_id.unwrap_or(".").trim();
    if id.is_empty() || id == "." {
        return Ok((".".to_string(), root.to_path_buf()));
    }
    let rel = Path::new(id);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err(format!("Invalid project path `{id}`")),
        }
    }
    Ok((id.to_string(), root.join(rel)))
}

#[derive(Clone, Debug, Serialize)]
struct DiscoveredProject {
    id: String,
    name: String,
    slug: String,
    has_cargo: bool,
    wasm_built: bool,
}

/// Discover `gizmo.json` projects in `root` or its subfolders (skipping build/VCS folders).
fn discover_projects(root: &Path) -> Vec<DiscoveredProject> {
    let mut found = Vec::new();
    let skip_dirs = [
        ".git",
        "target",
        "node_modules",
        "dist",
        "pkg",
        ".gizmo-preview-pkg",
        ".cargo",
    ];

    fn walk(
        base: &Path,
        cur: &Path,
        depth: usize,
        skip_dirs: &[&str],
        out: &mut Vec<DiscoveredProject>,
    ) {
        let manifest_path = cur.join("gizmo.json");
        if manifest_path.is_file()
            && let Ok(txt) = std::fs::read_to_string(&manifest_path)
            && let Ok(m) = serde_json::from_str::<GizmoManifest>(&txt)
        {
            let id = cur
                .strip_prefix(base)
                .ok()
                .and_then(|p| p.to_str())
                .map(|s| if s.is_empty() { "." } else { s })
                .unwrap_or(".")
                .replace('\\', "/");
            let has_cargo = cur.join("Cargo.toml").is_file();
            let wasm_built = find_wasm_js_in_dir(&cur.join(".gizmo-preview-pkg")).is_some();
            out.push(DiscoveredProject {
                id,
                name: m.name,
                slug: m.slug,
                has_cargo,
                wasm_built,
            });
            // Don't descend inside a gizmo project's own subdirectories
            return;
        }
        if depth >= 3 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(cur) else {
            return;
        };
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            let fname = sub.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if fname.starts_with('.') || skip_dirs.contains(&fname) {
                continue;
            }
            walk(base, &sub, depth + 1, skip_dirs, out);
        }
    }

    walk(root, root, 0, &skip_dirs, &mut found);
    found
}

fn project_url_prefix(project_id: &str) -> String {
    if project_id == "." || project_id.is_empty() {
        "/project-files".to_string()
    } else {
        format!("/project-files/{project_id}")
    }
}

#[derive(Deserialize)]
struct InspectReq {
    svg: String,
}

#[derive(Deserialize)]
struct EvalReq {
    keyframes: JsonValue,
    #[serde(default)]
    state: BTreeMap<String, JsonValue>,
}

#[derive(Deserialize)]
struct ValidateReq {
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    view: String,
    #[serde(default)]
    svg: Option<String>,
    #[serde(default)]
    keyframes: Option<JsonValue>,
}

#[derive(Deserialize)]
struct SaveReq {
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    scenario: Option<String>,
    view: String,
    svg: String,
    keyframes: JsonValue,
    #[serde(default)]
    manifest: Option<GizmoManifest>,
}

#[derive(Deserialize)]
struct EmbedReq {
    manifest: GizmoManifest,
    #[serde(default)]
    base_url: String,
}

#[derive(Deserialize)]
struct BundleReq {
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    include_wasm: bool,
    #[serde(default)]
    manifest: Option<GizmoManifest>,
    #[serde(default)]
    view_svg: Option<String>,
    #[serde(default)]
    view_keyframes: Option<JsonValue>,
}

#[derive(Deserialize)]
struct BuildWasmReq {
    #[serde(default)]
    project: Option<String>,
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> Result<(), String> {
    let Some(req) = read_request(&mut stream)? else {
        return Ok(());
    };

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/editor.html") => write_response(
            &mut stream,
            200,
            "OK",
            "text/html; charset=utf-8",
            EMBEDDED_EDITOR_HTML.as_bytes(),
            &[],
        ),
        ("GET", "/gizmo.css") => write_response(
            &mut stream,
            200,
            "OK",
            "text/css; charset=utf-8",
            EMBEDDED_GIZMO_CSS.as_bytes(),
            &[],
        ),
        ("GET", "/gizmo-host.js") => write_response(
            &mut stream,
            200,
            "OK",
            "application/javascript; charset=utf-8",
            EMBEDDED_GIZMO_HOST_JS.as_bytes(),
            &[],
        ),
        ("GET", "/api/project") => {
            let requested = req.query.get("project").map(String::as_str);
            let scenario = req.query.get("scenario").map(String::as_str);
            let payload = load_project_state(root, requested, scenario);
            send_json(&mut stream, 200, &payload)
        }
        ("GET", "/preview") | ("GET", "/preview/index.html") => {
            let requested = req.query.get("project").map(String::as_str);
            let scenario = req.query.get("scenario").map(String::as_str);
            match render_live_preview_page(root, requested, scenario) {
                Ok(html) => write_response(
                    &mut stream,
                    200,
                    "OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                    &[],
                ),
                Err(e) => write_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "text/html; charset=utf-8",
                    format!("<pre style='font-family:monospace;padding:16px;color:#b91c1c'>{e}</pre>")
                        .as_bytes(),
                    &[],
                ),
            }
        }
        ("POST", "/api/build-wasm") => {
            let body: BuildWasmReq = serde_json::from_slice(&req.body)
                .unwrap_or(BuildWasmReq { project: None });
            let (proj_id, proj_dir) = match resolve_project_dir(root, body.project.as_deref()) {
                Ok(v) => v,
                Err(e) => return send_error(&mut stream, 400, &e),
            };
            match build_dev_wasm(&proj_dir) {
                Ok((js_name, elapsed_ms)) => {
                    let prefix = project_url_prefix(&proj_id);
                    send_json(
                        &mut stream,
                        200,
                        &serde_json::json!({
                            "ok": true,
                            "wasm_js": format!("{prefix}/.gizmo-preview-pkg/{js_name}"),
                            "elapsed_ms": elapsed_ms,
                        }),
                    )
                }
                Err(e) => send_error(&mut stream, 400, &e),
            }
        }
        ("POST", "/api/inspect") => {
            let body: InspectReq = match serde_json::from_slice(&req.body) {
                Ok(b) => b,
                Err(e) => return send_error(&mut stream, 400, &format!("Invalid JSON: {e}")),
            };
            match inspect_svg(&body.svg) {
                Ok(rep) => send_json(&mut stream, 200, &serde_json::to_value(rep).unwrap()),
                Err(e) => send_error(&mut stream, 400, &e),
            }
        }
        ("POST", "/api/compile-svg") => {
            let body: InspectReq = match serde_json::from_slice(&req.body) {
                Ok(b) => b,
                Err(e) => return send_error(&mut stream, 400, &format!("Invalid JSON: {e}")),
            };
            match compile_multilayer_svg(&body.svg) {
                Ok((svg, kf)) => send_json(
                    &mut stream,
                    200,
                    &serde_json::json!({ "svg": svg, "keyframes": kf }),
                ),
                Err(e) => send_error(&mut stream, 400, &e),
            }
        }
        ("POST", "/api/eval") => {
            let body: EvalReq = match serde_json::from_slice(&req.body) {
                Ok(b) => b,
                Err(e) => return send_error(&mut stream, 400, &format!("Invalid JSON: {e}")),
            };
            let kf_str = serde_json::to_string(&body.keyframes).unwrap_or_default();
            let kf = match Keyframes::from_json(&kf_str) {
                Ok(k) => k,
                Err(e) => return send_error(&mut stream, 400, &e),
            };
            let st = match state_from_json(&body.state) {
                Ok(s) => s,
                Err(e) => return send_error(&mut stream, 400, &e),
            };
            let (_frame, out) = evaluate_to_json(&kf, &st);
            send_json(&mut stream, 200, &out)
        }
        ("POST", "/api/validate") => {
            let body: ValidateReq = serde_json::from_slice(&req.body).unwrap_or(ValidateReq {
                project: None,
                view: "main".into(),
                svg: None,
                keyframes: None,
            });
            let rep = if let (Some(svg), Some(kf)) = (body.svg, body.keyframes) {
                let vname = if body.view.is_empty() {
                    "main"
                } else {
                    &body.view
                };
                validate_svg_keyframes_pair(vname, &svg, &kf.to_string())
            } else {
                let (_, proj_dir) = resolve_project_dir(root, body.project.as_deref())
                    .unwrap_or_else(|_| (".".into(), root.to_path_buf()));
                validate_project_dir(&proj_dir, false)
            };
            send_json(&mut stream, 200, &serde_json::to_value(rep).unwrap())
        }
        ("POST", "/api/embed") => {
            let body: EmbedReq = match serde_json::from_slice(&req.body) {
                Ok(b) => b,
                Err(e) => return send_error(&mut stream, 400, &format!("Invalid JSON: {e}")),
            };
            let html = render_embed_html(&body.manifest, &body.base_url);
            send_json(&mut stream, 200, &serde_json::json!({ "html": html }))
        }
        ("POST", "/api/save") => {
            let body: SaveReq = match serde_json::from_slice(&req.body) {
                Ok(b) => b,
                Err(e) => return send_error(&mut stream, 400, &format!("Invalid JSON: {e}")),
            };
            let (_, proj_dir) = match resolve_project_dir(root, body.project.as_deref()) {
                Ok(v) => v,
                Err(e) => return send_error(&mut stream, 400, &e),
            };
            match save_project_view(&proj_dir, &body) {
                Ok(paths) => send_json(&mut stream, 200, &serde_json::json!({ "saved": paths })),
                Err(e) => send_error(&mut stream, 400, &e),
            }
        }
        ("POST", "/api/bundle.zip") => {
            let body: BundleReq = serde_json::from_slice(&req.body).unwrap_or(BundleReq {
                project: None,
                base_url: String::new(),
                include_wasm: false,
                manifest: None,
                view_svg: None,
                view_keyframes: None,
            });
            let (_, proj_dir) = match resolve_project_dir(root, body.project.as_deref()) {
                Ok(v) => v,
                Err(e) => return send_error(&mut stream, 400, &e),
            };
            let result = if proj_dir.join("gizmo.json").exists() {
                bundle_project(&proj_dir, None, None, &body.base_url, !body.include_wasm)
            } else {
                bundle_adhoc_zip(&body)
            };
            match result {
                Ok(zip_bytes) => {
                    let slug = body
                        .manifest
                        .as_ref()
                        .map(|m| m.slug.as_str())
                        .unwrap_or("gizmo-bundle");
                    let disp = format!("attachment; filename=\"{slug}.zip\"");
                    write_response(
                        &mut stream,
                        200,
                        "OK",
                        "application/zip",
                        &zip_bytes,
                        &[("Content-Disposition", &disp)],
                    )
                }
                Err(e) => send_error(&mut stream, 400, &e),
            }
        }
        ("GET", p) if p.starts_with("/project-files/") => {
            let rel = p.trim_start_matches("/project-files/");
            let rel_path = Path::new(rel);
            if rel_path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return send_error(&mut stream, 400, "Invalid path");
            }
            let file_path = root.join(rel_path);
            match std::fs::read(&file_path) {
                Ok(bytes) => {
                    let mime = mime_for_path(&file_path);
                    write_response(&mut stream, 200, "OK", mime, &bytes, &[])
                }
                Err(_) => send_error(&mut stream, 404, "Not found"),
            }
        }
        ("GET", p) if p.starts_with("/assets/") || p.starts_with("/pkg/") => {
            let rel = p.trim_start_matches('/');
            let rel_path = Path::new(rel);
            if rel_path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return send_error(&mut stream, 400, "Invalid path");
            }
            let file_path = root.join(rel_path);
            match std::fs::read(&file_path) {
                Ok(bytes) => {
                    let mime = mime_for_path(&file_path);
                    write_response(&mut stream, 200, "OK", mime, &bytes, &[])
                }
                Err(_) => send_error(&mut stream, 404, "Not found"),
            }
        }
        _ => send_error(&mut stream, 404, "Not found"),
    }
}

fn render_live_preview_page(
    root: &Path,
    requested_project: Option<&str>,
    requested_scenario: Option<&str>,
) -> Result<String, String> {
    let projects = discover_projects(root);
    let active_id = if let Some(req) = requested_project {
        req.to_string()
    } else if let Some(first) = projects.first() {
        first.id.clone()
    } else {
        ".".to_string()
    };

    let (proj_id, proj_dir) = resolve_project_dir(root, Some(&active_id))?;
    let manifest_path = proj_dir.join("gizmo.json");
    let manifest_str = std::fs::read_to_string(&manifest_path)
        .map_err(|_| format!("No `gizmo.json` found in `{}`.", proj_dir.display()))?;
    let raw_manifest: GizmoManifest = serde_json::from_str(&manifest_str)
        .map_err(|e| format!("Invalid gizmo.json: {e}"))?;
    let (_, manifest) = raw_manifest.resolve_scenario(requested_scenario);

    let prefix = project_url_prefix(&proj_id);
    let wasm_js = find_wasm_js_in_dir(&proj_dir.join(".gizmo-preview-pkg"))
        .map(|f| format!("{prefix}/.gizmo-preview-pkg/{f}"))
        .or_else(|| {
            find_wasm_js_in_dir(&proj_dir.join("pkg")).map(|f| format!("{prefix}/pkg/{f}"))
        });

    if wasm_js.is_none() {
        return Ok(format!(
            r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><style>
body {{ font-family: system-ui, sans-serif; color: #334155; padding: 2rem; text-align: center; background: #f8fafc; }}
.box {{ max-width: 440px; margin: 3rem auto; background: #fff; border: 1px solid #e2e8f0; border-radius: 10px; padding: 1.5rem; }}
code {{ background: #f1f5f9; padding: 2px 5px; border-radius: 4px; font-size: 12px; }}
</style></head><body><div class="box">
<h3 style="margin-top:0">WASM preview not built yet</h3>
<p style="font-size:13px">Click <strong>Build &amp; Run WASM</strong> above to compile <code>{}</code> with <code>wasm-pack</code> and run the live Rust simulation here.</p>
</div></body></html>"#,
            manifest.slug
        ));
    }

    Ok(render_preview_html(
        &manifest,
        wasm_js.as_deref(),
        &prefix,
        "/gizmo.css",
        "/gizmo-host.js",
    ))
}

fn load_project_state(
    root: &Path,
    requested_project: Option<&str>,
    requested_scenario: Option<&str>,
) -> JsonValue {
    let projects = discover_projects(root);

    if !projects.is_empty() {
        let active_id = requested_project
            .filter(|id| projects.iter().any(|p| p.id == *id))
            .unwrap_or(&projects[0].id)
            .to_string();
        let (_, proj_dir) = resolve_project_dir(root, Some(&active_id))
            .unwrap_or_else(|_| (".".into(), root.to_path_buf()));
        let has_cargo = proj_dir.join("Cargo.toml").is_file();
        let prefix = project_url_prefix(&active_id);
        let wasm_js = find_wasm_js_in_dir(&proj_dir.join(".gizmo-preview-pkg"))
            .map(|f| format!("{prefix}/.gizmo-preview-pkg/{f}"))
            .or_else(|| {
                find_wasm_js_in_dir(&proj_dir.join("pkg")).map(|f| format!("{prefix}/pkg/{f}"))
            });

        if let Ok(s) = std::fs::read_to_string(proj_dir.join("gizmo.json"))
            && let Ok(raw_manifest) = serde_json::from_str::<GizmoManifest>(&s)
        {
            let scenarios: Vec<JsonValue> = raw_manifest
                .scenarios
                .iter()
                .map(|(id, sc)| {
                    serde_json::json!({
                        "id": id,
                        "name": if sc.name.is_empty() { id.as_str() } else { sc.name.as_str() },
                    })
                })
                .collect();
            let (active_scenario, manifest) = raw_manifest.resolve_scenario(requested_scenario);

            let mut loaded_views = serde_json::Map::new();
            for (vname, v) in &manifest.views {
                let svg = v
                    .svg
                    .as_ref()
                    .and_then(|rel| std::fs::read_to_string(proj_dir.join(rel)).ok());
                let kf = v
                    .keyframes
                    .as_ref()
                    .and_then(|rel| std::fs::read_to_string(proj_dir.join(rel)).ok())
                    .and_then(|txt| serde_json::from_str::<JsonValue>(&txt).ok());
                loaded_views.insert(
                    vname.clone(),
                    serde_json::json!({
                        "svg": svg,
                        "keyframes": kf,
                    }),
                );
            }
            return serde_json::json!({
                "has_project": true,
                "has_cargo": has_cargo,
                "root": root.display().to_string(),
                "projects": projects,
                "active_project": active_id,
                "scenarios": scenarios,
                "active_scenario": active_scenario,
                "wasm_js": wasm_js,
                "manifest": manifest,
                "views_data": JsonValue::Object(loaded_views),
            });
        }
    }

    // Fallback when no gizmo.json exists in root or subfolders:
    // scan ONLY `./assets` in the target folder (never pull in unrelated repo subdirectories).
    let mut presets = Vec::new();
    let candidate = root.join("assets");
    if let Ok(entries) = std::fs::read_dir(&candidate) {
        let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
        files.sort();
        for p in files {
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if fname.ends_with(".svg") && !fname.ends_with(".src.svg") {
                let stem = fname.trim_end_matches(".svg");
                let kf_p = candidate.join(format!("{stem}.keyframes.json"));
                let svg_txt = std::fs::read_to_string(&p).ok();
                let kf_val = std::fs::read_to_string(&kf_p)
                    .ok()
                    .and_then(|t| serde_json::from_str::<JsonValue>(&t).ok());
                if let Some(svg) = svg_txt {
                    presets.push(serde_json::json!({
                        "name": stem,
                        "svg": svg,
                        "keyframes": kf_val.unwrap_or_else(|| serde_json::json!({"base":{},"keys":{}})),
                    }));
                }
            }
        }
    }

    serde_json::json!({
        "has_project": false,
        "has_cargo": root.join("Cargo.toml").is_file(),
        "root": root.display().to_string(),
        "projects": [],
        "active_project": null,
        "wasm_js": null,
        "presets": presets,
    })
}

fn save_project_view(proj_dir: &Path, req: &SaveReq) -> Result<Vec<String>, String> {
    let mut saved = Vec::new();
    let manifest_path = proj_dir.join("gizmo.json");
    let existing: Option<GizmoManifest> = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    let effective_manifest = if let Some(incoming) = &req.manifest {
        if let Some(sc_id) = &req.scenario
            && let Some(mut parent) = existing.clone()
            && let Some(sc) = parent.scenarios.get_mut(sc_id)
        {
            sc.caption = incoming.caption.clone();
            sc.controls = incoming.controls.clone();
            sc.actions = incoming.actions.clone();
            std::fs::write(
                &manifest_path,
                serde_json::to_string_pretty(&parent).unwrap() + "\n",
            )
            .map_err(|e| format!("Write gizmo.json: {e}"))?;
            saved.push("gizmo.json".to_string());
            Some(parent.resolve_scenario(Some(sc_id)).1)
        } else {
            std::fs::write(
                &manifest_path,
                serde_json::to_string_pretty(incoming).unwrap() + "\n",
            )
            .map_err(|e| format!("Write gizmo.json: {e}"))?;
            saved.push("gizmo.json".to_string());
            Some(incoming.clone())
        }
    } else {
        existing.map(|m| m.resolve_scenario(req.scenario.as_deref()).1)
    };

    let (svg_rel, kf_rel) = if let Some(m) = effective_manifest
        && let Some(v) = m.views.get(&req.view)
    {
        (
            v.svg
                .clone()
                .unwrap_or_else(|| format!("assets/{}.svg", req.view)),
            v.keyframes
                .clone()
                .unwrap_or_else(|| format!("assets/{}.keyframes.json", req.view)),
        )
    } else {
        (
            format!("assets/{}.svg", req.view),
            format!("assets/{}.keyframes.json", req.view),
        )
    };

    let svg_dest = proj_dir.join(&svg_rel);
    if let Some(p) = svg_dest.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    std::fs::write(&svg_dest, &req.svg).map_err(|e| e.to_string())?;
    saved.push(svg_rel);

    let kf_dest = proj_dir.join(&kf_rel);
    std::fs::write(
        &kf_dest,
        serde_json::to_string_pretty(&req.keyframes).unwrap() + "\n",
    )
    .map_err(|e| e.to_string())?;
    saved.push(kf_rel);

    Ok(saved)
}

fn bundle_adhoc_zip(req: &BundleReq) -> Result<Vec<u8>, String> {
    let slug = req
        .manifest
        .as_ref()
        .map(|m| m.slug.clone())
        .unwrap_or_else(|| "gizmo".to_string());
    let mut zip = ZipWriter::new();
    zip.add_file(&format!("{slug}/gizmo.css"), EMBEDDED_GIZMO_CSS.as_bytes())?;
    zip.add_file(
        &format!("{slug}/gizmo-host.js"),
        EMBEDDED_GIZMO_HOST_JS.as_bytes(),
    )?;
    if let Some(svg) = &req.view_svg {
        zip.add_file(&format!("{slug}/assets/{slug}.svg"), svg.as_bytes())?;
    }
    if let Some(kf) = &req.view_keyframes {
        let s = serde_json::to_string_pretty(kf).unwrap() + "\n";
        zip.add_file(&format!("{slug}/assets/{slug}.keyframes.json"), s.as_bytes())?;
    }
    if let Some(m) = &req.manifest {
        let embed = render_embed_html(m, &req.base_url);
        zip.add_file(&format!("{slug}/embed.html"), embed.as_bytes())?;
        let m_str = serde_json::to_string_pretty(m).unwrap() + "\n";
        zip.add_file(&format!("{slug}/gizmo.json"), m_str.as_bytes())?;
    }
    zip.finish()
}

fn mime_for_path(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "wasm" => "application/wasm",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

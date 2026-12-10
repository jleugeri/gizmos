//! `gizmo studio`: Gizmo Studio served locally (`studio.html` and its files: the built `web/` of
//! the Studio this `gizmo` belongs to, see [`crate::run_studio`], or `--web <dir>`). Studio itself
//! runs in the browser: it has the packages compiled into its module and opens others by URL,
//! upload or `.tar`.

use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use gizmo_package::Instance;
use serde_json::{Value, json};

use crate::workspace::Workspace;

use crate::dev::{redirect, serve_safe_file, write_http};

static WEB_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Serve `dir` with `gizmo studio` unless `--web` says otherwise (before anything reads it).
pub fn set_web_dir(dir: PathBuf) {
    let _ = WEB_DIR.set(dir);
}

/// What `gizmo studio` serves: the Studio's built `web/` ([`set_web_dir`]); without one, gizmos'
/// own `web/` (the checkout this `gizmo` was built from), which has Studio's page but no packages
/// module.
pub fn web_dir() -> PathBuf {
    WEB_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web")))
}

/// Serve Studio on `port` until stopped; with `ws`, its instances too (`/api/workspace`).
pub fn run_studio_server(
    web: PathBuf,
    port: u16,
    ws: Option<Arc<Workspace>>,
) -> Result<(), String> {
    let listener = bind(&web, port)?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    match &ws {
        Some(w) => println!(
            "Gizmo Studio at http://{addr}/studio.html?workspace=1, on the instances in {}",
            w.root.display()
        ),
        None => println!(
            "Gizmo Studio at http://{addr}/studio.html (files from {})",
            web.display()
        ),
    }
    println!("Press Ctrl+C to stop.");
    serve(listener, web, ws);
    Ok(())
}

/// Serve Studio with `ws` from a thread (`gizmo mcp`'s `open_studio`); returns the port (the
/// next free one from `port`).
pub fn spawn_studio(web: PathBuf, port: u16, ws: Arc<Workspace>) -> Result<u16, String> {
    let listener = (port..port.saturating_add(20))
        .find_map(|p| bind(&web, p).ok())
        .ok_or_else(|| format!("no free port from {port}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    thread::spawn(move || serve(listener, web, Some(ws)));
    Ok(port)
}

fn bind(web: &Path, port: u16) -> Result<TcpListener, String> {
    if !web.join("studio.html").is_file() {
        return Err(format!(
            "{} has no studio.html: build the Studio first, or pass --web <dir>",
            web.display()
        ));
    }
    let addr = format!("127.0.0.1:{port}");
    TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))
}

fn serve(listener: TcpListener, web: PathBuf, ws: Option<Arc<Workspace>>) {
    for stream in listener.incoming().flatten() {
        let (web, ws) = (web.clone(), ws.clone());
        thread::spawn(move || {
            let _ = handle(stream, &web, ws.as_deref());
        });
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> Result<Option<Request>, String> {
    let mut r = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        r.read_line(&mut h).map_err(|e| e.to_string())?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).map_err(|e| e.to_string())?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Some(Request {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        body,
    }))
}

fn send_json(stream: &mut TcpStream, status: u16, v: &Value) -> Result<(), String> {
    let reason = if status == 200 { "OK" } else { "Error" };
    write_http(
        stream,
        status,
        reason,
        "application/json",
        v.to_string().as_bytes(),
    )
}

fn handle(mut stream: TcpStream, web: &Path, ws: Option<&Workspace>) -> Result<(), String> {
    let Some(req) = read_request(&stream)? else {
        return Ok(());
    };
    if let Some(api) = req.path.strip_prefix("/api/workspace") {
        let Some(ws) = ws else {
            return write_http(&mut stream, 404, "Not Found", "text/plain", b"no workspace");
        };
        let out = workspace_api(ws, &req.method, api, &req.query, &req.body);
        return match out {
            Ok(v) => send_json(&mut stream, 200, &v),
            Err(e) => send_json(&mut stream, 400, &json!({ "error": e })),
        };
    }
    match req.path.as_str() {
        "/" => redirect(&mut stream, "/studio.html"),
        p if p.ends_with('/') => {
            serve_safe_file(&mut stream, web, &format!("{}index.html", &p[1..]))
        }
        p if p.starts_with('/') => serve_safe_file(&mut stream, web, &p[1..]),
        _ => write_http(
            &mut stream,
            400,
            "Bad Request",
            "text/plain",
            b"Bad Request",
        ),
    }
}

fn query_param<'a>(q: &'a str, key: &str) -> Option<&'a str> {
    q.split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
}

/// `GET ""`: every instance (`{version, instances: [{slug, version, doc, assets}]}`, assets in
/// base64); `GET /wait?since=N`: the version once it passes N (or after 25 s);
/// `PUT /instance?slug=s` (`{doc, assets}`): the page's change to an instance (a new one is
/// created); returns its version. `DELETE /instance?slug=s`: its folder goes to the Trash.
fn workspace_api(
    ws: &Workspace,
    method: &str,
    api: &str,
    query: &str,
    body: &[u8],
) -> Result<Value, String> {
    match (method, api) {
        ("GET", "" | "/") => {
            let instances: Vec<Value> = ws
                .list()
                .into_iter()
                .filter_map(|(slug, _, _)| {
                    let (inst, version) = ws.get(&slug).ok()?;
                    let assets: serde_json::Map<String, Value> =
                        inst.assets.iter().map(|(k, v)| (k.clone(), json!(crate::mcp::base64(v)))).collect();
                    Some(json!({ "slug": slug, "version": version, "doc": inst.doc, "assets": assets }))
                })
                .collect();
            Ok(
                json!({ "version": ws.version(), "root": ws.root.display().to_string(), "instances": instances }),
            )
        }
        ("GET", "/wait") => {
            let since = query_param(query, "since")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            Ok(json!({ "version": ws.wait(since, Duration::from_secs(25)) }))
        }
        ("PUT" | "POST", "/instance") => {
            let slug = query_param(query, "slug").ok_or("which instance? ?slug=")?;
            crate::packages::validate_slug(slug)?;
            let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            let mut inst = Instance::from_doc(v.get("doc").cloned().ok_or("no doc")?);
            for (k, b) in v
                .get("assets")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                inst.assets
                    .insert(k.clone(), crate::mcp::unbase64(b.as_str().unwrap_or(""))?);
            }
            let version = ws.put(slug, inst)?;
            Ok(json!({ "version": version }))
        }
        ("DELETE", "/instance") => {
            let slug = query_param(query, "slug").ok_or("which instance? ?slug=")?;
            let (version, to) = ws.remove(slug)?;
            Ok(json!({ "version": version, "trash": to.display().to_string() }))
        }
        _ => Err(format!("no {method} /api/workspace{api}")),
    }
}

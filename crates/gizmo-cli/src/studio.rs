//! `gizmo studio`: Gizmo Studio (the same `web/` files as the hosted one) served next to a project
//! folder. Studio opens the project's `instances/` (with the project's engine, rebuilt in dev mode
//! when its sources change), saves back into it, and follows changes made on disk — so an agent
//! editing the files and a person editing in Studio see each other's work.
//!
//! API (everything else is a static file from the web folder):
//! - `GET /api/project`      `{ name, path, token, engine_crate }`; `token` changes with the files
//! - `GET /api/project.tar`  the project's instances (+ `engines/<id>/pkg/` for its own engine)
//! - `PUT /api/project.tar`  a Studio session archive; its `instances/` are written to the project
//! - `GET /api/plugins`      the installed plugins (`Registry::describe`)
//! - `GET /studio/plugins/<id>/<file>`  a plugin's Studio UI files (modules, demo data; embedded
//!   in its crate)
//! - `POST /api/call/<plugin>/<op>`  run a plugin operation natively. Body: the JSON args, a
//!   newline, then the raw payload. Reply: `{ "ok": value }` or `{ "error": message }`. The hosted
//!   Studio runs the same registry as WASM.
//! - `POST /api/generate/<editor>`  run an instance editor (body: `{ "roles": … }`, a newline, the
//!   source); reply `{ "ok": { "files": { path: text } } }`
//!
//! Generated files (`gizmo.json` `sources`) are kept up to date on disk: when the instance files
//! change, the server regenerates them before Studio reads the project, and after Studio saves.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use gizmo_plugin::Registry;

use crate::sources::{plugins, sync_project};

use crate::dev::{content_type, redirect, serve_safe_file, write_http};
use crate::project::{EntryOptions, build_dev_wasm, instance_dirs, project_entries, read_manifest};

/// Default web folder: this repository's `web/`, where the hosted Studio comes from.
pub const DEFAULT_WEB_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web");

#[derive(Default)]
struct BuildState {
    /// Source stamp of the last engine build, and its outcome.
    last: Option<(u64, Result<(), String>)>,
}

struct Ctx {
    project: PathBuf,
    web: PathBuf,
    build: Mutex<BuildState>,
    /// Stamp of `instances/` when generated files were last brought up to date.
    synced: Mutex<Option<u64>>,
}

pub fn run_studio_server(project: PathBuf, web: PathBuf, port: u16) -> Result<(), String> {
    if !web.join("studio.html").is_file() {
        return Err(format!(
            "No studio.html in `{}` (pass --web <gizmos/web>)",
            web.display()
        ));
    }
    std::fs::create_dir_all(project.join("instances")).map_err(|e| e.to_string())?;
    let project = project.canonicalize().map_err(|e| e.to_string())?;
    let web = web.canonicalize().map_err(|e| e.to_string())?;
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;
    println!("Gizmo Studio for {} at http://{addr}/", project.display());
    println!("Serving Studio from {}", web.display());
    let ctx = Arc::new(Ctx {
        project,
        web,
        build: Mutex::new(BuildState::default()),
        synced: Mutex::new(None),
    });
    for stream in listener.incoming().flatten() {
        let ctx = Arc::clone(&ctx);
        thread::spawn(move || {
            if let Err(e) = handle(stream, &ctx) {
                eprintln!("studio: {e}");
            }
        });
    }
    Ok(())
}

/// Changes whenever a file under `instances/`, `src/` or `Cargo.toml` changes.
fn stamp(paths: &[PathBuf]) -> u64 {
    fn walk(p: &Path, h: &mut DefaultHasher) {
        let Ok(meta) = std::fs::metadata(p) else {
            return;
        };
        if meta.is_dir() {
            let mut kids: Vec<PathBuf> = std::fs::read_dir(p)
                .map(|rd| rd.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            kids.sort();
            for k in kids {
                walk(&k, h);
            }
        } else {
            p.hash(h);
            meta.len().hash(h);
            meta.modified().ok().hash(h);
        }
    }
    let mut h = DefaultHasher::new();
    for p in paths {
        walk(p, &mut h);
    }
    h.finish()
}

fn project_token(root: &Path) -> u64 {
    stamp(&[
        root.join("instances"),
        root.join("src"),
        root.join("Cargo.toml"),
    ])
}

fn engine_crate(root: &Path) -> bool {
    root.join("Cargo.toml").is_file()
}

/// Rebuild the project's engine (dev mode) if its sources changed since the last build.
fn ensure_engine(ctx: &Ctx, id: &str) -> Result<PathBuf, String> {
    let root = &ctx.project;
    let src = stamp(&[root.join("src"), root.join("Cargo.toml")]);
    let mut st = ctx.build.lock().unwrap();
    let fresh = matches!(&st.last, Some((s, _)) if *s == src);
    if !fresh {
        eprintln!("Building {id} (dev)…");
        let res = build_dev_wasm(root, id).map(|(_, ms)| eprintln!("Built in {ms} ms."));
        st.last = Some((src, res));
    }
    match &st.last {
        Some((_, Ok(()))) => Ok(root.join(".gizmo-preview-pkg")),
        Some((_, Err(e))) => Err(format!("Engine build failed:\n{e}")),
        None => unreachable!(),
    }
}

struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> Result<Option<Request>, String> {
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts
        .next()
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .to_string();
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).map_err(|e| e.to_string())? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok(Some(Request { method, path, body }))
}

fn json(stream: &mut TcpStream, status: u16, v: &serde_json::Value) -> Result<(), String> {
    let reason = if status == 200 { "OK" } else { "Error" };
    write_http(
        stream,
        status,
        reason,
        "application/json",
        v.to_string().as_bytes(),
    )
}

fn handle(mut stream: TcpStream, ctx: &Ctx) -> Result<(), String> {
    let Some(req) = read_request(&stream)? else {
        return Ok(());
    };
    let root = &ctx.project;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => redirect(&mut stream, "/studio.html"),
        ("GET", "/api/project") => {
            sync_generated(ctx);
            json(
                &mut stream,
                200,
                &serde_json::json!({
                    "name": root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                    "path": root.display().to_string(),
                    "token": project_token(root).to_string(),
                    "engine_crate": engine_crate(root),
                }),
            )
        }
        ("GET", "/api/project.tar") => {
            let token = project_token(root).to_string();
            let has_instances = instance_dirs(root).is_ok();
            if !has_instances {
                return json(
                    &mut stream,
                    404,
                    &serde_json::json!({ "error": "no instances yet", "token": token }),
                );
            }
            let result = (|| {
                let (_, first) = instance_dirs(root)?.into_iter().next().unwrap();
                let id = read_manifest(&first)?.engine.id;
                let pkg = if engine_crate(root) {
                    Some(ensure_engine(ctx, &id)?)
                } else {
                    None
                };
                let entries = project_entries(
                    root,
                    &EntryOptions {
                        runtime: false,
                        engine: pkg.as_deref().map(|p| (id.as_str(), p)),
                    },
                )?;
                crate::tarball::write(&entries)
            })();
            match result {
                Ok(bytes) => write_http(&mut stream, 200, "OK", "application/x-tar", &bytes),
                Err(e) => json(
                    &mut stream,
                    500,
                    &serde_json::json!({ "error": e, "token": token }),
                ),
            }
        }
        ("PUT", "/api/project.tar") => match save(ctx, &req.body) {
            Ok(mut v) => {
                v["token"] = project_token(root).to_string().into();
                json(&mut stream, 200, &v)
            }
            Err(e) => json(&mut stream, 400, &serde_json::json!({ "error": e })),
        },
        ("GET", "/api/plugins") => json(&mut stream, 200, &plugins().describe()),
        ("POST", p) if p.starts_with("/api/call/") || p.starts_with("/api/generate/") => {
            let (status, reply) = match call(plugins(), p, &req.body) {
                Ok(v) => (200, serde_json::json!({ "ok": v })),
                Err(e) => (400, serde_json::json!({ "error": e })),
            };
            json(&mut stream, status, &reply)
        }
        ("GET", p) if p.starts_with("/studio/plugins/") => {
            // Plugin UI modules, embedded in the plugin crates (the hosted Studio gets the same
            // files from `gizmo export-plugins`).
            let rest = &p["/studio/plugins/".len()..];
            match rest
                .split_once('/')
                .and_then(|(id, file)| Some((file, plugins().ui_file(id, file)?)))
            {
                Some((file, text)) => write_http(
                    &mut stream,
                    200,
                    "OK",
                    content_type(Path::new(file)),
                    text.as_bytes(),
                ),
                None => write_http(&mut stream, 404, "Not Found", "text/plain", b"Not Found"),
            }
        }
        ("GET", p) => serve_safe_file(&mut stream, &ctx.web, p.trim_start_matches('/')),
        _ => write_http(
            &mut stream,
            405,
            "Method Not Allowed",
            "text/plain",
            b"Method Not Allowed",
        ),
    }
}

/// Split a call body (`<args json>\n<payload>`) and run it (`/api/call/<plugin>/<op>` or
/// `/api/generate/<editor>`).
fn call(plugins: &Registry, path: &str, body: &[u8]) -> Result<serde_json::Value, String> {
    let (args, data) = match body.iter().position(|&b| b == b'\n') {
        Some(i) => (&body[..i], &body[i + 1..]),
        None => (body, &[][..]),
    };
    let args = if args.iter().all(u8::is_ascii_whitespace) {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(args).map_err(|e| format!("Invalid args: {e}"))?
    };
    match path.strip_prefix("/api/generate/") {
        Some(editor) => plugins.generate_json(editor, &args, data),
        None => plugins.call(&path["/api/call/".len()..], &args, data),
    }
}

/// Regenerate files whose sources changed since the last sync (on disk, so `gizmo validate`, the
/// agent and Studio all see the same files).
fn sync_generated(ctx: &Ctx) {
    let stamp_now = stamp(&[ctx.project.join("instances")]);
    let mut synced = ctx.synced.lock().unwrap();
    if *synced == Some(stamp_now) {
        return;
    }
    let (written, errors) = sync_project(&ctx.project);
    for p in written {
        eprintln!(
            "Generated {}",
            p.strip_prefix(&ctx.project).unwrap_or(&p).display()
        );
    }
    for e in errors {
        eprintln!("Generate failed: {e}");
    }
    *synced = Some(stamp(&[ctx.project.join("instances")]));
}

/// Write a session archive's `instances/` into the project. Instance folders the archive does
/// not contain are left alone (and listed), so nothing on disk is deleted.
/// Generated files are then rewritten from their sources, so a stale copy from Studio never sticks.
fn save(ctx: &Ctx, tar: &[u8]) -> Result<serde_json::Value, String> {
    let root = &ctx.project;
    let entries = crate::tarball::read(tar);
    let mut written = 0;
    let mut slugs = std::collections::BTreeSet::new();
    let mut notes = Vec::new();
    for (path, data) in &entries {
        let Some(rel) = path.strip_prefix("instances/") else {
            continue; // runtime/ and engines/ belong to the deploy tree, not the project
        };
        let rel_path = Path::new(rel);
        if !rel_path
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(format!("Unsafe path in archive: {path}"));
        }
        let dest = root.join("instances").join(rel_path);
        if let Some(slug) = rel.split('/').next() {
            slugs.insert(slug.to_string());
        }
        if std::fs::read(&dest).ok().as_deref() == Some(data.as_slice()) {
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&dest, data).map_err(|e| format!("{}: {e}", dest.display()))?;
        written += 1;
    }
    let (regenerated, errors) = sync_project(root);
    for p in regenerated {
        notes.push(format!(
            "{}: regenerated from its source",
            p.strip_prefix(root).unwrap_or(&p).display()
        ));
    }
    notes.extend(errors);
    *ctx.synced.lock().unwrap() = Some(stamp(&[root.join("instances")]));
    let others: Vec<String> = instance_dirs(root)
        .map(|v| {
            v.into_iter()
                .map(|(s, _)| s)
                .filter(|s| !slugs.contains(s))
                .collect()
        })
        .unwrap_or_default();
    Ok(
        serde_json::json!({ "written": written, "instances": slugs, "not_in_session": others, "notes": notes }),
    )
}

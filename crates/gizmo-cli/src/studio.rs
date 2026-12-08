//! `gizmo studio`: Gizmo Studio (the same `web/` files as the hosted one) served next to a project
//! folder. Studio opens the project's `instances/` (with the project's engine, rebuilt in dev mode
//! when its sources change), saves back into it, and follows changes made on disk — so an agent
//! editing the files and a person editing in Studio see each other's work.
//!
//! API (everything else is a static file from the web folder):
//! - `GET /api/project`      `{ name, path, token, engine_crate }`; `token` changes with the files
//! - `GET /api/project.tar`  the project's instances (+ `engines/<id>/pkg/` for its own engine)
//! - `PUT /api/project.tar`  a Studio session archive; its `instances/` are written to the project

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::dev::{redirect, serve_safe_file, write_http};
use crate::project::{
    EntryOptions, build_dev_wasm, instance_dirs, project_entries, read_manifest,
};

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
    stamp(&[root.join("instances"), root.join("src"), root.join("Cargo.toml")])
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
    let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/").to_string();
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
    write_http(stream, status, reason, "application/json", v.to_string().as_bytes())
}

fn handle(mut stream: TcpStream, ctx: &Ctx) -> Result<(), String> {
    let Some(req) = read_request(&stream)? else {
        return Ok(());
    };
    let root = &ctx.project;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => redirect(&mut stream, "/studio.html"),
        ("GET", "/api/project") => json(
            &mut stream,
            200,
            &serde_json::json!({
                "name": root.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
                "path": root.display().to_string(),
                "token": project_token(root).to_string(),
                "engine_crate": engine_crate(root),
            }),
        ),
        ("GET", "/api/project.tar") => {
            let token = project_token(root).to_string();
            let has_instances = instance_dirs(root).is_ok();
            if !has_instances {
                return json(&mut stream, 404, &serde_json::json!({ "error": "no instances yet", "token": token }));
            }
            let result = (|| {
                let (_, first) = instance_dirs(root)?.into_iter().next().unwrap();
                let id = read_manifest(&first)?.engine.id;
                let pkg = if engine_crate(root) { Some(ensure_engine(ctx, &id)?) } else { None };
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
                Err(e) => json(&mut stream, 500, &serde_json::json!({ "error": e, "token": token })),
            }
        }
        ("PUT", "/api/project.tar") => match save(root, &req.body) {
            Ok(mut v) => {
                v["token"] = project_token(root).to_string().into();
                json(&mut stream, 200, &v)
            }
            Err(e) => json(&mut stream, 400, &serde_json::json!({ "error": e })),
        },
        ("GET", p) => serve_safe_file(&mut stream, &ctx.web, p.trim_start_matches('/')),
        _ => write_http(&mut stream, 405, "Method Not Allowed", "text/plain", b"Method Not Allowed"),
    }
}

/// Write a session archive's `instances/` into the project. Instance folders the archive does
/// not contain are left alone (and listed), so nothing on disk is deleted.
fn save(root: &Path, tar: &[u8]) -> Result<serde_json::Value, String> {
    let entries = crate::tarball::read(tar);
    let mut written = 0;
    let mut slugs = std::collections::BTreeSet::new();
    let mut notes = Vec::new();
    for (path, data) in &entries {
        let Some(rel) = path.strip_prefix("instances/") else {
            continue; // runtime/ and engines/ belong to the deploy tree, not the project
        };
        let rel_path = Path::new(rel);
        if !rel_path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!("Unsafe path in archive: {path}"));
        }
        let dest = root.join("instances").join(rel_path);
        if let Some(slug) = rel.split('/').next() {
            slugs.insert(slug.to_string());
        }
        let name = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if matches!(name.as_str(), "view.svg" | "keyframes.json")
            && dest.with_file_name("view.src.svg").is_file()
            && std::fs::read(&dest).ok().as_deref() != Some(data.as_slice())
        {
            notes.push(format!(
                "{}: view.src.svg is the source of this drawing, so Studio's copy was not saved",
                dest.parent().unwrap().strip_prefix(root).unwrap_or(&dest).display()
            ));
            continue;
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
    notes.dedup();
    let others: Vec<String> = instance_dirs(root)
        .map(|v| v.into_iter().map(|(s, _)| s).filter(|s| !slugs.contains(s)).collect())
        .unwrap_or_default();
    Ok(serde_json::json!({ "written": written, "instances": slugs, "not_in_session": others, "notes": notes }))
}

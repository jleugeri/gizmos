//! Live-reload development server for `gizmo dev`. Serves the project as the deployed tree
//! (`/runtime/`, `/engines/<id>/pkg/`, `/instances/<slug>/`), watches `src/**/*.rs`,
//! `Cargo.toml` and `instances/**`, rebuilds the dev WASM or compiles `view.src.svg` on save,
//! and reloads the open instance pages (with inline compiler error reporting).

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::project::{
    EMBEDDED_GIZMO_CSS, EMBEDDED_GIZMO_HOST_JS, build_dev_wasm, instance_dirs,
    instance_index_html, read_manifest,
};
use crate::svg_xml::compile_multilayer_svg;

#[derive(Clone, Debug, Default)]
struct DevState {
    build_id: u64,
    building: bool,
    error: Option<String>,
    last_ms: u128,
}

/// Engine id of the project's instances (the dev build is named after it).
fn engine_id(root: &Path) -> Option<String> {
    let (_, dir) = instance_dirs(root).ok()?.into_iter().next()?;
    read_manifest(&dir).ok().map(|m| m.engine.id)
}

pub fn run_dev_server(root: PathBuf, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;

    let state = Arc::new(Mutex::new(DevState {
        build_id: 1,
        ..Default::default()
    }));

    // Initial dev WASM build if Cargo.toml is present
    if root.join("Cargo.toml").exists()
        && let Some(id) = engine_id(&root)
    {
        eprintln!("Building initial dev WASM in {}...", root.display());
        match build_dev_wasm(&root, &id) {
            Ok((_, ms)) => {
                let mut st = state.lock().unwrap();
                st.last_ms = ms;
                eprintln!("Ready in {ms} ms.");
            }
            Err(e) => {
                let mut st = state.lock().unwrap();
                st.error = Some(e.clone());
                eprintln!("Initial build error:\n{e}");
            }
        }
    }

    println!("Gizmo dev server running at http://{addr}/");
    println!("Watching: {}", root.display());
    println!("Press Ctrl+C to stop.");

    // Background file-watcher thread
    {
        let watch_root = root.clone();
        let watch_state = Arc::clone(&state);
        thread::spawn(move || watcher_loop(watch_root, watch_state));
    }

    let root = Arc::new(root);
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let root_c = Arc::clone(&root);
        let state_c = Arc::clone(&state);
        thread::spawn(move || {
            let _ = handle_connection(stream, &root_c, &state_c);
        });
    }
    Ok(())
}

fn collect_mtimes(root: &Path) -> BTreeMap<PathBuf, SystemTime> {
    let mut map = BTreeMap::new();
    let mut visit = |p: &Path| {
        if let Ok(meta) = fs::metadata(p)
            && let Ok(mt) = meta.modified()
        {
            map.insert(p.to_path_buf(), mt);
        }
    };
    visit(&root.join("Cargo.toml"));
    scan_dir(&root.join("src"), &mut map);
    scan_dir(&root.join("instances"), &mut map);
    map
}

fn scan_dir(dir: &Path, out: &mut BTreeMap<PathBuf, SystemTime>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            scan_dir(&p, out);
        } else if p.is_file()
            && let Ok(meta) = fs::metadata(&p)
            && let Ok(mt) = meta.modified()
        {
            out.insert(p, mt);
        }
    }
}

fn watcher_loop(root: PathBuf, state: Arc<Mutex<DevState>>) {
    let mut prev = collect_mtimes(&root);
    loop {
        thread::sleep(Duration::from_millis(350));
        let cur = collect_mtimes(&root);
        let mut changed_rust = false;
        let mut changed_src_svgs = Vec::new();
        let mut changed_assets = false;

        for (p, mt) in &cur {
            if prev.get(p) != Some(mt) {
                let s = p.to_string_lossy();
                if s.ends_with(".rs")
                    || p.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml")
                {
                    changed_rust = true;
                } else if s.ends_with("view.src.svg") {
                    changed_src_svgs.push(p.clone());
                } else {
                    changed_assets = true;
                }
            }
        }
        for p in prev.keys() {
            if !cur.contains_key(p) {
                let s = p.to_string_lossy();
                if s.ends_with(".rs") {
                    changed_rust = true;
                } else {
                    changed_assets = true;
                }
            }
        }

        if !changed_rust && changed_src_svgs.is_empty() && !changed_assets {
            continue;
        }

        for src_p in changed_src_svgs {
            if let Ok(src_str) = fs::read_to_string(&src_p)
                && let Ok((runtime_svg, kf_json)) = compile_multilayer_svg(&src_str)
            {
                let dir = src_p.parent().unwrap_or(Path::new("."));
                let _ = fs::write(dir.join("view.svg"), runtime_svg);
                let _ = fs::write(
                    dir.join("keyframes.json"),
                    serde_json::to_string_pretty(&kf_json).unwrap() + "\n",
                );
                changed_assets = true;
            }
        }

        let rebuild_id = engine_id(&root).filter(|_| changed_rust && root.join("Cargo.toml").exists());
        if let Some(id) = rebuild_id {
            {
                let mut st = state.lock().unwrap();
                st.building = true;
            }
            match build_dev_wasm(&root, &id) {
                Ok((_, ms)) => {
                    let mut st = state.lock().unwrap();
                    st.building = false;
                    st.error = None;
                    st.last_ms = ms;
                    st.build_id += 1;
                    eprintln!("Rebuilt dev WASM in {ms} ms.");
                }
                Err(err) => {
                    let mut st = state.lock().unwrap();
                    st.building = false;
                    st.error = Some(err.clone());
                    eprintln!("Dev build failed:\n{err}");
                }
            }
        } else if changed_assets {
            let mut st = state.lock().unwrap();
            st.build_id += 1;
        }

        // Re-snapshot after any compile-svg writes
        prev = collect_mtimes(&root);
    }
}

const LIVE_RELOAD_SNIPPET: &str = r#"
<div id="gizmo-dev-badge" style="position:fixed;right:12px;bottom:12px;z-index:9999;font:12px/1.4 ui-monospace,Menlo,monospace;padding:6px 10px;border-radius:6px;background:#0f172a;color:#e2e8f0;box-shadow:0 4px 12px rgba(0,0,0,0.2);opacity:0.9;">dev ready</div>
<pre id="gizmo-dev-err" style="display:none;position:fixed;inset:16px;z-index:10000;margin:0;padding:16px;overflow:auto;background:#1e1b18;color:#fecaca;border:2px solid #ef4444;border-radius:8px;font:12.5px/1.5 ui-monospace,Menlo,monospace;white-space:pre-wrap;"></pre>
<script>
(() => {
  let lastBuild = null;
  const badge = document.getElementById('gizmo-dev-badge');
  const errBox = document.getElementById('gizmo-dev-err');
  async function poll() {
    try {
      const r = await fetch('/__dev_status', { cache: 'no-store' });
      if (!r.ok) return;
      const s = await r.json();
      if (lastBuild === null) lastBuild = s.build_id;
      else if (s.build_id !== lastBuild) { location.reload(); return; }
      if (s.building) {
        badge.textContent = 'Building WASM…';
        badge.style.background = '#1d4ed8';
      } else if (s.error) {
        badge.textContent = 'Build failed';
        badge.style.background = '#dc2626';
        errBox.textContent = s.error;
        errBox.style.display = 'block';
      } else {
        badge.textContent = s.last_ms ? `dev (${s.last_ms} ms)` : 'dev ready';
        badge.style.background = '#0f172a';
        errBox.style.display = 'none';
      }
    } catch {}
  }
  setInterval(poll, 400);
  poll();
})();
</script>
"#;

fn handle_connection(
    mut stream: TcpStream,
    root: &Path,
    state: &Arc<Mutex<DevState>>,
) -> Result<(), String> {
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let raw_path = parts[1].split('?').next().unwrap_or("/");

    match raw_path {
        "/" | "/index.html" => {
            let body = match instance_dirs(root) {
                Ok(list) => {
                    let links: String = list
                        .iter()
                        .map(|(slug, _)| {
                            format!("<li><a href=\"/instances/{slug}/\">{slug}</a></li>")
                        })
                        .collect();
                    format!("<h1>Instances</h1><ul>{links}</ul>")
                }
                Err(e) => format!("<pre>{e}</pre>"),
            };
            let html = format!(
                "<!doctype html><meta charset=\"utf-8\"><title>gizmo dev</title>\
                 <body style=\"font:15px system-ui;margin:2em\">{body}{LIVE_RELOAD_SNIPPET}</body>"
            );
            write_http(&mut stream, 200, "OK", "text/html; charset=utf-8", html.as_bytes())
        }
        "/__dev_status" => {
            let st = state.lock().unwrap().clone();
            let body = serde_json::json!({
                "build_id": st.build_id,
                "building": st.building,
                "error": st.error,
                "last_ms": st.last_ms,
            })
            .to_string();
            write_http(&mut stream, 200, "OK", "application/json", body.as_bytes())
        }
        "/runtime/gizmo.css" => write_http(
            &mut stream,
            200,
            "OK",
            "text/css; charset=utf-8",
            EMBEDDED_GIZMO_CSS.as_bytes(),
        ),
        "/runtime/gizmo-host.js" => write_http(
            &mut stream,
            200,
            "OK",
            "application/javascript; charset=utf-8",
            EMBEDDED_GIZMO_HOST_JS.as_bytes(),
        ),
        p if p.starts_with("/engines/") => {
            let rel = p.trim_start_matches("/engines/");
            // The project's own engine comes from the dev build; others from `<project>/engines/`.
            let own = engine_id(root)
                .filter(|_| root.join("Cargo.toml").exists())
                .map(|id| format!("{id}/pkg/"));
            match own.and_then(|pre| rel.strip_prefix(&pre).map(str::to_string)) {
                Some(file) => serve_safe_file(&mut stream, &root.join(".gizmo-preview-pkg"), &file),
                None => serve_safe_file(&mut stream, &root.join("engines"), rel),
            }
        }
        p if p.starts_with("/instances/") => {
            let rel = p.trim_start_matches("/instances/");
            let (slug, rest) = rel.split_once('/').unwrap_or((rel, ""));
            if rest.is_empty() || rest == "index.html" {
                if !p.ends_with('/') && rest.is_empty() {
                    return redirect(&mut stream, &format!("{p}/"));
                }
                let html = instance_index_html(slug)
                    .replace("</body>", &format!("{LIVE_RELOAD_SNIPPET}</body>"));
                return write_http(&mut stream, 200, "OK", "text/html; charset=utf-8", html.as_bytes());
            }
            let inst = root.join("instances").join(slug);
            if rest == "engine/config.json" && !inst.join(rest).exists() {
                return write_http(&mut stream, 200, "OK", "application/json", b"{}");
            }
            serve_safe_file(&mut stream, &root.join("instances"), rel)
        }
        _ => write_http(&mut stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

pub(crate) fn redirect(stream: &mut TcpStream, to: &str) -> Result<(), String> {
    let hdr = format!("HTTP/1.1 301 Moved Permanently\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(hdr.as_bytes()).map_err(|e| e.to_string())
}

pub(crate) fn serve_safe_file(stream: &mut TcpStream, base: &Path, rel: &str) -> Result<(), String> {
    let rel_path = Path::new(rel);
    for c in rel_path.components() {
        if !matches!(c, Component::Normal(_)) {
            return write_http(stream, 403, "Forbidden", "text/plain", b"Forbidden");
        }
    }
    let full = base.join(rel_path);
    match fs::read(&full) {
        Ok(bytes) => {
            let ct = match full.extension().and_then(|e| e.to_str()).unwrap_or("") {
                "js" | "mjs" => "application/javascript; charset=utf-8",
                "wasm" => "application/wasm",
                "svg" => "image/svg+xml; charset=utf-8",
                "json" => "application/json; charset=utf-8",
                "css" => "text/css; charset=utf-8",
                "html" => "text/html; charset=utf-8",
                "png" => "image/png",
                _ => "application/octet-stream",
            };
            write_http(stream, 200, "OK", ct, &bytes)
        }
        Err(_) => write_http(stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

pub(crate) fn write_http(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), String> {
    let hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(hdr.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.write_all(body).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

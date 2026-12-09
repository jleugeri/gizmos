//! `gizmo dev`: a live-reload server for a project of package instances (docs/packages.md),
//! served in a bundle's layout: `/index.html` with every instance, `/gizmo-host.js`,
//! `/packages/<id>/package.js` (the dev build of the project's module), and `/instances/<slug>/…`
//! with its generated files. It watches `src/**/*.rs`, `Cargo.toml` and `instances/**`, rebuilds
//! the module and regenerates the instances on save, and reloads the open pages (with build
//! errors shown inline).

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::packages::{EMBEDDED_GIZMO_CSS, EMBEDDED_GIZMO_HOST_JS};

#[derive(Clone, Debug, Default)]
struct DevState {
    build_id: u64,
    building: bool,
    error: Option<String>,
    last_ms: u128,
}

/// Build the dev package module (package instances).
fn build_package_module(root: &Path, state: &Arc<Mutex<DevState>>) {
    if !root.join("Cargo.toml").exists() {
        return;
    }
    state.lock().unwrap().building = true;
    let res =
        crate::packages::build_module(root, &root.join(crate::packages::DEV_MODULE_DIR), false);
    let mut st = state.lock().unwrap();
    st.building = false;
    match res {
        Ok(ms) => {
            st.error = None;
            st.last_ms = ms;
            st.build_id += 1;
            eprintln!("Built the package module in {ms} ms.");
        }
        Err(e) => {
            eprintln!("Package module build failed:\n{e}");
            st.error = Some(e);
        }
    }
}

/// Regenerate package instances, reporting failures on the page.
fn regenerate_packages(root: &Path, rust_changed: bool, state: &Arc<Mutex<DevState>>) {
    let res = crate::packages::regenerate(root, rust_changed);
    let mut st = state.lock().unwrap();
    match res {
        Ok(()) => {
            if st
                .error
                .as_deref()
                .is_some_and(|e| e.starts_with("generate: "))
            {
                st.error = None;
            }
        }
        Err(e) => {
            eprintln!("Generate failed:\n{e}");
            st.error = Some(format!("generate: {e}"));
        }
    }
    st.build_id += 1;
}

pub fn run_dev_server(root: PathBuf, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;

    let state = Arc::new(Mutex::new(DevState {
        build_id: 1,
        ..Default::default()
    }));

    if crate::packages::instance_dirs(&root).is_empty() {
        return Err(format!(
            "{} has no instances (instances/<slug>/instance.json); start one with `gizmo new <slug>`",
            root.display()
        ));
    }
    eprintln!("Building the package module in {}...", root.display());
    build_package_module(&root, &state);
    regenerate_packages(&root, false, &state);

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
        let mut changed_assets = false;

        for (p, mt) in &cur {
            if prev.get(p) != Some(mt) {
                let s = p.to_string_lossy();
                if s.ends_with(".rs")
                    || p.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml")
                {
                    changed_rust = true;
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

        if !changed_rust && !changed_assets {
            continue;
        }

        // Generated files are written by `regenerate`; only the document and assets count.
        let real_change = changed_rust
            || cur.keys().chain(prev.keys()).any(|p| {
                prev.get(p) != cur.get(p)
                    && !p
                        .components()
                        .any(|c| c.as_os_str() == crate::packages::GENERATED)
            });
        if real_change {
            if changed_rust {
                build_package_module(&root, &state);
            }
            regenerate_packages(&root, changed_rust, &state);
        }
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
        badge.textContent = 'Building the module…';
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

    handle_package_request(&mut stream, root, raw_path, state)
}

/// `gizmo dev` on package instances: a bundle's layout, live.
fn handle_package_request(
    stream: &mut TcpStream,
    root: &Path,
    path: &str,
    state: &Arc<Mutex<DevState>>,
) -> Result<(), String> {
    let page = |slugs: &[String]| crate::packages::index_html(slugs, LIVE_RELOAD_SNIPPET);
    match path {
        "/" | "/index.html" => {
            let slugs: Vec<String> = crate::packages::instance_dirs(root)
                .into_iter()
                .map(|(s, _)| s)
                .collect();
            write_http(
                stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                page(&slugs).as_bytes(),
            )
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
            write_http(stream, 200, "OK", "application/json", body.as_bytes())
        }
        "/gizmo.css" => write_http(
            stream,
            200,
            "OK",
            "text/css; charset=utf-8",
            EMBEDDED_GIZMO_CSS.as_bytes(),
        ),
        "/gizmo-host.js" => write_http(
            stream,
            200,
            "OK",
            "application/javascript; charset=utf-8",
            EMBEDDED_GIZMO_HOST_JS.as_bytes(),
        ),
        // Every package of the project comes from its one module.
        p if p.starts_with("/packages/") => {
            let file = p
                .trim_start_matches("/packages/")
                .split_once('/')
                .map_or("", |(_, f)| f);
            serve_safe_file(stream, &root.join(crate::packages::DEV_MODULE_DIR), file)
        }
        p if p.starts_with("/instances/") => {
            let rel = p.trim_start_matches("/instances/");
            let (slug, rest) = rel.split_once('/').unwrap_or((rel, ""));
            if rest.is_empty() || rest == "index.html" {
                if !p.ends_with('/') && rest.is_empty() {
                    return redirect(stream, &format!("{p}/"));
                }
                // One instance: the same page, with paths from its folder.
                let html = page(&[slug.to_string()])
                    .replace("href=\"gizmo.css\"", "href=\"/gizmo.css\"")
                    .replace("src=\"gizmo-host.js\"", "src=\"/gizmo-host.js\"")
                    .replace(&format!("instances/{slug}/"), "./");
                return write_http(
                    stream,
                    200,
                    "OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                );
            }
            serve_safe_file(stream, &root.join("instances"), rel)
        }
        _ => write_http(stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

pub(crate) fn redirect(stream: &mut TcpStream, to: &str) -> Result<(), String> {
    let hdr = format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(hdr.as_bytes()).map_err(|e| e.to_string())
}

pub(crate) fn serve_safe_file(
    stream: &mut TcpStream,
    base: &Path,
    rel: &str,
) -> Result<(), String> {
    let rel_path = Path::new(rel);
    for c in rel_path.components() {
        if !matches!(c, Component::Normal(_)) {
            return write_http(stream, 403, "Forbidden", "text/plain", b"Forbidden");
        }
    }
    let full = base.join(rel_path);
    match fs::read(&full) {
        Ok(bytes) => write_http(stream, 200, "OK", content_type(&full), &bytes),
        Err(_) => write_http(stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

/// The Content-Type for a file served by its extension.
pub(crate) fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "png" => "image/png",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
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

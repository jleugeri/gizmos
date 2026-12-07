//! Live-reload development server for `gizmo dev`: watches `src/**/*.rs`, `Cargo.toml`,
//! `gizmo.json`, and `assets/**`, recompiles dev WASM or `*.src.svg` on save, and reloads
//! the browser preview automatically (with inline compiler error reporting).

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::project::{
    EMBEDDED_GIZMO_CSS, EMBEDDED_GIZMO_HOST_JS, GizmoManifest, build_dev_wasm,
    find_wasm_js_in_dir, render_preview_html,
};
use crate::svg_xml::compile_multilayer_svg;

#[derive(Clone, Debug, Default)]
struct DevState {
    build_id: u64,
    building: bool,
    error: Option<String>,
    last_ms: u128,
    wasm_js: Option<String>,
}

pub fn run_dev_server(root: PathBuf, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener =
        TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;

    let state = Arc::new(Mutex::new(DevState {
        build_id: 1,
        ..Default::default()
    }));

    // Initial dev WASM build if Cargo.toml is present
    if root.join("Cargo.toml").exists() {
        eprintln!("Building initial dev WASM in {}...", root.display());
        match build_dev_wasm(&root) {
            Ok((js, ms)) => {
                let mut st = state.lock().unwrap();
                st.wasm_js = Some(js);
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
    visit(&root.join("gizmo.json"));
    scan_dir(&root.join("src"), &mut map);
    scan_dir(&root.join("assets"), &mut map);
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
                if s.ends_with(".rs") || p.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml")
                {
                    changed_rust = true;
                } else if s.ends_with(".src.svg") {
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
                let s = src_p.to_string_lossy();
                let stem = s.strip_suffix(".src.svg").unwrap_or(&s);
                let _ = fs::write(format!("{stem}.svg"), runtime_svg);
                let _ = fs::write(
                    format!("{stem}.keyframes.json"),
                    serde_json::to_string_pretty(&kf_json).unwrap() + "\n",
                );
                changed_assets = true;
            }
        }

        if changed_rust && root.join("Cargo.toml").exists() {
            {
                let mut st = state.lock().unwrap();
                st.building = true;
            }
            match build_dev_wasm(&root) {
                Ok((js, ms)) => {
                    let mut st = state.lock().unwrap();
                    st.building = false;
                    st.error = None;
                    st.wasm_js = Some(js);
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
            let manifest_path = root.join("gizmo.json");
            let html = if manifest_path.exists() {
                let s = fs::read_to_string(&manifest_path).unwrap_or_default();
                match serde_json::from_str::<GizmoManifest>(&s) {
                    Ok(manifest) => {
                        let wasm_js = state
                            .lock()
                            .unwrap()
                            .wasm_js
                            .clone()
                            .or_else(|| find_wasm_js_in_dir(&root.join(".gizmo-preview-pkg")));
                        let wasm_url = wasm_js.map(|j| format!("/pkg/{j}"));
                        let page = render_preview_html(
                            &manifest,
                            wasm_url.as_deref(),
                            "",
                            "/gizmo.css",
                            "/gizmo-host.js",
                        );
                        page.replace("</body>", &format!("{LIVE_RELOAD_SNIPPET}</body>"))
                    }
                    Err(e) => format!(
                        "<!doctype html><pre>Invalid gizmo.json: {e}</pre>{LIVE_RELOAD_SNIPPET}"
                    ),
                }
            } else {
                format!(
                    "<!doctype html><pre>No gizmo.json found in {}</pre>{LIVE_RELOAD_SNIPPET}",
                    root.display()
                )
            };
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
        "/gizmo.css" => write_http(
            &mut stream,
            200,
            "OK",
            "text/css; charset=utf-8",
            EMBEDDED_GIZMO_CSS.as_bytes(),
        ),
        "/gizmo-host.js" => write_http(
            &mut stream,
            200,
            "OK",
            "application/javascript; charset=utf-8",
            EMBEDDED_GIZMO_HOST_JS.as_bytes(),
        ),
        p if p.starts_with("/pkg/") => {
            let rel = p.trim_start_matches("/pkg/");
            serve_safe_file(&mut stream, &root.join(".gizmo-preview-pkg"), rel)
        }
        p if p.starts_with("/assets/") => {
            let rel = p.trim_start_matches("/assets/");
            serve_safe_file(&mut stream, &root.join("assets"), rel)
        }
        _ => write_http(&mut stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

fn serve_safe_file(stream: &mut TcpStream, base: &Path, rel: &str) -> Result<(), String> {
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
                _ => "application/octet-stream",
            };
            write_http(stream, 200, "OK", ct, &bytes)
        }
        Err(_) => write_http(stream, 404, "Not Found", "text/plain", b"Not Found"),
    }
}

fn write_http(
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
    stream.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(body).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

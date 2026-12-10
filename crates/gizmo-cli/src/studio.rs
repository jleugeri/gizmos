//! `gizmo studio`: Gizmo Studio served locally (`studio.html` and its files: the built `web/` of
//! the Studio this `gizmo` belongs to, see [`crate::run_studio`], or `--web <dir>`). Studio itself
//! runs in the browser: it has the packages compiled into its module and opens others by URL,
//! upload or `.tar`.

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread;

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

pub fn run_studio_server(web: PathBuf, port: u16) -> Result<(), String> {
    if !web.join("studio.html").is_file() {
        return Err(format!(
            "{} has no studio.html: build the Studio first, or pass --web <dir>",
            web.display()
        ));
    }
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("Failed to bind `{addr}`: {e}"))?;
    println!(
        "Gizmo Studio at http://{addr}/studio.html (files from {})",
        web.display()
    );
    println!("Press Ctrl+C to stop.");
    for stream in listener.incoming().flatten() {
        let web = web.clone();
        thread::spawn(move || {
            let _ = handle(stream, &web);
        });
    }
    Ok(())
}

fn handle(mut stream: TcpStream, web: &Path) -> Result<(), String> {
    let mut line = String::new();
    BufReader::new(stream.try_clone().map_err(|e| e.to_string())?)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let Some(path) = line.split_whitespace().nth(1) else {
        return Ok(());
    };
    let path = path.split('?').next().unwrap_or("/");
    match path {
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

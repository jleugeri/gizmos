//! `gizmo studio`: Gizmo Studio served locally (`studio.html` and its files, from the gizmos
//! checkout this `gizmo` was built from, or `--web <dir>`). Studio itself runs in the browser:
//! it has the packages compiled into its module and opens others by URL, upload or `.tar`.

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

use crate::dev::{redirect, serve_safe_file, write_http};

/// gizmos' `web/` next to this crate (the checkout `gizmo` was built from).
pub const DEFAULT_WEB_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web");

pub fn run_studio_server(web: PathBuf, port: u16) -> Result<(), String> {
    if !web.join("studio.html").is_file() {
        return Err(format!(
            "{} has no studio.html: pass --web <gizmos/web>",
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

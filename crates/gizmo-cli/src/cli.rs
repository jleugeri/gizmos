//! The `gizmo` command line (see [`crate::run`]).

use crate::packages;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::dev::run_dev_server;
use crate::validate::validate_svg_keyframes_pair;

fn usage() {
    eprintln!(
        r#"gizmo — Authoring CLI, validator, dev server and bundler for gizmos

Usage:
  gizmo new <slug> [--gizmo <id>] [--dir <project>] [--example[=<id>]]   (empty, or an example)
  gizmo packages [--json]           (the gizmo packages compiled into this `gizmo`)
  gizmo validate [project-dir] [--json]
  gizmo validate <base.svg> <keyframes.json> [--json]
  gizmo generate [project-dir]
  gizmo dev [project-dir] [--port 4173]
  gizmo bundle [project-dir] [--tar <file.tar>] [--no-wasm] [--module <wasm-pack dir>]
  gizmo studio [project-dir] [--port 4174] [--web <dir>]   (with a folder: on its instances)
  gizmo mcp [project-dir]           (an MCP server on the instances; `open_studio` shows them live)

A gizmo's repository has a `gizmo` of its own (src/bin/gizmo.rs, with its packages); `new`,
`packages`, `validate`, `generate`, `dev` and `bundle` run there hand the command to it.
"#
    );
}

/// Run `gizmo` with the process arguments.
pub fn run() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        usage();
        return ExitCode::SUCCESS;
    }

    if let Some(code) = packages::delegate(&args) {
        return code;
    }

    let result = match args[0].as_str() {
        "new" => cmd_new(&args[1..]),
        "packages" => cmd_packages(&args[1..]),
        "generate" => cmd_generate(&args[1..]),
        "validate" => cmd_validate(&args[1..]),
        "bundle" => cmd_bundle(&args[1..]),
        "dev" => cmd_dev(&args[1..]),
        "studio" => cmd_studio(&args[1..]),
        "mcp" => match &args[1..] {
            [] => crate::mcp::run(std::path::Path::new(".")),
            [d] if !d.starts_with('-') => crate::mcp::run(std::path::Path::new(d)),
            _ => Err("Usage: gizmo mcp [project-dir]".into()),
        },
        other => Err(format!("Unknown subcommand `{other}`. Run `gizmo --help`.")),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// Rewrite every instance's `generated/` from its document (through the instance's package).
fn cmd_generate(args: &[String]) -> Result<(), String> {
    let dir = match args {
        [] => PathBuf::from("."),
        [d] if !d.starts_with('-') => PathBuf::from(d),
        _ => return Err("Usage: gizmo generate [project-dir]".into()),
    };
    for p in packages::generate(&dir)? {
        println!("Generated {}", p.display());
    }
    Ok(())
}

/// `gizmo new <slug> [--gizmo <id>] [--dir <project>] [--example[=<id>]]`
fn cmd_new(args: &[String]) -> Result<(), String> {
    let usage = || {
        "Usage: gizmo new <slug> [--gizmo <id>] [--dir <project>] [--example[=<id>]]".to_string()
    };
    let mut slug = None;
    let mut id = None;
    let mut dir = PathBuf::from(".");
    let mut example: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--gizmo" if i + 1 < args.len() => {
                id = Some(args[i + 1].clone());
                i += 2;
            }
            "--dir" if i + 1 < args.len() => {
                dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            // The gizmo's first example, or the one named.
            "--example" => {
                example = Some(String::new());
                i += 1;
            }
            s if s.starts_with("--example=") => {
                example = Some(s["--example=".len()..].to_string());
                i += 1;
            }
            s if !s.starts_with('-') && slug.is_none() => {
                slug = Some(s.to_string());
                i += 1;
            }
            _ => return Err(usage()),
        }
    }
    let slug = slug.ok_or_else(usage)?;
    let doc = packages::new_instance(&dir, &slug, id.as_deref(), example.as_deref())?;
    println!("Created {}", doc.display());
    Ok(())
}

/// `gizmo packages [--json]`
fn cmd_packages(args: &[String]) -> Result<(), String> {
    match args {
        [] => println!("{}", packages::list(false)),
        [f] if f == "--json" => println!("{}", packages::list(true)),
        _ => return Err("Usage: gizmo packages [--json]".into()),
    }
    Ok(())
}

fn cmd_validate(args: &[String]) -> Result<(), String> {
    let mut positional: Vec<&str> = Vec::new();
    let mut json_out = false;
    for a in args {
        match a.as_str() {
            "--json" => json_out = true,
            other if other.starts_with('-') => return Err(format!("Unknown flag `{other}`")),
            pos => positional.push(pos),
        }
    }

    // A drawing and its keyframes.
    if let [svg, kf] = positional[..] {
        let svg_str =
            fs::read_to_string(svg).map_err(|e| format!("Failed to read `{svg}`: {e}"))?;
        let kf_str = fs::read_to_string(kf).map_err(|e| format!("Failed to read `{kf}`: {e}"))?;
        let report = validate_svg_keyframes_pair(svg, &svg_str, &kf_str);
        if json_out {
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        } else {
            println!(
                "Checked {svg} with {kf}: {}",
                if report.ok { "OK" } else { "FAILED" }
            );
            for w in &report.warnings {
                println!("  warning: {w}");
            }
            for e in &report.errors {
                println!("  error: {e}");
            }
        }
        return if report.ok {
            Ok(())
        } else {
            Err(format!(
                "Validation failed with {} error(s)",
                report.errors.len()
            ))
        };
    }

    // The instances of a project, each checked by its package.
    let dir = match positional[..] {
        [] => PathBuf::from("."),
        [d] => PathBuf::from(d),
        _ => {
            return Err("Usage: gizmo validate [project-dir] | <base.svg> <keyframes.json>".into());
        }
    };
    if packages::instance_dirs(&dir).is_empty() {
        return Err(format!(
            "{} has no instances (instances/<slug>/instance.json)",
            dir.display()
        ));
    }
    let pr = packages::validate(&dir);
    if json_out {
        let out = serde_json::json!({ "checked": pr.checked, "errors": pr.errors, "warnings": pr.warnings });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        println!(
            "Validated {} instance(s): {}",
            pr.checked,
            if pr.errors.is_empty() { "OK" } else { "FAILED" }
        );
        for w in &pr.warnings {
            println!("  warning: {w}");
        }
        for e in &pr.errors {
            println!("  error: {e}");
        }
    }
    if pr.errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Validation failed with {} error(s)",
            pr.errors.len()
        ))
    }
}

fn cmd_bundle(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!(
            "Usage: gizmo bundle [project-dir] [--tar <file.tar>] [--no-wasm] [--module <wasm-pack dir>]"
        );
        return Ok(());
    }
    let mut dir = PathBuf::from(".");
    let mut tar_path: Option<PathBuf> = None;
    let mut skip_wasm = false;
    let mut module: Option<PathBuf> = None;
    let mut i = 0;
    if !args.is_empty() && !args[0].starts_with('-') {
        dir = PathBuf::from(&args[0]);
        i = 1;
    }
    while i < args.len() {
        match args[i].as_str() {
            "--tar" | "-t" if i + 1 < args.len() => {
                tar_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--module" if i + 1 < args.len() => {
                module = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--no-wasm" => {
                skip_wasm = true;
                i += 1;
            }
            other => return Err(format!("Unknown flag `{other}` for `gizmo bundle`")),
        }
    }
    let tar_path = tar_path.unwrap_or_else(|| {
        let name = dir
            .canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "gizmo".to_string());
        PathBuf::from(format!("{name}.tar"))
    });
    if packages::instance_dirs(&dir).is_empty() {
        return Err(format!(
            "{} has no instances (instances/<slug>/instance.json)",
            dir.display()
        ));
    }
    let source = match (module, skip_wasm) {
        (Some(m), _) => packages::ModuleSource::Dir(m),
        (None, true) => packages::ModuleSource::Skip,
        (None, false) if dir.join("Cargo.toml").is_file() => packages::ModuleSource::Build,
        (None, false) => {
            return Err(format!(
                "{} has no Cargo.toml to build the package module from: pass --module <wasm-pack dir> or --no-wasm",
                dir.display()
            ));
        }
    };
    let bytes = crate::tarball::write(&packages::bundle(&dir, &source)?)?;
    if let Some(parent) = tar_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&tar_path, &bytes).map_err(|e| format!("{}: {e}", tar_path.display()))?;
    println!(
        "Bundled TAR: {} ({:.1} KB)",
        tar_path.display(),
        bytes.len() as f64 / 1024.0
    );
    Ok(())
}

fn cmd_dev(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!("Usage: gizmo dev [project-dir] [--port 4173]");
        return Ok(());
    }
    let mut dir = PathBuf::from(".");
    let mut port = 4173u16;
    let mut i = 0;
    if !args.is_empty() && !args[0].starts_with('-') {
        dir = PathBuf::from(&args[0]);
        i = 1;
    }
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "-p" if i + 1 < args.len() => {
                port = args[i + 1]
                    .parse()
                    .map_err(|_| format!("Invalid port `{}`", args[i + 1]))?;
                i += 2;
            }
            other => return Err(format!("Unknown flag `{other}` for `gizmo dev`")),
        }
    }
    run_dev_server(dir, port)
}

fn cmd_studio(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!("Usage: gizmo studio [project-dir] [--port 4174] [--web <dir>]");
        return Ok(());
    }
    let mut port = 4174u16;
    let mut web = crate::studio::web_dir();
    let mut dir = None;
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--port" | "-p", Some(v)) => {
                port = v.parse().map_err(|_| format!("Invalid port `{v}`"))?;
                i += 1;
            }
            ("--web", Some(v)) => {
                web = PathBuf::from(v);
                i += 1;
            }
            (d, _) if !d.starts_with('-') && dir.is_none() => dir = Some(PathBuf::from(d)),
            (other, _) => return Err(format!("Unknown flag `{other}` for `gizmo studio`")),
        }
        i += 1;
    }
    let ws = match dir {
        Some(d) => Some(std::sync::Arc::new(crate::workspace::Workspace::open(&d)?)),
        None => None,
    };
    crate::studio::run_studio_server(web, port, ws)
}

//! The `gizmo` command line (see [`crate::run`]).

use crate::packages;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gizmo_keyframes::{Keyframes, State};
use gizmo_timeline::StopMarker;

use crate::dev::run_dev_server;
use crate::eval::{evaluate_to_json, parse_between_arg, parse_set_arg};
use crate::examples::DEFAULT_GIT_URL;
use crate::svg_xml::{apply_frame_to_svg, inspect_svg};
use crate::trace_convert::{ConvertOptions, EdgeDirection, EdgeMarkerSpec, convert_bytes};

fn convert_file(
    input_path: &Path,
    opts: &ConvertOptions,
) -> Result<gizmo_timeline::TraceSet, String> {
    let bytes = fs::read(input_path)
        .map_err(|e| format!("Failed to read `{}`: {e}", input_path.display()))?;
    convert_bytes(input_path, &bytes, opts)
}
use crate::validate::validate_svg_keyframes_pair;

fn usage() {
    eprintln!(
        r#"gizmo — Authoring CLI, validator, dev server and bundler for gizmos

Usage:
  gizmo new <slug> [--gizmo <id>] [--dir <project>]   (an instance, from the package's demo)
  gizmo packages [--json]           (the gizmo packages compiled into this `gizmo`)
  gizmo editors <dir>               (write the editors those packages bring into <dir>/<id>/)
  gizmo validate [project-dir] [--json]
  gizmo validate <base.svg> <keyframes.json> [--json]
  gizmo generate [project-dir]
  gizmo dev [project-dir] [--port 4173]
  gizmo bundle [project-dir] [--tar <file.tar>] [--no-wasm] [--module <wasm-pack dir>]
  gizmo studio [--port 4174] [--web <gizmos/web>]
  gizmo init --example <name> [--dir <path>] [--git <url>] [--core-path <gizmos/crates/gizmo-core>]
                                (needs a `gizmo` built with `--features examples`)
  gizmo inspect <file.svg>
  gizmo eval <keyframes.json> [--set key=coord[@weight]]... [--between key:from:to:t]...
  gizmo render-svg <base.svg> <keyframes.json> [--set key=coord[@weight]]... -o <out.svg>
  gizmo convert-trace <input.{{raw,csv,psf}}> [-o <out.trace.json>] [--signals s1,s2]
                      [--rename src=id]... [--time-col name] [--t-start val] [--t-end val]
                      [--time-unit s|ms|us|ns|ps] [--max-points N]
                      [--marker id@t[:label]]... [--edge-marker id:sig:rise|fall:thr]...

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
        "editors" => cmd_editors(&args[1..]),
        "init" => cmd_init(&args[1..]),
        "inspect" => cmd_inspect(&args[1..]),
        "generate" => cmd_generate(&args[1..]),
        "eval" => cmd_eval(&args[1..]),
        "render-svg" => cmd_render_svg(&args[1..]),
        "validate" => cmd_validate(&args[1..]),
        "bundle" => cmd_bundle(&args[1..]),
        "dev" => cmd_dev(&args[1..]),
        "studio" => cmd_studio(&args[1..]),
        "convert-trace" => cmd_convert_trace(&args[1..]),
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

/// `gizmo init --example <name> [--dir <path>] [--git <url>] [--core-path <gizmo-core path>]`
fn cmd_init_example(args: &[String]) -> Result<(), String> {
    let Some(name) = args.first() else {
        let names = crate::examples::names();
        return Err(if names.is_empty() {
            "This `gizmo` was built without examples; reinstall it with `--features examples`"
                .into()
        } else {
            format!(
                "Usage: gizmo init --example <name>   (available: {})",
                names.join(", ")
            )
        });
    };
    let mut dir = PathBuf::from(name);
    let mut git_url = DEFAULT_GIT_URL.to_string();
    let mut core_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--dir", Some(v)) => dir = PathBuf::from(v),
            ("--git", Some(v)) => git_url = v.clone(),
            ("--core-path", Some(v)) => core_path = Some(PathBuf::from(v)),
            (other, _) => return Err(format!("Unknown flag `{other}` for `gizmo init --example`")),
        }
        i += 2;
    }
    let crates_dir = core_path.map(|p| p.parent().map(Path::to_path_buf).unwrap_or(p));
    let dep = match &crates_dir {
        Some(c) => crate::examples::GizmosDep::Path(c),
        None => crate::examples::GizmosDep::Git(&git_url),
    };
    let written = crate::examples::scaffold(name, &dir, dep)?;
    println!(
        "Initialized example `{name}` in `{}` ({} files). Next: `gizmo dev {}`",
        dir.display(),
        written.len(),
        dir.display()
    );
    Ok(())
}

fn cmd_init(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("--example") => cmd_init_example(&args[1..]),
        _ => Err("Usage: gizmo init --example <name> [--dir <path>]: start from one of gizmos' example gizmos".into()),
    }
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Usage: gizmo inspect <file.svg>".into());
    }
    let svg_str =
        fs::read_to_string(&args[0]).map_err(|e| format!("Failed to read `{}`: {e}", args[0]))?;
    let rep = inspect_svg(&svg_str)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&rep).map_err(|e| e.to_string())?
    );
    Ok(())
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

/// `gizmo new <slug> [--gizmo <id>] [--dir <project>]`
fn cmd_new(args: &[String]) -> Result<(), String> {
    let usage = || "Usage: gizmo new <slug> [--gizmo <id>] [--dir <project>]".to_string();
    let mut slug = None;
    let mut id = None;
    let mut dir = PathBuf::from(".");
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
            s if !s.starts_with('-') && slug.is_none() => {
                slug = Some(s.to_string());
                i += 1;
            }
            _ => return Err(usage()),
        }
    }
    let slug = slug.ok_or_else(usage)?;
    let doc = packages::new_instance(&dir, &slug, id.as_deref())?;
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

/// Write the editors the packages bring into `<dir>/<editor id>/` (a Studio's build does this next
/// to its module).
fn cmd_editors(args: &[String]) -> Result<(), String> {
    let [dir] = args else {
        return Err("Usage: gizmo editors <dir>".into());
    };
    let dir = PathBuf::from(dir);
    let editors = packages::packages().editors();
    for e in &editors {
        let base = dir.join(e.id);
        if base.exists() {
            fs::remove_dir_all(&base).map_err(|err| format!("{}: {err}", base.display()))?;
        }
        for (path, bytes) in e.files {
            let out = base.join(path);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
            }
            fs::write(&out, bytes).map_err(|err| format!("{}: {err}", out.display()))?;
        }
        println!(
            "{} ({}): {} file(s) in {}",
            e.id,
            e.types.join(", "),
            e.files.len(),
            base.display()
        );
    }
    if editors.is_empty() {
        println!("No editors in this `gizmo`'s packages.");
    }
    Ok(())
}

fn parse_eval_flags(args: &[String]) -> Result<(State, Option<PathBuf>), String> {
    let mut state = State::new();
    let mut out_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--set" | "-s" if i + 1 < args.len() => {
                parse_set_arg(&args[i + 1], &mut state)?;
                i += 2;
            }
            "--between" | "-b" if i + 1 < args.len() => {
                parse_between_arg(&args[i + 1], &mut state)?;
                i += 2;
            }
            "-o" | "--out" if i + 1 < args.len() => {
                out_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return Err(format!("Unknown flag `{other}`")),
        }
    }
    Ok((state, out_path))
}

fn cmd_eval(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("Usage: gizmo eval <keyframes.json> [--set key=coord[@weight]]... [--between key:from:to:t]...".into());
    }
    let kf_str =
        fs::read_to_string(&args[0]).map_err(|e| format!("Failed to read `{}`: {e}", args[0]))?;
    let kf = Keyframes::from_json(&kf_str)?;
    let (state, _out) = parse_eval_flags(&args[1..])?;
    let (_frame, json) = evaluate_to_json(&kf, &state);
    println!("{}", serde_json::to_string_pretty(&json).unwrap());
    Ok(())
}

fn cmd_render_svg(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err(
            "Usage: gizmo render-svg <base.svg> <keyframes.json> [--set key=coord]... -o <out.svg>"
                .into(),
        );
    }
    let svg_str =
        fs::read_to_string(&args[0]).map_err(|e| format!("Failed to read `{}`: {e}", args[0]))?;
    let kf_str =
        fs::read_to_string(&args[1]).map_err(|e| format!("Failed to read `{}`: {e}", args[1]))?;
    let kf = Keyframes::from_json(&kf_str)?;
    let (state, out_path) = parse_eval_flags(&args[2..])?;
    let (frame, _) = evaluate_to_json(&kf, &state);
    let rendered = apply_frame_to_svg(&svg_str, &frame, &kf.format)?;
    if let Some(p) = out_path {
        fs::write(&p, rendered).map_err(|e| format!("Write `{}`: {e}", p.display()))?;
        println!("Rendered {}", p.display());
    } else {
        print!("{rendered}");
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
        println!("Usage: gizmo studio [--port 4174] [--web <gizmos/web>]");
        return Ok(());
    }
    let mut port = 4174u16;
    let mut web = PathBuf::from(crate::studio::DEFAULT_WEB_DIR);
    let mut i = 0;
    while i < args.len() {
        match (args[i].as_str(), args.get(i + 1)) {
            ("--port" | "-p", Some(v)) => {
                port = v.parse().map_err(|_| format!("Invalid port `{v}`"))?;
            }
            ("--web", Some(v)) => web = PathBuf::from(v),
            (other, _) => return Err(format!("Unknown flag `{other}` for `gizmo studio`")),
        }
        i += 2;
    }
    crate::studio::run_studio_server(web, port)
}

fn cmd_convert_trace(args: &[String]) -> Result<(), String> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!(
            "Usage: gizmo convert-trace <input.{{raw,csv,psf}}> [-o <out.trace.json>] \
[--signals s1,s2] [--rename src=id]... [--time-col name] [--t-start val] [--t-end val] \
[--time-unit s|ms|us|ns|ps] [--max-points N] [--marker id@t[:label]]... \
[--edge-marker id:signal:rise|fall:threshold]..."
        );
        return Ok(());
    }
    let input_path = Path::new(&args[0]);
    let mut out_path: Option<PathBuf> = None;
    let mut opts = ConvertOptions {
        time_unit: "s".into(),
        max_points: 2000,
        ..Default::default()
    };

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" if i + 1 < args.len() => {
                out_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--signals" if i + 1 < args.len() => {
                let list: Vec<String> = args[i + 1]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                opts.signals = Some(list);
                i += 2;
            }
            "--rename" if i + 1 < args.len() => {
                let (src, dst) = args[i + 1].split_once('=').ok_or_else(|| {
                    format!("Invalid --rename `{}` (expected src=id)", args[i + 1])
                })?;
                opts.renames
                    .insert(src.trim().to_string(), dst.trim().to_string());
                i += 2;
            }
            "--time-col" if i + 1 < args.len() => {
                opts.time_col = Some(args[i + 1].clone());
                i += 2;
            }
            "--t-start" if i + 1 < args.len() => {
                opts.t_start = Some(
                    args[i + 1]
                        .parse()
                        .map_err(|_| "Invalid --t-start float".to_string())?,
                );
                i += 2;
            }
            "--t-end" if i + 1 < args.len() => {
                opts.t_end = Some(
                    args[i + 1]
                        .parse()
                        .map_err(|_| "Invalid --t-end float".to_string())?,
                );
                i += 2;
            }
            "--time-unit" if i + 1 < args.len() => {
                opts.time_unit = args[i + 1].clone();
                i += 2;
            }
            "--max-points" if i + 1 < args.len() => {
                opts.max_points = args[i + 1]
                    .parse()
                    .map_err(|_| "Invalid --max-points integer".to_string())?;
                i += 2;
            }
            "--marker" if i + 1 < args.len() => {
                let spec = &args[i + 1];
                let (id, rest) = spec
                    .split_once('@')
                    .ok_or_else(|| format!("Invalid --marker `{spec}` (expected id@t[:label])"))?;
                let (t_str, label) = match rest.split_once(':') {
                    Some((t_s, lbl)) => (t_s, lbl.to_string()),
                    None => (rest, id.to_string()),
                };
                let t: f32 = t_str
                    .parse()
                    .map_err(|_| format!("Invalid timestamp `{t_str}` in --marker"))?;
                opts.markers.push(StopMarker::new(id, label, t));
                i += 2;
            }
            "--edge-marker" if i + 1 < args.len() => {
                let parts: Vec<&str> = args[i + 1].splitn(4, ':').collect();
                if parts.len() != 4 {
                    return Err(format!(
                        "Invalid --edge-marker `{}` (expected id:signal:rise|fall:threshold)",
                        args[i + 1]
                    ));
                }
                let direction = match parts[2] {
                    "rise" => EdgeDirection::Rise,
                    "fall" => EdgeDirection::Fall,
                    other => {
                        return Err(format!(
                            "Invalid edge direction `{other}` (expected rise or fall)"
                        ));
                    }
                };
                let threshold: f32 = parts[3]
                    .parse()
                    .map_err(|_| format!("Invalid threshold `{}` in --edge-marker", parts[3]))?;
                opts.edge_markers.push(EdgeMarkerSpec {
                    id: parts[0].to_string(),
                    signal: parts[1].to_string(),
                    direction,
                    threshold,
                });
                i += 2;
            }
            other => return Err(format!("Unknown flag `{other}` for `gizmo convert-trace`")),
        }
    }

    let trace = convert_file(input_path, &opts)?;
    let json = trace.to_json_pretty()? + "\n";

    if let Some(out) = out_path {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&out, json).map_err(|e| format!("Failed to write `{}`: {e}", out.display()))?;
        println!(
            "Converted {} -> {} ({} channels, {} samples, {} markers)",
            input_path.display(),
            out.display(),
            trace.channels.len(),
            trace.times.len(),
            trace.markers.len()
        );
    } else {
        print!("{json}");
    }
    Ok(())
}

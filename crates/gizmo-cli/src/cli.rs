//! The `gizmo` command line (see [`crate::run`]).

use crate::{project, sources};

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gizmo_keyframes::{Keyframes, State};
use gizmo_timeline::StopMarker;

use crate::dev::run_dev_server;
use crate::eval::{evaluate_to_json, parse_between_arg, parse_set_arg};
use crate::project::{
    DEFAULT_GIT_URL, InitOptions, TarBundleOptions, bundle_tar, init_project, run_probe,
};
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
use crate::validate::{validate_project_dir, validate_svg_keyframes_pair};

fn usage() {
    eprintln!(
        r#"gizmo — Authoring CLI, validator, dev server and bundler for gizmos

Usage:
  gizmo init <slug> [--dir <path>] [--mode svg|gpu|hybrid] [--svg <file.svg>]
  gizmo init --example <name> [--dir <path>] [--git <url>] [--core-path <path>]
                                (needs a `gizmo` built with `--features examples`)
                    [--git <url>] [--core-path <path>]
  gizmo inspect <file.svg>
  gizmo generate [project-dir]
  gizmo export-plugins <dir>        (Studio plugin UI → <dir>/<id>/…, for the hosted Studio)
  gizmo eval <keyframes.json> [--set key=coord[@weight]]... [--between key:from:to:t]...
  gizmo render-svg <base.svg> <keyframes.json> [--set key=coord[@weight]]... -o <out.svg>
  gizmo validate [project-dir | <base.svg> <keyframes.json>] [--test] [--json]
  gizmo probe [project-dir] [--ui k=v]... [--action name]... [--step dt] [--steps N]
                            [--view id] [--config file.json] [--keyframes file.json]
                            [--render-svg out.svg --base-svg base.svg]
  gizmo bundle [project-dir] [--tar <file.tar>] [--no-wasm]
  gizmo dev [project-dir] [--port 4173]
  gizmo studio [project-dir] [--port 4174] [--web <gizmos/web>]
  gizmo convert-trace <input.{{raw,csv,psf}}> [-o <out.trace.json>] [--signals s1,s2]
                      [--rename src=id]... [--time-col name] [--t-start val] [--t-end val]
                      [--time-unit s|ms|us|ns|ps] [--max-points N]
                      [--marker id@t[:label]]... [--edge-marker id:sig:rise|fall:thr]...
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

    let result = match args[0].as_str() {
        "init" => cmd_init(&args[1..]),
        "inspect" => cmd_inspect(&args[1..]),
        "generate" => cmd_generate(&args[1..]),
        "export-plugins" => cmd_export_plugins(&args[1..]),
        "eval" => cmd_eval(&args[1..]),
        "render-svg" => cmd_render_svg(&args[1..]),
        "validate" => cmd_validate(&args[1..]),
        "probe" => cmd_probe(&args[1..]),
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
    if args.first().map(String::as_str) == Some("--example") {
        return cmd_init_example(&args[1..]);
    }
    if args.is_empty() {
        return Err("Usage: gizmo init <slug> [--dir <path>] [--mode svg|gpu|hybrid] [--svg <file.svg>] [--git <url>] [--core-path <path>]".into());
    }
    let slug = &args[0];
    let mut dir: Option<PathBuf> = None;
    let mut mode = "svg".to_string();
    let mut git_url = DEFAULT_GIT_URL.to_string();
    let mut core_path: Option<PathBuf> = None;
    let mut import_svg: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" if i + 1 < args.len() => {
                dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--mode" if i + 1 < args.len() => {
                mode = args[i + 1].clone();
                i += 2;
            }
            "--git" if i + 1 < args.len() => {
                git_url = args[i + 1].clone();
                i += 2;
            }
            "--core-path" if i + 1 < args.len() => {
                core_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--svg" if i + 1 < args.len() => {
                import_svg = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return Err(format!("Unknown flag `{other}` for `gizmo init`")),
        }
    }

    let target_dir = dir.unwrap_or_else(|| PathBuf::from(slug));
    let written = init_project(&InitOptions {
        dir: &target_dir,
        slug,
        mode: &mode,
        git_url: &git_url,
        core_path: core_path.as_deref(),
        import_svg: import_svg.as_deref(),
    })?;

    println!(
        "Initialized gizmo `{slug}` ({mode}) in `{}`:",
        target_dir.display()
    );
    for p in written {
        println!("  {}", p.display());
    }
    println!("\nNext steps:");
    println!("  cd {}", target_dir.display());
    println!("  gizmo dev           # live preview of every instance");
    println!("  gizmo validate      # check instances, drawings and keyframes");
    println!("  gizmo probe --step 0.5 --keyframes instances/{slug}/views/main/keyframes.json");
    println!("  gizmo bundle        # {slug}.tar for a site's gizmo folder (or Gizmo Studio)");
    Ok(())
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

/// Write every plugin's Studio UI files to `<dir>/<plugin id>/` (the hosted Studio serves them
/// from `web/studio/plugins/`; `gizmo studio` serves them from the binary).
fn cmd_export_plugins(args: &[String]) -> Result<(), String> {
    let [dir] = args else {
        return Err("Usage: gizmo export-plugins <dir>   (e.g. web/studio/plugins)".into());
    };
    let dir = PathBuf::from(dir);
    let mut n = 0;
    for p in sources::plugins().plugins() {
        let Some(ui) = p.ui() else { continue };
        let pdir = dir.join(p.id());
        if pdir.exists() {
            fs::remove_dir_all(&pdir).map_err(|e| format!("{}: {e}", pdir.display()))?;
        }
        for (path, text) in ui.files {
            let out = pdir.join(path);
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
            n += 1;
        }
    }
    println!("Wrote {n} plugin UI file(s) to {}", dir.display());
    Ok(())
}

/// Rewrite every generated file from its source (`gizmo.json` `sources`).
fn cmd_generate(args: &[String]) -> Result<(), String> {
    let dir = match args {
        [] => PathBuf::from("."),
        [d] if !d.starts_with('-') => PathBuf::from(d),
        _ => return Err("Usage: gizmo generate [project-dir]".into()),
    };
    project::instance_dirs(&dir)?;
    let (written, errors) = sources::sync_project(&dir);
    for p in &written {
        println!("Generated {}", p.display());
    }
    if written.is_empty() && errors.is_empty() {
        println!("Everything is up to date.");
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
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
    let mut run_tests = false;
    let mut json_out = false;
    for a in args {
        match a.as_str() {
            "--test" => run_tests = true,
            "--json" => json_out = true,
            other if other.starts_with('-') => return Err(format!("Unknown flag `{other}`")),
            pos => positional.push(pos),
        }
    }

    let report = if positional.len() == 2 {
        let svg_str = fs::read_to_string(positional[0])
            .map_err(|e| format!("Failed to read `{}`: {e}", positional[0]))?;
        let kf_str = fs::read_to_string(positional[1])
            .map_err(|e| format!("Failed to read `{}`: {e}", positional[1]))?;
        validate_svg_keyframes_pair(positional[0], &svg_str, &kf_str)
    } else {
        let dir = positional
            .first()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        validate_project_dir(&dir, run_tests)
    };

    if json_out {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        println!(
            "Validated {} view(s): {}",
            report.checked_views.len(),
            if report.ok { "OK" } else { "FAILED" }
        );
        for w in &report.warnings {
            println!("  warning: {w}");
        }
        for e in &report.errors {
            println!("  error: {e}");
        }
    }

    if report.ok {
        Ok(())
    } else {
        Err(format!(
            "Validation failed with {} error(s)",
            report.errors.len()
        ))
    }
}

fn cmd_probe(args: &[String]) -> Result<(), String> {
    let mut dir = PathBuf::from(".");
    let mut pass_through: Vec<String> = Vec::new();
    let mut render_svg_out: Option<PathBuf> = None;
    let mut base_svg_path: Option<PathBuf> = None;
    let mut kf_path: Option<PathBuf> = None;

    let mut i = 0;
    if !args.is_empty() && !args[0].starts_with('-') {
        dir = PathBuf::from(&args[0]);
        i = 1;
    }
    while i < args.len() {
        match args[i].as_str() {
            "--dir" | "-d" if i + 1 < args.len() => {
                dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--render-svg" if i + 1 < args.len() => {
                render_svg_out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--base-svg" if i + 1 < args.len() => {
                base_svg_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--keyframes" if i + 1 < args.len() => {
                kf_path = Some(PathBuf::from(&args[i + 1]));
                pass_through.push("--keyframes".into());
                pass_through.push(args[i + 1].clone());
                i += 2;
            }
            other => {
                pass_through.push(other.to_string());
                i += 1;
            }
        }
    }

    let stdout = run_probe(&dir, &pass_through)?;
    print!("{stdout}");

    if let Some(out_svg) = render_svg_out {
        let base_p = base_svg_path
            .ok_or_else(|| "`--render-svg` requires `--base-svg <file.svg>`".to_string())?;
        let kf_p = kf_path
            .ok_or_else(|| "`--render-svg` requires `--keyframes <file.json>`".to_string())?;
        let svg_str = fs::read_to_string(&base_p).map_err(|e| e.to_string())?;
        let kf_str = fs::read_to_string(&kf_p).map_err(|e| e.to_string())?;
        let kf = Keyframes::from_json(&kf_str)?;
        let parsed: serde_json::Value =
            serde_json::from_str(&stdout).map_err(|e| format!("Invalid probe JSON: {e}"))?;
        let mut st = State::new();
        if let Some(arr) = parsed.get("state").and_then(|v| v.as_array()) {
            for entry in arr {
                let w = entry.get("weight").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                if let (Some(k), Some(c)) = (
                    entry.get("key").and_then(|v| v.as_str()),
                    entry.get("coord").and_then(|v| v.as_f64()),
                ) {
                    st.set_weighted(k, c as f32, w);
                } else if let (Some(k), Some(from), Some(to), Some(t)) = (
                    entry.get("key").and_then(|v| v.as_str()),
                    entry.get("from").and_then(|v| v.as_str()),
                    entry.get("to").and_then(|v| v.as_str()),
                    entry.get("t").and_then(|v| v.as_f64()),
                ) {
                    st.between_weighted(k, from, to, t as f32, w);
                }
            }
        }
        let (frame, _) = evaluate_to_json(&kf, &st);
        let rendered = apply_frame_to_svg(&svg_str, &frame, &kf.format)?;
        fs::write(&out_svg, rendered).map_err(|e| e.to_string())?;
        eprintln!("Rendered snapshot to {}", out_svg.display());
    }

    Ok(())
}

fn cmd_bundle(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!("Usage: gizmo bundle [project-dir] [--tar <file.tar>] [--no-wasm]");
        return Ok(());
    }
    let mut dir = PathBuf::from(".");
    let mut tar_path: Option<PathBuf> = None;
    let mut skip_wasm = false;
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
    let bytes = bundle_tar(&dir, &tar_path, &TarBundleOptions { skip_wasm })?;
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
        println!("Usage: gizmo studio [project-dir] [--port 4174] [--web <gizmos/web>]");
        return Ok(());
    }
    let mut dir = PathBuf::from(".");
    let mut port = 4174u16;
    let mut web = PathBuf::from(crate::studio::DEFAULT_WEB_DIR);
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
            "--web" if i + 1 < args.len() => {
                web = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            other => return Err(format!("Unknown flag `{other}` for `gizmo studio`")),
        }
    }
    crate::studio::run_studio_server(dir, web, port)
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

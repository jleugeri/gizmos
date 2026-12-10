//! Package instances (docs/packages.md): `instances/<slug>/instance.json`, its `assets/`, and the
//! `generated/` files the package derives from them.
//!
//! ```text
//! <project>/instances/<slug>/instance.json          the instance document ("gizmo": "<id>@<version>")
//! <project>/instances/<slug>/assets/…               files the document references (traces, …)
//! <project>/instances/<slug>/generated/…            written by `gizmo generate`, never edited
//! <project>/instances/<slug>/generated/provenance.json
//! ```
//!
//! This `gizmo` knows the packages compiled into it ([`set_packages`]). A gizmo's own repository
//! has a `gizmo` of its own (`src/bin/gizmo.rs`, calling `gizmo_cli::run_with_packages`); any
//! `gizmo` run on that repository hands the command to it ([`delegate`]).

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

use gizmo_package::instance::{DOCUMENT, GENERATED_DIR, PROVENANCE};
use gizmo_package::{Instance, Issue, Packages, Provenance, Severity};

/// The page runtime, as of the gizmos this `gizmo` was built from (bundles and `gizmo dev`).
pub const EMBEDDED_GIZMO_CSS: &str = include_str!("../../../web/gizmo.css");
pub const EMBEDDED_GIZMO_HOST_JS: &str = include_str!("../../../web/gizmo-host.js");

/// Instance slugs: a lowercase letter, then lowercase letters, digits and hyphens.
pub fn validate_slug(slug: &str) -> Result<(), String> {
    let bytes = slug.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_lowercase) {
        return Err(format!("Slug `{slug}` must start with a lowercase letter"));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(format!(
            "Slug `{slug}` may only contain lowercase letters, digits, and hyphens"
        ));
    }
    Ok(())
}

static PACKAGES: OnceLock<Packages> = OnceLock::new();

/// The packages compiled into this `gizmo` (none unless [`set_packages`] came first).
pub fn packages() -> &'static Packages {
    PACKAGES.get_or_init(Packages::new)
}

/// Use `ps` as this `gizmo`'s packages (before anything reads them).
pub fn set_packages(ps: Packages) {
    let _ = PACKAGES.set(ps);
}

/// Folder of a project's assets inside an instance.
pub(crate) const ASSETS_DIR: &str = "assets";
/// Set in the environment of a delegated `gizmo`, so it does not delegate again.
const DELEGATED_ENV: &str = "GIZMO_DELEGATED";

/// Package instance folders of a project (`instances/<slug>/instance.json`, sorted), or `dir`
/// itself when it is one. Empty when there are none.
pub fn instance_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    if dir.join(DOCUMENT).is_file() {
        let slug = dir
            .canonicalize()
            .ok()
            .and_then(|c| c.file_name().and_then(|n| n.to_str()).map(String::from))
            .unwrap_or_else(|| "instance".into());
        return vec![(slug, dir.to_path_buf())];
    }
    let mut out: Vec<(String, PathBuf)> = fs::read_dir(dir.join("instances"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(DOCUMENT).is_file())
        .filter_map(|p| Some((p.file_name()?.to_str()?.to_string(), p.clone())))
        .collect();
    out.sort();
    out
}

/// The instance in `dir`: its document and every file under `assets/`.
pub fn load(dir: &Path) -> Result<Instance, String> {
    let path = dir.join(DOCUMENT);
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut inst =
        Instance::parse(&text).map_err(|i| format!("{}: {}", path.display(), i.message))?;
    let mut files = Vec::new();
    collect_files(&dir.join(ASSETS_DIR), &mut files);
    for f in files {
        let rel = f
            .strip_prefix(dir)
            .map_err(|e| e.to_string())?
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        let bytes = fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        inst.assets.insert(rel, bytes);
    }
    Ok(inst)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// `instances/<slug>/instance.json#/network/0: message`, as `gizmo validate` prints issues.
fn located(dir: &Path, issue: &Issue) -> String {
    let doc = dir.join(DOCUMENT);
    if issue.at.is_empty() {
        format!("{}: {}", doc.display(), issue.message)
    } else {
        format!("{}#{}: {}", doc.display(), issue.at, issue.message)
    }
}

/// What `gizmo validate` found in a project's package instances.
#[derive(Default)]
pub struct Report {
    pub checked: usize,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Validate every package instance of `dir` with its package, and check its generated files.
pub fn validate(dir: &Path) -> Report {
    let mut r = Report::default();
    for (_, d) in instance_dirs(dir) {
        r.checked += 1;
        let inst = match load(&d) {
            Ok(i) => i,
            Err(e) => {
                r.errors.push(e);
                continue;
            }
        };
        let pkg = match packages().for_instance(&inst) {
            Ok(p) => p,
            Err(issues) => {
                for i in issues {
                    r.errors
                        .push(format!("{}{}", located(&d, &i), missing_package_hint()));
                }
                continue;
            }
        };
        let issues = pkg.validate(&inst);
        for i in &issues {
            match i.severity {
                Severity::Error => r.errors.push(located(&d, i)),
                Severity::Warning => r.warnings.push(located(&d, i)),
            }
        }
        let gen_dir = d.join(GENERATED_DIR);
        match fs::read_to_string(gen_dir.join(PROVENANCE)) {
            Err(_) => r.warnings.push(format!(
                "{}: not generated yet (run `gizmo generate`)",
                gen_dir.display()
            )),
            Ok(text) => match serde_json::from_str::<Provenance>(&text) {
                Ok(p) if p.is_stale(&inst) => r.warnings.push(format!(
                    "{}: stale, the instance changed since (run `gizmo generate`)",
                    gen_dir.display()
                )),
                Ok(_) => {}
                Err(e) => r
                    .errors
                    .push(format!("{}: {e}", gen_dir.join(PROVENANCE).display())),
            },
        }
    }
    r
}

fn missing_package_hint() -> String {
    let ids: Vec<String> = packages().manifests().into_iter().map(|m| m.id).collect();
    if ids.is_empty() {
        " (this `gizmo` has no packages; run the gizmo's own, `cargo run --bin gizmo -- …`)".into()
    } else {
        format!(" (this `gizmo` has: {})", ids.join(", "))
    }
}

/// Write the generated files of every package instance of `dir`; returns the folders written.
pub fn generate(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    let mut errors = Vec::new();
    for (_, d) in instance_dirs(dir) {
        match generate_one(&d) {
            Ok(p) => written.push(p),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        Ok(written)
    } else {
        Err(errors.join("\n"))
    }
}

pub(crate) fn generate_one(dir: &Path) -> Result<PathBuf, String> {
    let inst = load(dir)?;
    let pkg = packages().for_instance(&inst).map_err(|issues| {
        issues
            .iter()
            .map(|i| located(dir, i))
            .collect::<Vec<_>>()
            .join("\n")
            + &missing_package_hint()
    })?;
    let files = pkg
        .generate(&inst)
        .map_err(|issues| {
            issues
                .iter()
                .map(|i| located(dir, i))
                .collect::<Vec<_>>()
                .join("\n")
        })?
        .into_files();
    let out = dir.join(GENERATED_DIR);
    for path in files.keys() {
        if !safe_path(path) {
            return Err(format!(
                "{}: the package generated `{path}`, outside generated/",
                dir.display()
            ));
        }
    }
    if out.exists() {
        fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    for (path, bytes) in files {
        let p = out.join(&path);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(out)
}

fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// A new instance `slug` of package `id` (the only one if `None`) in `dir`
/// (`instances/<slug>/instance.json`): empty, or one of the package's examples (`Some("")`: its
/// first).
pub fn new_instance(
    dir: &Path,
    slug: &str,
    id: Option<&str>,
    example: Option<&str>,
) -> Result<PathBuf, String> {
    validate_slug(slug)?;
    let ids: Vec<String> = packages().manifests().into_iter().map(|m| m.id).collect();
    let id = match (id, ids.as_slice()) {
        (Some(id), _) => id.to_string(),
        (None, [only]) => only.clone(),
        (None, []) => {
            return Err(format!(
                "this `gizmo` has no packages{}",
                missing_package_hint()
            ));
        }
        (None, _) => {
            return Err(format!(
                "which gizmo? --gizmo <id> (one of: {})",
                ids.join(", ")
            ));
        }
    };
    let pkg = packages()
        .get(&id)
        .ok_or_else(|| format!("no package `{id}`{}", missing_package_hint()))?;
    let inst = match example {
        None => pkg.blank(),
        Some("") => pkg.demo().ok_or_else(|| format!("`{id}` has no example"))?,
        Some(e) => pkg.example(e).ok_or_else(|| {
            let ids: Vec<String> = pkg.manifest().examples.into_iter().map(|e| e.id).collect();
            format!("`{id}` has no example `{e}` (it has: {})", ids.join(", "))
        })?,
    };
    let inst_dir = dir.join("instances").join(slug);
    let doc = inst_dir.join(DOCUMENT);
    if doc.exists() {
        return Err(format!("{} already exists", doc.display()));
    }
    fs::create_dir_all(&inst_dir).map_err(|e| format!("{}: {e}", inst_dir.display()))?;
    let mut text = serde_json::to_string_pretty(&inst.doc).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(&doc, text).map_err(|e| format!("{}: {e}", doc.display()))?;
    for (path, bytes) in &inst.assets {
        let p = inst_dir.join(path);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(doc)
}

/// The packages of this `gizmo`, one line each (or the manifests as JSON).
pub fn list(json: bool) -> String {
    let ms = packages().manifests();
    if json {
        return serde_json::to_string_pretty(&ms).unwrap();
    }
    if ms.is_empty() {
        return "No packages in this `gizmo`.".into();
    }
    ms.iter()
        .map(|m| {
            let blocks: Vec<String> = m
                .blocks
                .iter()
                .map(|b| format!("{} ({})", b.at, b.ty))
                .collect();
            format!(
                "{}@{}  {}\n  blocks: {}",
                m.id,
                m.version,
                m.label,
                blocks.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// If the project of this command has its own `gizmo` (`src/bin/gizmo.rs`) and this is not it,
/// run the command with that one instead (`cargo run --bin gizmo`), returning its exit code.
pub fn delegate(args: &[String]) -> Option<ExitCode> {
    if std::env::var_os(DELEGATED_ENV).is_some() {
        return None;
    }
    if !matches!(
        args.first()?.as_str(),
        "validate" | "generate" | "new" | "packages" | "bundle" | "dev"
    ) {
        return None;
    }
    let dir = project_dir(args);
    let manifest = dir.join("Cargo.toml");
    if !dir.join("src/bin/gizmo.rs").is_file() || !manifest.is_file() {
        return None;
    }
    // Already the project's own (built into its target folder, e.g. by `cargo run`).
    let built_here = match (
        std::env::current_exe().and_then(|e| e.canonicalize()),
        dir.canonicalize(),
    ) {
        (Ok(exe), Ok(d)) => exe.starts_with(d),
        _ => false,
    };
    if built_here {
        return None;
    }
    eprintln!(
        "Using the project's own gizmo (cargo run --bin gizmo in {})",
        dir.display()
    );
    let status = Command::new("cargo")
        .args(["run", "--quiet", "--bin", "gizmo", "--manifest-path"])
        .arg(&manifest)
        .arg("--")
        .args(args)
        .env(DELEGATED_ENV, "1")
        .status();
    Some(match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(1, 255) as u8),
        Err(e) => {
            eprintln!("error: cargo: {e}");
            ExitCode::FAILURE
        }
    })
}

/// The project folder a command works on: its first argument that is not a flag (or a flag's
/// value), else the current folder. `new <slug>` takes `--dir`.
fn project_dir(args: &[String]) -> PathBuf {
    let rest = &args[1..];
    if args[0] == "new" {
        return rest
            .windows(2)
            .find(|w| w[0] == "--dir")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| PathBuf::from("."));
    }
    // `validate <svg> <keyframes>` is about two files, not a project.
    let mut positional: Vec<&String> = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if matches!(a.as_str(), "--tar" | "-t" | "--module" | "--port" | "-p") {
            it.next();
        } else if !a.starts_with('-') {
            positional.push(a);
        }
    }
    match positional.as_slice() {
        [d] => PathBuf::from(d),
        _ => PathBuf::from("."),
    }
}

/// wasm-pack's `--out-name` for a package module: `package.js` and `package_bg.wasm`, the names
/// a bundle's `packages/<id>/` and the page runtime expect.
pub const MODULE_NAME: &str = "package";
/// The generated folder's name (for watchers that must ignore it).
pub const GENERATED: &str = GENERATED_DIR;
/// Where `gizmo dev` builds the module.
pub const DEV_MODULE_DIR: &str = ".gizmo-preview-pkg";

/// Build the project's package module with wasm-pack into `out_dir` (`package.js`,
/// `package_bg.wasm`); `release` also runs wasm-opt when it is installed.
pub fn build_module(dir: &Path, out_dir: &Path, release: bool) -> Result<u128, String> {
    if !dir.join("Cargo.toml").is_file() {
        return Err(format!(
            "{}: no Cargo.toml, so no package module to build",
            dir.display()
        ));
    }
    let t0 = std::time::Instant::now();
    let out = Command::new("wasm-pack")
        .args([
            "build",
            "--target",
            "web",
            if release { "--release" } else { "--dev" },
            "--out-name",
            MODULE_NAME,
            "--out-dir",
        ])
        .arg(out_dir)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("Failed to invoke `wasm-pack`: {e} (is wasm-pack installed?)"))?;
    if !out.status.success() {
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        return Err(text.trim().to_string());
    }
    if release {
        let wasm = out_dir.join(format!("{MODULE_NAME}_bg.wasm"));
        let _ = Command::new("wasm-opt")
            .args([
                "-Oz",
                "--enable-bulk-memory",
                "--enable-nontrapping-float-to-int",
                "--enable-sign-ext",
                "--enable-mutable-globals",
                "--enable-reference-types",
                "--enable-multivalue",
                "-o",
            ])
            .arg(&wasm)
            .arg(&wasm)
            .status();
    }
    Ok(t0.elapsed().as_millis())
}

/// The module files of a wasm-pack output folder: its `.js` entry and `_bg.wasm`, as
/// `package.js` / `package_bg.wasm` (a re-exporting `package.js` when the names differ).
/// Files of a bundle: path and bytes.
type Files = Vec<(String, Vec<u8>)>;

/// A wasm-pack output folder's module: its name and its two files (`<name>.js`, `<name>_bg.wasm`).
fn module_entries(pkg_dir: &Path) -> Result<(String, Files), String> {
    let wasm = fs::read_dir(pkg_dir)
        .map_err(|e| format!("{}: {e}", pkg_dir.display()))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().ends_with("_bg.wasm"))
        .ok_or_else(|| format!("{}: no *_bg.wasm", pkg_dir.display()))?;
    let name = wasm
        .file_name()
        .unwrap()
        .to_string_lossy()
        .trim_end_matches("_bg.wasm")
        .to_string();
    let js = pkg_dir.join(format!("{name}.js"));
    let read = |p: &Path| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let files = vec![
        (format!("{name}.js"), read(&js)?),
        (format!("{name}_bg.wasm"), read(&wasm)?),
    ];
    Ok((name, files))
}

/// `packages/<id>/package.js` of a bundle: the module, shipped once in `modules/<name>/`.
pub fn package_shim(module: &str) -> String {
    let js = format!("../../modules/{module}/{module}.js");
    format!("export * from '{js}';\nexport {{ default }} from '{js}';\n")
}

/// A page showing every instance (`index.html` of a bundle and of `gizmo dev`).
pub fn index_html(slugs: &[String], extra: &str) -> String {
    let figs: String = slugs
        .iter()
        .map(|s| format!("  <figure class=\"gizmo\" data-gizmo-src=\"instances/{s}/\"></figure>\n"))
        .collect();
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>Gizmos</title>\n  \
         <link rel=\"stylesheet\" href=\"gizmo.css\">\n  <script type=\"module\" src=\"gizmo-host.js\"></script>\n\
         </head>\n<body>\n{figs}{extra}</body>\n</html>\n"
    )
}

/// How `gizmo bundle` gets the package module.
pub enum ModuleSource {
    /// Build the project's with wasm-pack.
    Build,
    /// A wasm-pack output folder (e.g. a Studio's `web/engines/studio/pkg`).
    Dir(PathBuf),
    /// None: instances, generated files and runtime only.
    Skip,
}

/// A bundle of the package instances in `dir`: `instances/<slug>/{instance.json, assets,
/// generated}`, the package module once (`modules/<name>/`) with a `packages/<id>/package.js`
/// for each package that points to it, `gizmo-host.js`, `gizmo.css`, `index.html` (the layout
/// Studio exports).
pub fn bundle(dir: &Path, module: &ModuleSource) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut entries = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut slugs = Vec::new();
    for (slug, d) in instance_dirs(dir) {
        let inst = load(&d)?;
        let pkg = packages().for_instance(&inst).map_err(|issues| {
            issues
                .iter()
                .map(|i| located(&d, i))
                .collect::<Vec<_>>()
                .join("\n")
                + &missing_package_hint()
        })?;
        let files = pkg
            .generate(&inst)
            .map_err(|issues| {
                issues
                    .iter()
                    .map(|i| located(&d, i))
                    .collect::<Vec<_>>()
                    .join("\n")
            })?
            .into_files();
        ids.insert(pkg.manifest().id);
        let pre = format!("instances/{slug}");
        let mut doc = serde_json::to_string_pretty(&inst.doc).map_err(|e| e.to_string())?;
        doc.push('\n');
        entries.push((format!("{pre}/{DOCUMENT}"), doc.into_bytes()));
        for (p, b) in &inst.assets {
            entries.push((format!("{pre}/{p}"), b.clone()));
        }
        for (p, b) in files {
            entries.push((format!("{pre}/{GENERATED_DIR}/{p}"), b));
        }
        slugs.push(slug);
    }
    if slugs.is_empty() {
        return Err(format!(
            "{}: no package instances (instances/<slug>/{DOCUMENT})",
            dir.display()
        ));
    }
    let tmp = std::env::temp_dir().join(format!("gizmo-bundle-module-{}", std::process::id()));
    let module_dir = match module {
        ModuleSource::Build => {
            let _ = fs::remove_dir_all(&tmp);
            build_module(dir, &tmp, true)?;
            Some(tmp.clone())
        }
        ModuleSource::Dir(d) => Some(d.clone()),
        ModuleSource::Skip => None,
    };
    if let Some(md) = &module_dir {
        let module = module_entries(md);
        let _ = fs::remove_dir_all(&tmp);
        let (name, files) = module?;
        for (file, b) in files {
            entries.push((format!("modules/{name}/{file}"), b));
        }
        for id in &ids {
            entries.push((
                format!("packages/{id}/{MODULE_NAME}.js"),
                package_shim(&name).into_bytes(),
            ));
        }
    }
    entries.push((
        "gizmo-host.js".into(),
        EMBEDDED_GIZMO_HOST_JS.as_bytes().to_vec(),
    ));
    entries.push(("gizmo.css".into(), EMBEDDED_GIZMO_CSS.as_bytes().to_vec()));
    entries.push(("index.html".into(), index_html(&slugs, "").into_bytes()));
    Ok(entries)
}

/// Regenerate every package instance of `dir`. After a change to the Rust code, this `gizmo`'s
/// packages are stale: then `rust_changed` runs the project's own `gizmo` (rebuilt by cargo).
pub fn regenerate(dir: &Path, rust_changed: bool) -> Result<(), String> {
    if rust_changed && dir.join("src/bin/gizmo.rs").is_file() {
        let out = Command::new("cargo")
            .args(["run", "--quiet", "--bin", "gizmo", "--manifest-path"])
            .arg(dir.join("Cargo.toml"))
            .arg("--")
            .arg("generate")
            .arg(dir)
            .env(DELEGATED_ENV, "1")
            .output()
            .map_err(|e| format!("cargo: {e}"))?;
        return if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{}{}",
                String::from_utf8_lossy(&out.stderr),
                String::from_utf8_lossy(&out.stdout)
            ))
        };
    }
    generate(dir).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gizmo-packages-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn new_validate_generate_bundle() {
        set_packages({
            let mut p = Packages::new();
            p.add(gizmo_player::package::inspector());
            p
        });
        let d = project("bundle");
        new_instance(&d, "empty", None, None).unwrap();
        let r = validate(&d);
        assert!(
            r.errors.iter().any(|e| e.contains("missing")),
            "{:?}",
            r.errors
        );
        fs::remove_dir_all(d.join("instances/empty")).unwrap();
        new_instance(&d, "lamp", None, Some("")).unwrap();
        assert!(
            new_instance(&d, "lamp", None, Some(""))
                .unwrap_err()
                .contains("already exists")
        );
        let r = validate(&d);
        assert_eq!((r.checked, r.errors.len()), (1, 0));
        assert!(r.warnings[0].contains("not generated yet"));
        generate(&d).unwrap();
        assert!(validate(&d).warnings.is_empty());

        let entries = bundle(&d, &ModuleSource::Skip).unwrap();
        let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        for want in [
            "instances/lamp/instance.json",
            "instances/lamp/generated/views/schema/view.svg",
            "instances/lamp/generated/views/nav/controls.json",
            "instances/lamp/generated/provenance.json",
            "gizmo-host.js",
            "index.html",
        ] {
            assert!(names.contains(&want), "{want} missing from {names:?}");
        }

        // The module is shipped once; each package's `package.js` re-exports it.
        let m = d.join("pkg");
        fs::create_dir_all(&m).unwrap();
        fs::write(m.join("lamp.js"), "export default 1;").unwrap();
        fs::write(m.join("lamp_bg.wasm"), b"\0asm").unwrap();
        let entries = bundle(&d, &ModuleSource::Dir(m)).unwrap();
        let shim = entries
            .iter()
            .find(|(n, _)| n == "packages/keyframe-inspector/package.js")
            .unwrap();
        assert!(String::from_utf8_lossy(&shim.1).contains("../../modules/lamp/lamp.js"));
        assert!(
            entries
                .iter()
                .any(|(n, _)| n == "modules/lamp/lamp_bg.wasm")
        );
        assert!(
            !entries
                .iter()
                .any(|(n, _)| n.starts_with("packages/") && n.ends_with(".wasm"))
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn project_dir_skips_flag_values() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            project_dir(&args(&["bundle", "--tar", "x.tar"])),
            PathBuf::from(".")
        );
        assert_eq!(
            project_dir(&args(&["dev", "repo", "--port", "4000"])),
            PathBuf::from("repo")
        );
        assert_eq!(
            project_dir(&args(&["new", "a", "--dir", "repo"])),
            PathBuf::from("repo")
        );
    }
}

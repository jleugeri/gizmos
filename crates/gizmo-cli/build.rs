//! With feature `examples`: embed gizmos' example projects (`examples/<name>/`) so that
//! `gizmo init --example <name>` can scaffold them. Without it, nothing is embedded.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const SKIP: &[&str] = &["target", ".gizmo-preview-pkg", "Cargo.lock", ".DS_Store"];

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy();
        if SKIP.contains(&name.as_ref()) {
            continue;
        }
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut code = String::from(
        "/// (path in the project, contents)\npub type File = (&'static str, &'static [u8]);\n/// (example name, its files)\npub const EXAMPLES: &[(&str, &[File])] = &[\n",
    );
    if env::var_os("CARGO_FEATURE_EXAMPLES").is_some() {
        let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../examples");
        println!("cargo:rerun-if-changed={}", root.display());
        let mut dirs: Vec<_> = fs::read_dir(&root)
            .expect("examples/ next to crates/ (feature `examples` needs the gizmos repository)")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("Cargo.toml").is_file())
            .collect();
        dirs.sort();
        for d in dirs {
            let name = d.file_name().unwrap().to_string_lossy().into_owned();
            let mut list = Vec::new();
            files(&d, &mut list);
            writeln!(code, "    ({name:?}, &[").unwrap();
            for f in list {
                println!("cargo:rerun-if-changed={}", f.display());
                let rel = f
                    .strip_prefix(&d)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let abs = fs::canonicalize(&f).unwrap();
                writeln!(
                    code,
                    "        ({rel:?}, include_bytes!({:?})),",
                    abs.display().to_string()
                )
                .unwrap();
            }
            code.push_str("    ]),\n");
        }
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var("OUT_DIR").unwrap()).join("examples.rs"),
        code,
    )
    .unwrap();
}

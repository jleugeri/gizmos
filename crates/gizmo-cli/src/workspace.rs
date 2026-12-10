//! The instances `gizmo mcp` and `gizmo studio <folder>` work on: a project's instance folders,
//! held in memory with an undo history each, written back (document, assets, `generated/`) on
//! every change. A version counter tells the open Studio page what changed. Changes made to the
//! folders by others (an editor, a script, git) are read back in before each use: a changed
//! folder is reloaded (one undo step), a new one appears, a removed one goes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gizmo_package::Instance;
use gizmo_package::instance::DOCUMENT;
use serde_json::Value;

use crate::packages::{self, ASSETS_DIR};

const UNDO_DEPTH: usize = 64;

pub struct Entry {
    pub dir: PathBuf,
    pub inst: Instance,
    /// The workspace version of its last change.
    pub version: u64,
    undo: Vec<Instance>,
    redo: Vec<Instance>,
    /// The folder as last read or written (see [`stamp`]).
    stamp: Stamp,
}

/// What a folder holds, cheaply: size and modification time of `instance.json` and each asset.
type Stamp = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn stamp(dir: &Path) -> Stamp {
    let mut files = vec![dir.join(DOCUMENT)];
    collect(&dir.join(ASSETS_DIR), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|f| {
            let m = fs::metadata(&f).ok();
            let len = m.as_ref().map_or(u64::MAX, |m| m.len());
            let at = m.and_then(|m| m.modified().ok());
            (f, len, at)
        })
        .collect()
}

impl Entry {
    fn new(dir: PathBuf, inst: Instance, version: u64) -> Self {
        let stamp = stamp(&dir);
        Self {
            dir,
            inst,
            version,
            undo: Vec::new(),
            redo: Vec::new(),
            stamp,
        }
    }
}

pub struct Workspace {
    pub root: PathBuf,
    inner: Mutex<(u64, BTreeMap<String, Entry>)>,
    bumped: Condvar,
}

impl Workspace {
    /// The instances of the project in `root` (or `root` itself, if it is one).
    pub fn open(root: &Path) -> Result<Self, String> {
        let mut map = BTreeMap::new();
        for (slug, dir) in packages::instance_dirs(root) {
            let inst = packages::load(&dir)?;
            map.insert(slug, Entry::new(dir, inst, 0));
        }
        Ok(Self {
            root: root.to_path_buf(),
            inner: Mutex::new((0, map)),
            bumped: Condvar::new(),
        })
    }

    /// The instances, after reading back what changed on disk.
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, BTreeMap<String, Entry>)> {
        let mut g = self.inner.lock().unwrap();
        if self.sync(&mut g) {
            self.bumped.notify_all();
        }
        g
    }

    /// Read back folders changed, added or removed on disk; whether anything changed.
    fn sync(&self, g: &mut (u64, BTreeMap<String, Entry>)) -> bool {
        let mut changed = false;
        let dirs: BTreeMap<String, PathBuf> =
            packages::instance_dirs(&self.root).into_iter().collect();
        let gone: Vec<String> =
            g.1.keys()
                .filter(|s| !dirs.contains_key(*s))
                .cloned()
                .collect();
        for s in gone {
            g.1.remove(&s);
            changed = true;
        }
        for (slug, dir) in dirs {
            match g.1.get_mut(&slug) {
                Some(e) => {
                    let now = stamp(&e.dir);
                    if now == e.stamp {
                        continue;
                    }
                    // Half-written or broken: try again next time.
                    let Ok(inst) = packages::load(&e.dir) else {
                        continue;
                    };
                    e.stamp = now;
                    if inst != e.inst {
                        e.undo.push(std::mem::replace(&mut e.inst, inst));
                        if e.undo.len() > UNDO_DEPTH {
                            e.undo.remove(0);
                        }
                        e.redo.clear();
                        g.0 += 1;
                        e.version = g.0;
                        let _ = packages::generate_one(&e.dir);
                        changed = true;
                    }
                }
                None => {
                    let Ok(inst) = packages::load(&dir) else {
                        continue;
                    };
                    g.0 += 1;
                    g.1.insert(slug, Entry::new(dir, inst, g.0));
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn version(&self) -> u64 {
        self.lock().0
    }

    /// Wait until the version passes `since` (or `timeout`); returns the version. Looks at the
    /// folders once a second meanwhile.
    pub fn wait(&self, since: u64, timeout: Duration) -> u64 {
        let end = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if g.0 > since || left.is_zero() {
                return g.0;
            }
            g = self
                .bumped
                .wait_timeout_while(g, left.min(Duration::from_secs(1)), |g| g.0 <= since)
                .unwrap()
                .0;
            if self.sync(&mut g) {
                self.bumped.notify_all();
            }
        }
    }

    /// Slugs with their gizmo id and version.
    pub fn list(&self) -> Vec<(String, String, u64)> {
        let g = self.lock();
        g.1.iter()
            .map(|(s, e)| {
                let id = e
                    .inst
                    .doc
                    .get("gizmo")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                (s.clone(), id, e.version)
            })
            .collect()
    }

    pub fn get(&self, slug: &str) -> Result<(Instance, u64), String> {
        let g = self.lock();
        g.1.get(slug)
            .map(|e| (e.inst.clone(), e.version))
            .ok_or_else(|| self.unknown(&g.1, slug))
    }

    fn unknown(&self, map: &BTreeMap<String, Entry>, slug: &str) -> String {
        let all: Vec<&str> = map.keys().map(String::as_str).collect();
        format!(
            "no instance `{slug}` (there are: {})",
            if all.is_empty() {
                "none".into()
            } else {
                all.join(", ")
            }
        )
    }

    /// Change instance `slug` with `f` (one undo step), then save it. `f`'s error leaves it as it
    /// was.
    pub fn change<T>(
        &self,
        slug: &str,
        f: impl FnOnce(&mut Instance) -> Result<T, String>,
    ) -> Result<(T, u64), String> {
        let mut g = self.lock();
        let unknown = self.unknown(&g.1, slug);
        let g = &mut *g;
        let e = g.1.get_mut(slug).ok_or(unknown)?;
        let mut next = e.inst.clone();
        let out = f(&mut next)?;
        if next == e.inst {
            return Ok((out, e.version));
        }
        let before = std::mem::replace(&mut e.inst, next);
        e.undo.push(before);
        if e.undo.len() > UNDO_DEPTH {
            e.undo.remove(0);
        }
        e.redo.clear();
        g.0 += 1;
        e.version = g.0;
        let v = g.0;
        save(e)?;
        e.stamp = stamp(&e.dir);
        self.bumped.notify_all();
        Ok((out, v))
    }

    /// Undo (`redo == false`) or redo the last change of `slug`.
    pub fn step(&self, slug: &str, redo: bool) -> Result<u64, String> {
        let mut g = self.lock();
        let unknown = self.unknown(&g.1, slug);
        let g = &mut *g;
        let e = g.1.get_mut(slug).ok_or(unknown)?;
        let (from, to) = if redo {
            (&mut e.redo, &mut e.undo)
        } else {
            (&mut e.undo, &mut e.redo)
        };
        let prev = from.pop().ok_or(if redo {
            "nothing to redo"
        } else {
            "nothing to undo"
        })?;
        to.push(std::mem::replace(&mut e.inst, prev));
        g.0 += 1;
        e.version = g.0;
        save(e)?;
        e.stamp = stamp(&e.dir);
        self.bumped.notify_all();
        Ok(g.0)
    }

    /// The page's version of instance `slug` (one undo step); a new slug is a new instance.
    pub fn put(&self, slug: &str, inst: Instance) -> Result<u64, String> {
        if self.get(slug).is_ok() {
            return self
                .change(slug, |i| {
                    *i = inst;
                    Ok(())
                })
                .map(|(_, v)| v);
        }
        let dir = self.base().join("instances").join(slug);
        let mut g = self.lock();
        g.0 += 1;
        let mut e = Entry::new(dir, inst, g.0);
        save(&e)?;
        e.stamp = stamp(&e.dir);
        g.1.insert(slug.to_string(), e);
        self.bumped.notify_all();
        Ok(g.0)
    }

    /// The project folder new instances go into (`<base>/instances/<slug>`).
    fn base(&self) -> PathBuf {
        if self.root.join(DOCUMENT).is_file() {
            self.root
                .parent()
                .and_then(Path::parent)
                .unwrap_or(&self.root)
                .to_path_buf()
        } else {
            self.root.clone()
        }
    }

    /// Remove instance `slug`: its folder goes to the system Trash (recoverable there; not an undo
    /// step). Returns the new version and where the folder went.
    pub fn remove(&self, slug: &str) -> Result<(u64, PathBuf), String> {
        let mut g = self.lock();
        let e = g.1.get(slug).ok_or_else(|| format!("no instance {slug}"))?;
        let to = to_trash(&e.dir, &self.base())?;
        g.1.remove(slug);
        g.0 += 1;
        self.bumped.notify_all();
        Ok((g.0, to))
    }

    /// A new instance `slug` of gizmo `id` (its example if `example`), written to disk.
    /// A new instance (see [`packages::new_instance`]).
    pub fn create(
        &self,
        slug: &str,
        id: Option<&str>,
        example: Option<&str>,
    ) -> Result<u64, String> {
        let doc = packages::new_instance(&self.base(), slug, id, example)?;
        let dir = doc.parent().unwrap().to_path_buf();
        let inst = packages::load(&dir)?;
        let _ = packages::generate_one(&dir);
        let mut g = self.lock();
        g.0 += 1;
        let v = g.0;
        g.1.insert(slug.to_string(), Entry::new(dir, inst, v));
        self.bumped.notify_all();
        Ok(v)
    }
}

/// Move folder `dir` to the user's Trash (macOS `~/.Trash`, else the freedesktop.org Trash in
/// `$XDG_DATA_HOME/Trash`; `$GIZMO_TRASH` if set); where neither works (another volume, no
/// home), to `<base>/.trash/`.
/// Returns where it went.
fn to_trash(dir: &Path, base: &Path) -> Result<PathBuf, String> {
    let name = dir
        .file_name()
        .ok_or("no folder name")?
        .to_string_lossy()
        .to_string();
    // A free name in `bin`: `name`, `name 2`, `name 3`, …
    let free = |bin: &Path| {
        (1..)
            .map(|n| {
                bin.join(if n == 1 {
                    name.clone()
                } else {
                    format!("{name} {n}")
                })
            })
            .find(|p| !p.exists())
            .unwrap()
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut bins: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    if let Some(bin) = std::env::var_os("GIZMO_TRASH") {
        // Somewhere else (a test run keeps out of the user's Trash).
        bins.push((PathBuf::from(bin), None));
    } else if cfg!(test) {
        // Tests keep out of the user's Trash.
    } else if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            bins.push((h.join(".Trash"), None));
        }
    } else if let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
    {
        let t = data.join("Trash");
        bins.push((t.join("files"), Some(t.join("info"))));
    }
    bins.push((base.join(".trash"), None));
    let mut last = String::new();
    for (bin, info) in bins {
        if fs::create_dir_all(&bin).is_err() {
            continue;
        }
        let to = free(&bin);
        match fs::rename(dir, &to) {
            Ok(()) => {
                if let Some(info) = info {
                    let _ = fs::create_dir_all(&info);
                    let file = info.join(format!(
                        "{}.trashinfo",
                        to.file_name().unwrap().to_string_lossy()
                    ));
                    let when = std::process::Command::new("date")
                        .arg("+%Y-%m-%dT%H:%M:%S")
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    let _ = fs::write(
                        file,
                        format!(
                            "[Trash Info]\nPath={}\nDeletionDate={when}\n",
                            dir.display()
                        ),
                    );
                }
                return Ok(to);
            }
            Err(e) => last = format!("{} → {}: {e}", dir.display(), to.display()),
        }
    }
    Err(last)
}

/// Write `e`'s document and assets to its folder, then its `generated/` (skipped while the
/// instance has errors).
fn save(e: &Entry) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(&e.inst.doc).map_err(|x| x.to_string())?;
    text.push('\n');
    let doc = e.dir.join(DOCUMENT);
    fs::create_dir_all(&e.dir).map_err(|x| format!("{}: {x}", e.dir.display()))?;
    fs::write(&doc, text).map_err(|x| format!("{}: {x}", doc.display()))?;
    let assets = e.dir.join(ASSETS_DIR);
    let mut old = Vec::new();
    collect(&assets, &mut old);
    for f in old {
        let rel = f
            .strip_prefix(&e.dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if !e.inst.assets.contains_key(&rel) {
            let _ = fs::remove_file(&f);
        }
    }
    for (rel, bytes) in &e.inst.assets {
        if !rel.starts_with(&format!("{ASSETS_DIR}/"))
            || rel.split('/').any(|c| c == ".." || c.is_empty())
        {
            return Err(format!("asset `{rel}` is not under {ASSETS_DIR}/"));
        }
        let p = e.dir.join(rel);
        if fs::read(&p).ok().as_deref() != Some(bytes.as_slice()) {
            if let Some(d) = p.parent() {
                fs::create_dir_all(d).map_err(|x| x.to_string())?;
            }
            fs::write(&p, bytes).map_err(|x| format!("{}: {x}", p.display()))?;
        }
    }
    let _ = packages::generate_one(&e.dir);
    Ok(())
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// Unescape one JSON Pointer token.
fn token(t: &str) -> String {
    t.replace("~1", "/").replace("~0", "~")
}

/// The value at JSON Pointer `ptr` (`""` is the whole document).
pub fn get_at<'a>(doc: &'a Value, ptr: &str) -> Option<&'a Value> {
    doc.pointer(ptr)
}

/// Set the value at `ptr`, creating objects on the way; `null` removes an object member.
pub fn set_at(doc: &mut Value, ptr: &str, value: Value) -> Result<(), String> {
    if ptr.is_empty() {
        *doc = value;
        return Ok(());
    }
    let toks: Vec<String> = ptr
        .strip_prefix('/')
        .ok_or(format!("`{ptr}` is not a JSON Pointer"))?
        .split('/')
        .map(token)
        .collect();
    let mut cur = doc;
    for (i, t) in toks.iter().enumerate() {
        let last = i + 1 == toks.len();
        if cur.is_null() {
            *cur = Value::Object(Default::default());
        }
        cur = match cur {
            Value::Object(m) => {
                if last {
                    if value.is_null() {
                        m.remove(t);
                    } else {
                        m.insert(t.clone(), value);
                    }
                    return Ok(());
                }
                m.entry(t.clone()).or_insert(Value::Null)
            }
            Value::Array(a) => {
                let n: usize = if t == "-" {
                    a.len()
                } else {
                    t.parse()
                        .map_err(|_| format!("`{t}` is not an index in `{ptr}`"))?
                };
                if n == a.len() {
                    a.push(Value::Null);
                }
                let slot = a
                    .get_mut(n)
                    .ok_or(format!("index {n} is past the end in `{ptr}`"))?;
                if last {
                    *slot = value;
                    return Ok(());
                }
                slot
            }
            _ => {
                return Err(format!(
                    "`{ptr}` goes through a value that is not an object or array"
                ));
            }
        };
    }
    Ok(())
}

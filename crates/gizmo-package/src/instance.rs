//! The instance document, its assets, and the provenance of generated files.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::issue::{Issue, escape_token};

/// File name of the instance document inside `instances/<slug>/`.
pub const DOCUMENT: &str = "instance.json";
/// Folder (inside the instance) of generated files.
pub const GENERATED_DIR: &str = "generated";
/// Provenance of the generated files, inside [`GENERATED_DIR`].
pub const PROVENANCE: &str = "provenance.json";
/// The instance as a page runs it (adapted blocks filled in), inside [`GENERATED_DIR`].
pub const RESOLVED_INSTANCE: &str = "instance.json";

/// One instance: the authored document and the assets it references.
///
/// ```json
/// { "gizmo": "dpc-replay@0.1.0", "caption": "…",
///   "network": { … },
///   "views": { "neuron": { "adapted": { "by": "dpc/layout@1", "from": "/network" } } },
///   "engine": { "trace": { "asset": "assets/run3.bin", "type": "event-trace@1" } } }
/// ```
///
/// Blocks are addressed by JSON Pointers (`/network`). Assets are files next to the document,
/// keyed by their path relative to the instance folder (`assets/run3.bin`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Instance {
    pub doc: Value,
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// A block produced by an adaptor instead of held: `{ "adapted": { "by": …, "from": … } }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapted {
    /// Adaptor id (`dpc/layout@1`).
    pub by: String,
    /// The block it reads (JSON Pointer).
    pub from: String,
}

/// A reference to an asset: `{ "asset": "assets/run3.bin", "type": "event-trace@1" }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AssetRef {
    /// Path relative to the instance folder.
    pub asset: String,
    /// The asset's format, when the block names one.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
}

impl Instance {
    /// An instance of package `id` at `version`, with no blocks yet.
    pub fn new(id: &str, version: &str) -> Self {
        Self::from_doc(serde_json::json!({ "gizmo": format!("{id}@{version}") }))
    }

    pub fn from_doc(doc: Value) -> Self {
        Self {
            doc,
            assets: BTreeMap::new(),
        }
    }

    /// Parse a document's JSON text.
    pub fn parse(text: &str) -> Result<Self, Issue> {
        serde_json::from_str(text)
            .map(Self::from_doc)
            .map_err(|e| Issue::error("", format!("instance document is not JSON: {e}")))
    }

    pub fn with_asset(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.assets.insert(path.into(), bytes.into());
        self
    }

    /// `(package id, version)` from the `gizmo` field (`dpc-replay@0.1.0`).
    pub fn package(&self) -> Option<(&str, &str)> {
        self.doc.get("gizmo")?.as_str()?.split_once('@')
    }

    pub fn caption(&self) -> Option<&str> {
        self.doc.get("caption")?.as_str()
    }

    /// The value at JSON Pointer `at`.
    pub fn get(&self, at: &str) -> Option<&Value> {
        self.doc.pointer(at)
    }

    /// Set the value at `at`, creating objects on the way. In an array, a token is an existing
    /// index (replaced) or its length / `-` (appended). Fails where neither fits.
    pub fn set(&mut self, at: &str, value: Value) -> Result<(), Issue> {
        if at.is_empty() {
            self.doc = value;
            return Ok(());
        }
        let tokens: Vec<String> = at
            .strip_prefix('/')
            .ok_or_else(|| Issue::error(at, "not a JSON Pointer"))?
            .split('/')
            .map(|t| t.replace("~1", "/").replace("~0", "~"))
            .collect();
        let parent_of = |i: usize| -> String {
            tokens[..i]
                .iter()
                .map(|t| format!("/{}", escape_token(t)))
                .collect()
        };
        let mut value = Some(value);
        let mut cur = &mut self.doc;
        for (i, t) in tokens.iter().enumerate() {
            let last = i + 1 == tokens.len();
            if cur.is_null() {
                *cur = Value::Object(Map::new());
            }
            cur = match cur {
                Value::Object(map) => {
                    if last {
                        map.insert(t.clone(), value.take().expect("set once"));
                        return Ok(());
                    }
                    map.entry(t.clone()).or_insert(Value::Null)
                }
                Value::Array(arr) => {
                    let len = arr.len();
                    let idx = if t == "-" {
                        len
                    } else {
                        t.parse::<usize>()
                            .ok()
                            .filter(|n| *n <= len && (t == "0" || !t.starts_with('0')))
                            .ok_or_else(|| {
                                Issue::error(
                                    parent_of(i),
                                    format!("`{t}` is not an index of this array"),
                                )
                            })?
                    };
                    if idx == len {
                        arr.push(Value::Null);
                    }
                    if last {
                        arr[idx] = value.take().expect("set once");
                        return Ok(());
                    }
                    &mut arr[idx]
                }
                _ => {
                    return Err(Issue::error(
                        parent_of(i),
                        "expected an object or array here",
                    ));
                }
            };
        }
        unreachable!()
    }

    /// The adaptor marker at `at`, if the block is adapted rather than held.
    pub fn adapted(&self, at: &str) -> Option<Adapted> {
        let v = self.get(at)?.as_object()?;
        if v.len() != 1 {
            return None;
        }
        serde_json::from_value(v.get("adapted")?.clone()).ok()
    }

    /// The block at `at` as a `T`. Errors point at the exact place inside the block.
    pub fn typed<T: DeserializeOwned>(&self, at: &str) -> Result<T, Vec<Issue>> {
        let v = self
            .get(at)
            .ok_or_else(|| vec![Issue::error(at, "missing")])?;
        from_value(v).map_err(|i| vec![i.under(at)])
    }

    /// The bytes of an asset.
    pub fn asset(&self, r: &AssetRef) -> Option<&[u8]> {
        self.assets.get(&r.asset).map(Vec::as_slice)
    }

    /// A fingerprint of the document and its assets: generated files record it, so a changed
    /// instance shows its generated files as stale.
    pub fn fingerprint(&self) -> String {
        let mut h = Fnv::new();
        h.write(canonical(&self.doc).as_bytes());
        for (path, bytes) in &self.assets {
            h.write(path.as_bytes());
            h.write(&[0]);
            h.write(bytes);
        }
        format!("{:016x}", h.0)
    }
}

/// Deserialize `v` as a `T`; the error points into `v` (`/components/3/x`).
pub fn from_value<T: DeserializeOwned>(v: &Value) -> Result<T, Issue> {
    serde_path_to_error::deserialize(v).map_err(|e| {
        let at: String = e
            .path()
            .iter()
            .filter_map(|seg| match seg {
                serde_path_to_error::Segment::Seq { index } => Some(format!("/{index}")),
                serde_path_to_error::Segment::Map { key } => {
                    Some(format!("/{}", escape_token(key)))
                }
                serde_path_to_error::Segment::Enum { .. }
                | serde_path_to_error::Segment::Unknown => None,
            })
            .collect();
        Issue::error(at, e.into_inner().to_string())
    })
}

/// JSON with object keys sorted, for fingerprints that don't depend on key order.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// FNV-1a, 64 bit: a stable, dependency-free hash for fingerprints (not for security).
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// Generated files (paths relative to [`GENERATED_DIR`]) with their provenance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Generated {
    pub files: BTreeMap<String, Vec<u8>>,
    pub provenance: Provenance,
}

impl Generated {
    /// The files plus `provenance.json`, as they are written to [`GENERATED_DIR`].
    pub fn into_files(mut self) -> BTreeMap<String, Vec<u8>> {
        let p = serde_json::to_vec_pretty(&self.provenance).expect("provenance serializes");
        self.files.insert(PROVENANCE.into(), p);
        self.files
    }
}

/// Where generated files came from: the package, the instance's fingerprint, and the adaptor that
/// produced each adapted block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// `id@version` of the package that generated them.
    pub package: String,
    /// [`Instance::fingerprint`] of the instance they were generated from.
    pub fingerprint: String,
    /// Adapted block (JSON Pointer) → adaptor id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub adapted: BTreeMap<String, String>,
}

impl Provenance {
    /// Whether files with this provenance are stale for `inst`.
    pub fn is_stale(&self, inst: &Instance) -> bool {
        self.fingerprint != inst.fingerprint()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn set_creates_parents_and_get_reads() {
        let mut i = Instance::new("p", "1.0.0");
        i.set("/views/neuron/x", json!(1)).unwrap();
        assert_eq!(i.get("/views/neuron/x"), Some(&json!(1)));
        assert_eq!(i.package(), Some(("p", "1.0.0")));
        i.set("/gizmo/y", json!(1)).unwrap_err();
    }

    #[test]
    fn adapted_marker() {
        let i = Instance::from_doc(json!({ "v": { "adapted": { "by": "a/b@1", "from": "/n" } } }));
        assert_eq!(
            i.adapted("/v"),
            Some(Adapted {
                by: "a/b@1".into(),
                from: "/n".into()
            })
        );
        assert_eq!(i.adapted("/n"), None);
    }

    #[test]
    fn typed_errors_point_inside_the_block() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Net {
            neurons: Vec<Neuron>,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Neuron {
            segments: u32,
        }
        let i = Instance::from_doc(
            json!({ "network": { "neurons": [ { "segments": 2 }, { "segments": "x" } ] } }),
        );
        let err = i.typed::<Net>("/network").err().unwrap();
        assert_eq!(err[0].at, "/network/neurons/1/segments");
    }

    #[test]
    fn fingerprint_ignores_key_order_but_not_content() {
        let a = Instance::from_doc(json!({ "a": 1, "b": { "c": 2, "d": 3 } }));
        let b = Instance::from_doc(
            serde_json::from_str(r#"{ "b": { "d": 3, "c": 2 }, "a": 1 }"#).unwrap(),
        );
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_ne!(
            a.fingerprint(),
            a.clone().with_asset("x", b"1".to_vec()).fingerprint()
        );
    }
}

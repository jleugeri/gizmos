//! Type names: what a block holds (`gizmo/keyed-svg@1`, `dpc/network@1`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A namespaced, versioned data type: `<namespace>/<name>@<major>`.
///
/// Core types live under `gizmo/` (`gizmo/keyed-svg@1`, `gizmo/form@1`, `gizmo/asset@1`); domain
/// types under their crate (`schem/schematic@1`, `dpc/network@1`). Only the major version is part
/// of the name: a type keeps its major version while it stays readable by the same editors.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeRef {
    /// `namespace/name`.
    pub name: String,
    pub major: u32,
}

impl TypeRef {
    /// Parse a type name; panics on a malformed one (for constants in package code).
    pub fn new(s: &str) -> Self {
        s.parse().unwrap_or_else(|e| panic!("{e}"))
    }

    /// A plain form: a block whose value the block's JSON Schema describes.
    pub fn form() -> Self {
        Self::new(FORM)
    }
}

/// The type of plain form blocks (their JSON Schema is the whole description).
pub const FORM: &str = "gizmo/form@1";

impl FromStr for TypeRef {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("`{s}` is not a type name (`namespace/name@major`)");
        let (name, major) = s.split_once('@').ok_or_else(bad)?;
        let (ns, local) = name.split_once('/').ok_or_else(bad)?;
        let ok = |p: &str| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        };
        if !ok(ns) || !ok(local) {
            return Err(bad());
        }
        let major = major.parse().map_err(|_| bad())?;
        Ok(Self {
            name: name.to_string(),
            major,
        })
    }
}

impl fmt::Display for TypeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.name, self.major)
    }
}

impl Serialize for TypeRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TypeRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints() {
        let t: TypeRef = "dpc/network@2".parse().unwrap();
        assert_eq!((t.name.as_str(), t.major), ("dpc/network", 2));
        assert_eq!(t.to_string(), "dpc/network@2");
        assert_eq!(serde_json::to_string(&t).unwrap(), "\"dpc/network@2\"");
    }

    #[test]
    fn rejects_malformed() {
        for s in [
            "network@1",
            "dpc/network",
            "dpc/Network@1",
            "dpc/network@x",
            "/n@1",
        ] {
            assert!(s.parse::<TypeRef>().is_err(), "{s}");
        }
    }
}

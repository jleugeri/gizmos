//! Problems in an instance, each at a JSON Pointer into the instance document.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The instance cannot be generated or run.
    Error,
    /// It works, but something is likely wrong (an unbound signal, a stale file).
    Warning,
}

/// One problem. `at` is a JSON Pointer into the instance document (`/network/neurons/2`; `""` is
/// the whole document); Studio shows it in the editor of the block that contains it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    pub at: String,
    pub message: String,
}

impl Issue {
    pub fn error(at: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            at: at.into(),
            message: message.into(),
        }
    }

    pub fn warning(at: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            at: at.into(),
            message: message.into(),
        }
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// The same issue, moved below `prefix` (`/x` + `/y` → `/x/y`).
    pub fn under(mut self, prefix: &str) -> Self {
        self.at = format!("{prefix}{}", self.at);
        self
    }
}

/// Whether any issue is an error.
pub fn has_errors(issues: &[Issue]) -> bool {
    issues.iter().any(Issue::is_error)
}

/// Escape one JSON Pointer token (`~` → `~0`, `/` → `~1`).
pub fn escape_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

/// Whether `pointer` is `block` or inside it (`/network/x` is inside `/network`, `/networks` is not).
pub fn is_within(pointer: &str, block: &str) -> bool {
    pointer == block || (pointer.starts_with(block) && pointer[block.len()..].starts_with('/'))
}

/// The block (of `blocks`, JSON Pointers) that owns `pointer`: the longest one containing it.
pub fn owner<'a>(pointer: &str, blocks: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    blocks
        .into_iter()
        .filter(|b| is_within(pointer, b))
        .max_by_key(|b| b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_are_longest_containing_blocks() {
        let blocks = ["/views", "/views/neuron", "/network"];
        assert_eq!(owner("/views/neuron/svg", blocks), Some("/views/neuron"));
        assert_eq!(owner("/views/raster", blocks), Some("/views"));
        assert_eq!(owner("/networks", blocks), None);
        assert_eq!(owner("/network", blocks), Some("/network"));
    }

    #[test]
    fn issues_serialize_flat() {
        let i = Issue::error("/a", "bad");
        assert_eq!(
            serde_json::to_value(&i).unwrap(),
            serde_json::json!({ "severity": "error", "at": "/a", "message": "bad" })
        );
        assert_eq!(i.under("/x").at, "/x/a");
        assert_eq!(escape_token("a/b~c"), "a~1b~0c");
    }
}

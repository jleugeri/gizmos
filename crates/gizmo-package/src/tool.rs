//! Tools a package offers agents (MCP, `gizmo mcp`) for the blocks of one type, as it offers
//! editors and drawings: schem-gizmo's circuit tools work on any schematic block, for example.
//!
//! `gizmo mcp` lists every package's tools next to its own (instances, blocks, validate,
//! generate, render). A call names the instance (`instance`, its slug) and may name the block
//! (`at`, a JSON Pointer; else the instance's first block of the tool's type); the tool gets that
//! block's value to read or change, and its own arguments. When it reports a change, the
//! instance is saved (one undo step) and validated.

use std::sync::Arc;

use serde_json::Value;

/// What a tool returns: a summary for the agent (JSON), whether it changed the block, and
/// optionally a picture (an SVG document; the server shows it as a PNG, `width` pixels wide when
/// the call gives `width`).
#[derive(Debug, Default)]
pub struct ToolResult {
    pub summary: Value,
    pub changed: bool,
    pub svg: Option<String>,
}

impl ToolResult {
    /// A result that only reads.
    pub fn read(summary: Value) -> Self {
        Self {
            summary,
            changed: false,
            svg: None,
        }
    }

    /// A result after changing the block.
    pub fn changed(summary: Value) -> Self {
        Self {
            summary,
            changed: true,
            svg: None,
        }
    }
}

/// The function of a tool: the block's value (change it in place) and the call's arguments.
pub type ToolFn = Arc<dyn Fn(&mut Value, &Value) -> Result<ToolResult, String> + Send + Sync>;

/// A tool for blocks of type `block_type`.
#[derive(Clone)]
pub struct Tool {
    /// Unique among a Studio's tools (`build_circuit`).
    pub name: String,
    pub description: String,
    /// The block type it works on (`schem/schematic@1`).
    pub block_type: String,
    /// JSON Schema (an object) of its own arguments; `instance` and `at` are added.
    pub input_schema: Value,
    pub run: ToolFn,
}

impl Tool {
    pub fn new(
        name: &str,
        block_type: &str,
        description: &str,
        input_schema: Value,
        run: impl Fn(&mut Value, &Value) -> Result<ToolResult, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            block_type: block_type.into(),
            input_schema,
            run: Arc::new(run),
        }
    }
}

impl std::fmt::Debug for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tool")
            .field("name", &self.name)
            .field("block_type", &self.block_type)
            .finish()
    }
}

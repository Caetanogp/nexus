//! Tool names published by the built-in Nexus MCP server from the Gateway contract.

use std::sync::LazyLock;

/// The built-in server also publishes this local tool.
pub const ASK_TOOL_NAME: &str = "ask";
/// The built-in server's docs tools (`mcp_docs`): they read Nexus's public docs and need no Gateway.
pub const DOCS_SEARCH_TOOL_NAME: &str = "search_nexus_docs";
pub const DOCS_READ_TOOL_NAME: &str = "read_nexus_docs";
/// Both docs tools. Each only reads.
pub const DOCS_TOOL_NAMES: [&str; 2] = [DOCS_SEARCH_TOOL_NAME, DOCS_READ_TOOL_NAME];

static TOOL_NAMES: LazyLock<Vec<String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../contract/mcp-tools.json")).expect("mcp-tools.json"));

/// The contract's MCP tool names in catalog order.
pub fn tool_names() -> &'static [String] {
    &TOOL_NAMES
}

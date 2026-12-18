use serde_json::Value;

mod render;

#[derive(Clone, Copy)]
pub(super) enum ToolKind {
    Command,
    FileChange,
    Mcp,
    Dynamic,
    WebSearch,
}

impl ToolKind {
    pub(super) fn of(item: &Value) -> Option<Self> {
        match item.get("type").and_then(Value::as_str) {
            Some("commandExecution") => Some(Self::Command),
            Some("fileChange") => Some(Self::FileChange),
            Some("mcpToolCall") => Some(Self::Mcp),
            Some("dynamicToolCall") => Some(Self::Dynamic),
            Some("webSearch") => Some(Self::WebSearch),
            Some(_) | None => None,
        }
    }
}

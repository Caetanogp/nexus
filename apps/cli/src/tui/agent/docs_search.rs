//! The agent's live docs search: `search_nexus_docs`, the built-in MCP server's tool of the same name
//! (`nexus_client::mcp_docs`), offered to the model as a function. It covers what the knowledge base's topics
//! (`knowledge.rs`) do not. It reads nexus.inc's public docs only: it never asks the person, and a subagent has it too.

use serde_json::{Value, json};

use super::tools::Action;
use nexus_client::mcp_docs;

pub const TOOL: &str = mcp_docs::SEARCH_NAME;

/// The tool as `/v1/chat/completions` takes it: the MCP server's own name, description and schema.
pub fn spec() -> Value {
    let listed = mcp_docs::listed()
        .into_iter()
        .find(|tool| tool["name"] == TOOL)
        .expect("the docs search tool");
    json!({
        "type": "function",
        "function": {
            "name": TOOL,
            "description": listed["description"],
            "parameters": listed["inputSchema"],
        }
    })
}

/// One search: the docs' Markdown, or a text that points at the index when the search cannot answer.
pub fn run(arguments: &str) -> (String, Action) {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let result = mcp_docs::call(TOOL, &args).unwrap_or_default();
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_string();
    let error = result["isError"] == true;
    let output = if error { format!("Error: {text}") } else { text.clone() };
    (
        output,
        Action::Called {
            name: TOOL.to_string(),
            input: args.to_string(),
            output: text,
            error,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spec_is_the_mcp_tool_as_a_function() {
        let spec = spec();
        assert_eq!(spec["function"]["name"], TOOL);
        assert_eq!(spec["function"]["parameters"]["required"], json!(["query"]));
    }

    #[test]
    fn an_empty_query_is_an_error_and_never_searches() {
        let (output, action) = run(r#"{"query":"  "}"#);
        assert!(output.starts_with("Error: "), "{output}");
        assert!(matches!(action, Action::Called { error: true, .. }));
    }
}

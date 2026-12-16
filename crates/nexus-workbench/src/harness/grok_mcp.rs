//! Grok's ACP wrappers for MCP calls, arguments, and results.

use std::borrow::Cow;

use crate::acp::{McpTool, mcp_name_segment};
use crate::mcp_servers::{BROWSER, BUILTIN};
use serde_json::{Value, json};

pub(super) fn instructions(text: String) -> String {
    format!(
        "Use search_tool to discover MCP tools. Pass the full `server__tool` name to use_tool. \
         Nexus tools use `{BUILTIN}__<tool>` and browser tools use `{BROWSER}__<tool>`.\n\n{text}"
    )
}

fn mcp_name(server: &str, tool: &str, launched: Option<&[String]>) -> Option<String> {
    (mcp_name_segment(server)
        && mcp_name_segment(tool)
        && !server.ends_with('_')
        && !tool.starts_with('_')
        && launched.is_none_or(|servers| servers.iter().any(|name| name == server)))
    .then(|| format!("mcp__{server}__{tool}"))
}

/// A qualified name has one unambiguous separator so browser routing can recover the server and tool.
fn qualified_name(name: &str, launched: Option<&[String]>) -> Option<String> {
    let (server, tool) = name.split_once("__")?;
    mcp_name(server, tool, launched)
}

/// Grok 1.0.100 reports `use_tool` before it sends the qualified title or MCP result.
pub(super) fn tool_name<'a>(update: &'a Value, servers: &[String]) -> Option<McpTool<'a>> {
    let kind = update["kind"].as_str();
    if kind == Some("execute") {
        return None;
    }
    let input = &update["rawInput"];
    let output = &update["rawOutput"];
    let wrapped = input["variant"] == "UseTool" || update["_meta"]["x.ai/tool"]["name"] == "use_tool";
    let mcp_result = output["type"] == "MCP";
    let launched = (!(wrapped || mcp_result)).then_some(servers);
    let title = (kind == Some("other")).then(|| update["title"].as_str()).flatten();
    let name = [input["tool_name"].as_str(), title, update["name"].as_str()]
        .into_iter()
        .flatten()
        .find_map(|name| qualified_name(name, launched))
        .or_else(|| {
            if !mcp_result {
                return None;
            }
            let server = output["server_name"].as_str()?;
            let tool = output["tool_name"].as_str()?;
            mcp_name(server, tool, None)
        })?;
    let input = input.get("tool_input").map(Cow::Borrowed).or_else(|| {
        (input.is_object() && (wrapped || input.get("tool_name").is_some())).then(|| Cow::Owned(json!({})))
    });
    Some(McpTool { name, input })
}

/// Reads the server's plain text from OkayOutput or the message from tool_execution_failed.
/// Grok appends structured content as a compact JSON line after the MCP text.
pub(super) fn tool_output(raw: &Value) -> Option<&str> {
    if raw["type"].as_str() == Some("MCP") {
        let output = raw.pointer("/output/OkayOutput")?.as_str()?;
        if let Some((text, tail)) = output.trim_end().rsplit_once('\n')
            && !text.is_empty()
            && serde_json::from_str::<serde_json::Map<String, Value>>(tail).is_ok()
        {
            return Some(text.strip_suffix('\r').unwrap_or(text));
        }
        Some(output)
    } else {
        tool_error_message(raw)
    }
}

pub(super) fn tool_error_message(raw: &Value) -> Option<&str> {
    if raw["error"].as_str() == Some("tool_execution_failed") {
        raw["message"].as_str()
    } else {
        None
    }
}

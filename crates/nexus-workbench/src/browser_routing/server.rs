//! The `nexus_browser` server's JSON-RPC side, shared by every browser that answers it: the app's session browser
//! (`nexus_desktop_mcp::browser`) and a cloud machine's own (nexus-host). It names the tab a call drives, answers the
//! protocol, and shows a screenshot as image content. The browser that runs the action is the caller's.

use std::future::Future;

use serde_json::{Value, json};

use crate::mcp_servers::BROWSER as NAME;

/// The largest answer a page script may give.
pub const ANSWER_BYTES: usize = 1024 * 1024;

/// The tools, as `tools/list` gives them.
pub fn tool_definitions() -> Value {
    Value::Array(super::tool_definitions())
}

/// The browser action a page tool runs, and the tab it names (else the active session tab).
pub fn route(name: &str, args: &Value) -> Result<(&'static str, Option<String>), String> {
    let action = match name {
        "browser_open" => "navigate",
        "browser_read" => "read",
        "browser_click" => "click",
        "browser_type" => "type",
        "browser_screenshot" => "screenshot",
        "browser_console" => "info",
        "browser_back" => "back",
        "browser_forward" => "forward",
        "browser_reload" => "reload",
        _ => return Err("Unknown browser tool.".into()),
    };
    let tab = match &args["tab"] {
        Value::Null => None,
        Value::String(tab) if !tab.is_empty() && tab.len() <= 64 => Some(tab.clone()),
        _ => return Err("Name a tab by its id from browser_tabs.".into()),
    };
    Ok((action, tab))
}

/// Whether an action moves the page: it does not wait for the page to finish loading first, and waits after.
pub fn moves(action: &str) -> bool {
    matches!(action, "navigate" | "back" | "forward" | "reload")
}

/// The protocol version to answer: the one asked for, when the server speaks it, else the newest.
pub fn protocol(asked: &Value) -> &str {
    match asked.as_str() {
        Some("2025-11-25") => "2025-11-25",
        Some("2025-06-18") => "2025-06-18",
        Some("2025-03-26") => "2025-03-26",
        Some("2024-11-05") => "2024-11-05",
        _ => "2025-11-25",
    }
}

/// A tool's result as MCP text content.
pub fn content(value: Value, failed: bool) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed})
}

/// The answer to one JSON-RPC message: `initialize`, `ping`, `tools/list`, or a `tools/call` that `perform` runs
/// (with the tool's name and arguments). A screenshot comes back as image content. `None` for a notification.
pub async fn handle<F, Fut>(message: &Value, version: &str, perform: F) -> Option<Value>
where
    F: FnOnce(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let id = message.get("id")?.clone();
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            json!({"protocolVersion": protocol(&message["params"]["protocolVersion"]), "capabilities":{"tools":{}},"serverInfo":{"name":NAME,"version":version}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tool_definitions()}),
        "tools/call" => {
            let params = &message["params"];
            let name = params["name"].as_str().unwrap_or_default().to_string();
            let screenshot = name == "browser_screenshot";
            // A bypass touches no browser: the workbench reads it from the call and shows it in the conversation.
            let answer = if name == super::BYPASS_TOOL {
                super::bypass_answer(&params["arguments"])
            } else {
                perform(name, params["arguments"].clone()).await
            };
            match answer {
                Ok(value) if screenshot => {
                    let mut content = vec![json!({"type":"image","data":value["data"],"mimeType":value["mediaType"]})];
                    // The captured tab as text too: the app's Follow agent finds a call's tab in its result's text.
                    if let Some(tab) = value["tab"].as_str() {
                        content.push(json!({"type":"text","text":json!({"tab":tab}).to_string()}));
                    }
                    json!({"content":content})
                }
                Ok(value) => content(value, false),
                Err(error) => content(json!({"error":error}), true),
            }
        }
        _ => return Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

/// The answer to a call whose credential the browser refused.
pub fn refused(message: &Value, error: &str) -> Value {
    json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32001,"message":error}})
}

/// `expression` wrapped for `Runtime.evaluate`: it installs `page_script` (`nexus_browser::PAGE_SCRIPT`, which defines
/// `window.__nxPreview`) when the page lacks it, and answers `{value}` or `{error}` as JSON text.
pub fn script(page_script: &str, expression: &str) -> String {
    format!(
        "(() => {{ if (!window.__nxPreview) {{ {page_script} }} return JSON.stringify((() => {{ try {{ return {{ value: ({expression}) }}; }} catch (error) {{ return {{ error: String(error) }}; }} }})()); }})()"
    )
}

/// The value of a [`script`]'s answer (`Runtime.evaluate`'s result), or its error.
pub fn script_answer(result: &Value) -> Result<Value, String> {
    if let Some(error) = result["exceptionDetails"]["text"].as_str() {
        return Err(error.to_string());
    }
    let text = result["result"]["value"]
        .as_str()
        .ok_or("The preview did not answer.")?;
    if text.len() > ANSWER_BYTES {
        return Err("The browser response is too large.".into());
    }
    let mut value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_string());
    }
    Ok(value["value"].take())
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

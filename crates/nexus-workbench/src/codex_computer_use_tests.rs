use serde_json::json;

use super::*;

fn call(server: &str, arguments: Value, meta: Option<Value>) -> Value {
    let mut item = json!({"id":"c", "type":"mcpToolCall", "server": server, "tool":"js", "arguments": arguments});
    if let Some(meta) = meta {
        item["result"] = json!({"content": [], "_meta": meta});
    }
    item
}

#[test]
fn names_computer_use_steps_by_title_then_app() {
    let surface = json!({"codex/toolSurface":{"kind":"computerUse","app":{"kind":"appId","appId":"com.example.App"}}});
    assert_eq!(
        tool_name(&call(
            "node_repl",
            json!({"title":" Read guide "}),
            Some(surface.clone())
        ))
        .as_deref(),
        Some("mcp__computer_use__Read_guide")
    );
    assert_eq!(
        tool_name(&call("node_repl", json!({}), Some(surface))).as_deref(),
        Some("mcp__computer_use__use_App")
    );
    let named = json!({"codex/toolSurface":{"kind":"computerUse","app":{"kind":"displayName","displayName":"Notes"}}});
    assert_eq!(
        tool_name(&call("node_repl", json!({}), Some(named))).as_deref(),
        Some("mcp__computer_use__use_Notes")
    );
    assert_eq!(
        tool_name(&call("cua_repl", json!({}), None)).as_deref(),
        Some("mcp__computer_use__control_apps")
    );
}

#[test]
fn knows_computer_use_before_it_ends_only_by_its_server_or_library() {
    let code = |code: &str| tool_name(&call("node_repl", json!({"code": code}), None));
    assert!(code("const { sky } = await import('@oai/sky')").is_some());
    assert!(code("await sky .click(3)").is_some());
    assert!(code("whisky.pour()").is_none());
    assert!(code("console.log(1)").is_none());
    // The Chrome plugin's browser steps use the same REPL with a browser surface.
    let browser = json!({"codex/toolSurface":{"kind":"browserUse","backend":"chrome"}});
    assert!(tool_name(&call("node_repl", json!({}), Some(browser))).is_none());
    assert!(tool_name(&call("linear", json!({}), None)).is_none());
}

#[test]
fn boolean_remember_fields_and_enums_answer_too() {
    let params = json!({"mode":"form", "message":"Allow access to Linear?", "serverName":"linear",
        "_meta":{"connector_name":"Linear"},
        "requestedSchema":{"type":"object", "properties":{"remember":{"type":"boolean","title":"Always allow"},
            "scope":{"type":"string","enum":["allow","session"],"enumNames":["Allow","This session"]}}}});
    let ask = ask(&params).expect("answerable");
    assert_eq!(ask.tool, "mcp__linear__Linear");
    let labels: Vec<&str> = ask.suggestions.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["This session", "Always allow"]);
    assert_eq!(
        accept(&params, Accept::Once),
        Some(json!({"action":"accept", "content":{"remember":false, "scope":"allow"}}))
    );
    assert_eq!(
        accept(&params, Accept::Session),
        Some(
            json!({"action":"accept", "content":{"remember":false, "scope":"session"}, "_meta":{"persist":"session"}})
        )
    );
}

#[test]
fn reads_the_app_from_the_message_when_metadata_has_none() {
    let params = json!({"mode":"form", "message":"Allow ChatGPT to use Calendar?", "serverName":"computer-use",
        "requestedSchema":{"type":"object", "properties":{}}});
    let ask = ask(&params).expect("answerable");
    assert_eq!(ask.tool, "mcp__computer-use__Calendar");
    assert!(ask.suggestions.is_empty());
    assert_eq!(
        accept(&params, Accept::Once),
        Some(json!({"action":"accept", "content":{}}))
    );
}

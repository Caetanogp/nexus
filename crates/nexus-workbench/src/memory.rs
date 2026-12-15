//! The shared memory tools as the built-in server serves them. A cloud session's `remember`, `edit` and `forget` go to
//! the person's app over the run's app socket ([`relay_write`]): the app writes the person's own store and sends the
//! machine a fresh copy before it answers.

use std::net::SocketAddr;
use std::time::Duration;

use nexus_agent_memory::tools::{NO_APP, Session, WRITES, definitions, not_answered};
use nexus_client::mcp::{LocalTool, tool_result};
use serde_json::{Value, json};

use crate::mcp_servers::{MEMORY_TOOLS, MEMORY_WAIT};

/// Hands a cloud session's write (the tool's name and arguments) to the person's app, and answers with the tool's
/// result.
pub type Writer<'a> = &'a dyn Fn(&str, &Value) -> Value;

pub fn local_tools(session: &Session) -> Vec<LocalTool<'_>> {
    tools(session, None)
}

/// [`local_tools`] on a cloud session's copy, whose writes go through `write`. Without `write` (no app socket), they
/// refuse as before.
pub fn cloud_tools<'a>(session: &'a Session, write: Option<Writer<'a>>) -> Vec<LocalTool<'a>> {
    tools(session, write)
}

fn tools<'a>(session: &'a Session, write: Option<Writer<'a>>) -> Vec<LocalTool<'a>> {
    definitions()
        .into_iter()
        .map(|definition| {
            let name = definition["name"].as_str().expect("tool name").to_string();
            let relayed = write.filter(|_| session.copy && WRITES.contains(&name.as_str()));
            LocalTool {
                name: name.clone(),
                description: definition["description"]
                    .as_str()
                    .expect("tool description")
                    .to_string(),
                input_schema: definition["inputSchema"].clone(),
                read_only: definition["annotations"]["readOnlyHint"] == true,
                call: Box::new(move |arguments| match relayed {
                    Some(write) => write(&name, arguments),
                    None => match session.call(&name, arguments) {
                        Ok(result) => tool_result(&result, false),
                        Err(message) => tool_result(&json!({"message": message}), true),
                    },
                }),
            }
        })
        .collect()
}

/// One write of a cloud session, relayed to the person's app on the run's socket (`address`, `token`), as the app
/// answers it. With no app connected, the machine's host keeps the change and says so ([`kept`]).
pub fn relay_write(address: &SocketAddr, token: &str, name: &str, arguments: &Value) -> Value {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                         "params": {"name": name, "arguments": arguments}});
    let request = json!({"token": token, "tools": MEMORY_TOOLS, "message": message});
    let reply = crate::app_socket::relay(address, &request, MEMORY_WAIT + Duration::from_secs(5));
    written(reply)
}

/// The tool result in the socket's reply to a relayed write.
fn written(reply: Result<String, String>) -> Value {
    let reply = match reply.and_then(|reply| serde_json::from_str::<Value>(reply.trim()).map_err(|e| e.to_string())) {
        Ok(reply) => reply,
        Err(error) => return tool_result(&json!({"message": not_answered(&error)}), true),
    };
    if reply["result"].is_object() {
        return reply["result"].clone();
    }
    let error = reply["error"]["message"].as_str().unwrap_or("no answer");
    tool_result(&json!({"message": format!("The note was not saved: {error}")}), true)
}

/// What the machine's host answers a relayed write while no app of the person's is connected and it keeps no changes.
pub fn no_app(message: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": message["id"], "result": tool_result(&json!({"message": NO_APP}), true)})
}

/// What the machine's host answers a relayed write it handled itself: `result` is the kept change's answer, or why it
/// was not kept.
pub fn kept(message: &Value, result: Result<Value, String>) -> Value {
    let result = match result {
        Ok(value) => tool_result(&value, false),
        Err(text) => tool_result(&json!({ "message": text }), true),
    };
    json!({"jsonrpc": "2.0", "id": message["id"], "result": result})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(result: &Value) -> String {
        result["content"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    #[test]
    fn a_relayed_write_answers_with_the_apps_result_or_says_it_was_not_saved() {
        let saved = json!({"jsonrpc": "2.0", "id": 1, "result": tool_result(&json!({"saved": "Saved."}), false)});
        assert_eq!(written(Ok(format!("{saved}\n"))), saved["result"]);

        let refused = written(Ok(
            json!({"jsonrpc": "2.0", "id": 1, "error": {"message": "invalid"}}).to_string()
        ));
        assert_eq!(refused["isError"], true);
        assert!(text(&refused).contains("The note was not saved: invalid"), "{refused}");

        // No answer: the app may have written it.
        let lost = written(Err("timed out".into()));
        assert_eq!(lost["isError"], true);
        assert!(text(&lost).contains("may not have been saved"), "{lost}");

        let away = no_app(&json!({"id": 7}));
        assert_eq!(away["id"], 7);
        assert_eq!(away["result"]["isError"], true);
        assert!(text(&away["result"]).contains("The note was not saved"), "{away}");
    }
}

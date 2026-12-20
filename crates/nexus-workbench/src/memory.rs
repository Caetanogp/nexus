//! The shared memory tools as the built-in server serves them. A cloud session hands its calls to the machine's host
//! over the run's app socket ([`relay_call`]):
//!
//! - `remember`, `edit` and `forget` go to the person's app, which writes the person's own store and sends the machine a
//!   fresh copy before it answers, or wait on the machine for it (`nexus-host`'s `memory_queue`). Each carries an
//!   `operationId`, set here before it leaves, so the caller can name the same change when it tries again.
//! - `recall` is answered by the host, from the machine's copy. If the host can't be reached, the session reads the copy
//!   itself, as before. An answer read from the copy says so ([`FROM_COPY`]): in a project with shared memory in Nexus,
//!   the copy is not that memory.

use std::net::SocketAddr;
use std::time::Duration;

use nexus_agent_memory::tools::{NO_APP, Session, WRITES, definitions, not_answered};
use nexus_client::mcp::{LocalTool, tool_result};
use serde_json::{Value, json};

use crate::mcp_servers::{MEMORY_TOOLS, MEMORY_WAIT};

/// The argument that names one change of a cloud session across its tries.
pub const OPERATION_ID: &str = "operationId";

/// Hands a cloud session's call (the tool's name and arguments) to the machine's host, and answers with the host's raw
/// reply, or why there is none.
pub type Relay<'a> = &'a dyn Fn(&str, &Value) -> Result<String, String>;

pub fn local_tools(session: &Session) -> Vec<LocalTool<'_>> {
    tools(session, None)
}

/// [`local_tools`] on a cloud session's copy, whose calls go through `relay`. Without `relay` (no app socket), writes
/// refuse and `recall` reads the copy, as before.
pub fn cloud_tools<'a>(session: &'a Session, relay: Option<Relay<'a>>) -> Vec<LocalTool<'a>> {
    tools(session, relay)
}

fn tools<'a>(session: &'a Session, relay: Option<Relay<'a>>) -> Vec<LocalTool<'a>> {
    let relay = relay.filter(|_| session.copy);
    definitions()
        .into_iter()
        .map(|definition| {
            let name = definition["name"].as_str().expect("tool name").to_string();
            let write = WRITES.contains(&name.as_str());
            let mut input_schema = definition["inputSchema"].clone();
            if write && relay.is_some() {
                input_schema["properties"][OPERATION_ID] = json!({
                    "type": "string",
                    "description": "Leave it out. Pass it only to try again a change whose answer gave an operationId because its outcome is unknown."
                });
                with_project_memory(&name, &mut input_schema);
            }
            LocalTool {
                name: name.clone(),
                description: definition["description"]
                    .as_str()
                    .expect("tool description")
                    .to_string(),
                input_schema,
                read_only: definition["annotations"]["readOnlyHint"] == true,
                call: Box::new(move |arguments| match relay {
                    Some(relay) if write => {
                        let arguments = with_operation(arguments);
                        written(relay(&name, &arguments), &arguments)
                    }
                    Some(relay) if name == "recall" => {
                        read(relay(&name, arguments)).unwrap_or_else(|| local(session, &name, arguments))
                    }
                    _ => local(session, &name, arguments),
                }),
            }
        })
        .collect()
}

/// A relayed write's schema also covers a project's shared memory in Nexus, which the machine's host may answer from:
/// `remember` saves to the `project` scope there, and `edit` and `forget` pass the `version` `recall` gave, as on
/// Desktop. Each is added only where the shared schema does not have it yet.
fn with_project_memory(name: &str, schema: &mut Value) {
    let properties = &mut schema["properties"];
    match name {
        "remember" => {
            if let Some(scopes) = properties["scope"]["enum"].as_array_mut()
                && !scopes.contains(&json!("project"))
            {
                scopes.push("project".into());
                let said = properties["scope"]["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                properties["scope"]["description"] =
                    format!("{said} project: for everyone in this project, when project memory is on.").into();
            }
        }
        "edit" | "forget" if properties.get("version").is_none() => {
            properties["version"] = json!({
                "type": "string",
                "description": "For a project note: the version recall gave. Required there, so a newer change is not overwritten."
            });
        }
        _ => {}
    }
}

fn local(session: &Session, name: &str, arguments: &Value) -> Value {
    match session.call(name, arguments) {
        Ok(result) if session.copy && name == "recall" => tool_result(&from_copy(result), false),
        Ok(result) => tool_result(&result, false),
        Err(message) => tool_result(&json!({"message": message}), true),
    }
}

/// What a `recall` answered from the machine's copy says about where its notes come from.
pub const FROM_COPY: &str = "These notes come from this machine's copy of the person's notes. They are not a project's shared memory in Nexus, and they may be out of date.";

/// `answer`, read from the copy, marked as such: `"source": "copy"` and [`FROM_COPY`]. A list or a search (an object
/// with `notes`) takes the mark beside its notes. A single note keeps its own fields, its `source` too, under `note`.
fn from_copy(answer: Value) -> Value {
    let mut marked = serde_json::Map::new();
    match answer {
        Value::Object(found) if found.contains_key("notes") => marked = found,
        Value::Object(note) => {
            marked.insert("note".into(), Value::Object(note));
        }
        notes => {
            marked.insert("notes".into(), notes);
        }
    }
    marked.insert("source".into(), "copy".into());
    marked.insert("notice".into(), FROM_COPY.into());
    Value::Object(marked)
}

/// `arguments` with an [`OPERATION_ID`]: the caller's, or a new one (UUIDv7, so its age is known) marked
/// [`OPERATION_NEW`].
fn with_operation(arguments: &Value) -> Value {
    let mut arguments = arguments.clone();
    if let Some(object) = arguments.as_object_mut() {
        object.remove(OPERATION_NEW);
        if !object.get(OPERATION_ID).is_some_and(Value::is_string) {
            object.insert(OPERATION_ID.into(), uuid::Uuid::now_v7().to_string().into());
            object.insert(OPERATION_NEW.into(), true.into());
        }
    }
    arguments
}

/// Marks a relayed call whose [`OPERATION_ID`] was made here, for this call: the host then knows it is a first try, not
/// a retry whose record it lost. [`relay_call`] moves it from the arguments to the call's params, so the tool and the
/// person's app never see it; a host that does not know it ignores it.
pub const OPERATION_NEW: &str = "operationNew";

/// One call of a cloud session, relayed to the machine's host on the run's socket (`address`, `token`): the host's raw
/// reply.
pub fn relay_call(address: &SocketAddr, token: &str, name: &str, arguments: &Value) -> Result<String, String> {
    let mut arguments = arguments.clone();
    let new = arguments
        .as_object_mut()
        .and_then(|object| object.remove(OPERATION_NEW))
        .is_some_and(|new| new == true);
    let mut params = json!({"name": name, "arguments": arguments});
    if new {
        params[OPERATION_NEW] = true.into();
    }
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let request = json!({"token": token, "tools": MEMORY_TOOLS, "message": message});
    crate::app_socket::relay(address, &request, MEMORY_WAIT + Duration::from_secs(5))
}

/// One write of a cloud session, relayed as [`relay_call`] does, as the person's app answers it. With no app connected,
/// the machine's host keeps the change and says so ([`kept`]).
pub fn relay_write(address: &SocketAddr, token: &str, name: &str, arguments: &Value) -> Value {
    let arguments = with_operation(arguments);
    written(relay_call(address, token, name, &arguments), &arguments)
}

fn parsed(reply: Result<String, String>) -> Result<Value, String> {
    reply.and_then(|reply| serde_json::from_str::<Value>(reply.trim()).map_err(|e| e.to_string()))
}

/// The tool result in the socket's reply to a relayed write.
fn written(reply: Result<String, String>, arguments: &Value) -> Value {
    let reply = match parsed(reply) {
        Ok(reply) => reply,
        Err(error) => {
            let mut answer = json!({"message": not_answered(&error)});
            if let Some(operation) = arguments.get(OPERATION_ID).filter(|id| id.is_string()) {
                answer[OPERATION_ID] = operation.clone();
            }
            return tool_result(&answer, true);
        }
    };
    if reply["result"].is_object() {
        return reply["result"].clone();
    }
    let error = reply["error"]["message"].as_str().unwrap_or("no answer");
    tool_result(&json!({"message": format!("The note was not saved: {error}")}), true)
}

/// The tool result in the host's reply to a relayed `recall`. None: the host keeps no copy ([`NO_COPY_CODE`]), so the
/// session reads its copy itself. Any other error, no reply, or one that does not read, is a
/// retryable error: in a project with shared memory the copy holds other notes, so it never stands in for the host.
fn read(reply: Result<String, String>) -> Option<Value> {
    match parsed(reply) {
        Ok(reply) if reply["result"].is_object() => Some(reply["result"].clone()),
        // Only the host's own "no copy here" (an older host, or one outside a synced project) hands recall to the copy.
        // Any other error, such as a grant it refused, is no reason to read notes the session may not be meant to see.
        Ok(reply) if reply["error"]["code"] == NO_COPY_CODE => None,
        _ => Some(tool_result(
            &json!({"message": RECALL_UNREACHED, "retryable": true}),
            true,
        )),
    }
}

/// The JSON-RPC error code a host answers a relayed `recall` with when it keeps no copy of the notes.
pub const NO_COPY_CODE: i64 = -32601;

/// What `recall` answers when the machine's host did not.
const RECALL_UNREACHED: &str = "Could not reach this machine's host to recall the notes. Try again in a moment.";

/// What the machine's host answers a relayed write while no app of the person's is connected and it keeps no changes.
pub fn no_app(message: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": message["id"], "result": tool_result(&json!({"message": NO_APP}), true)})
}

/// What the machine's host answers a relayed call it handled itself: `result` is the answer, or why there is none.
pub fn kept(message: &Value, result: Result<Value, String>) -> Value {
    let result = match result {
        Ok(value) => tool_result(&value, false),
        Err(text) => tool_result(&json!({ "message": text }), true),
    };
    json!({"jsonrpc": "2.0", "id": message["id"], "result": result})
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;

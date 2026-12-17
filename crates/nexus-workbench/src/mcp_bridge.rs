//! The stdio sides of the app's tools that need no UI toolkit, shared by the desktop app's binary and `nexus-host`
//!: the app socket's address from a run's environment, the `nexus_browser` relay loop, and Gemini's form of
//! a tool schema. `nexus-desktop-mcp` re-exports them for the apps; `nexus-host` serves them on a person's own server,
//! which has no desktop binary. Each keeps the host a static binary: nothing here reads a keychain or a GUI.

use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::output_media::ARTIFACTS_DIR;

use crate::app_tools::{
    PULL_WATCH_TOOL_NAMES, RELEASE_TOOL_NAME, SECRET_TOOL_NAME, pull_watch_tool_definitions, release_tool_definition,
    secret_tool_definition,
};
use crate::mcp_servers::{
    APP_ADDRESS_VAR, APP_TOKEN_VAR, BROWSER_ADDRESS_VAR, BROWSER_ARG, BROWSER_TOKEN_VAR, BROWSER_WAIT,
    PULL_REQUEST_TOOLS, REPLY_WAIT, SECRET_TOOLS, SECRET_WAIT,
};

/// The app's socket and the run's credential for it, from the built-in server's environment
/// (`mcp_servers::with_app_tools`). A loopback address only.
pub fn app_socket_env() -> Option<(SocketAddr, String)> {
    socket_env(APP_ADDRESS_VAR, APP_TOKEN_VAR)
}

/// The app's socket and a credential for it, from the two variables named. A loopback address only.
pub fn socket_env(address_var: &str, token_var: &str) -> Option<(SocketAddr, String)> {
    let address = std::env::var(address_var).ok()?;
    let token = std::env::var(token_var).ok()?;
    address
        .parse::<SocketAddr>()
        .ok()
        .filter(|address| address.ip().is_loopback())
        .map(|address| (address, token))
}

/// `--browser-mcp`: relays each bounded message on stdin, with the credential from the environment, to the app's
/// socket, and prints its answer. `None` when not started with [`BROWSER_ARG`].
pub fn serve_browser() -> Option<i32> {
    if !std::env::args().any(|arg| arg == BROWSER_ARG) {
        return None;
    }
    let (Ok(address), Ok(token)) = (std::env::var(BROWSER_ADDRESS_VAR), std::env::var(BROWSER_TOKEN_VAR)) else {
        return Some(1);
    };
    let address: SocketAddr = match address.parse::<SocketAddr>() {
        Ok(address) if address.ip().is_loopback() => address,
        _ => return Some(1),
    };
    let mut input = BufReader::new(std::io::stdin());
    loop {
        let mut line = String::new();
        let count = match (&mut input).take(crate::app_socket::LIMIT + 1).read_line(&mut line) {
            Ok(0) => return Some(0),
            Ok(count) => count,
            Err(_) => return Some(1),
        };
        if count as u64 > crate::app_socket::LIMIT || !line.ends_with('\n') {
            return Some(1);
        }
        let Ok(mut message) = serde_json::from_str::<Value>(&line) else {
            return Some(1);
        };
        let save = match screenshot_file(&mut message) {
            Ok(save) => save,
            Err(error) => {
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":message["id"],"result":{"content":[{"type":"text","text":json!({"error":error}).to_string()}],"isError":true}})
                );
                continue;
            }
        };
        let reply = crate::app_socket::relay(
            &address,
            &json!({"token":token,"message":message}),
            BROWSER_WAIT + Duration::from_secs(30),
        );
        if message.get("id").is_none() {
            continue;
        }
        match reply {
            Ok(reply) => match (&save, std::env::current_dir()) {
                (Some(name), Ok(root)) => println!("{}", save_screenshot(reply.trim(), name, &root)),
                _ => println!("{}", reply.trim()),
            },
            Err(_) => println!(
                "{}",
                json!({"jsonrpc":"2.0","id":message["id"],"error":{"code":-32000,"message":"The session browser is unavailable."}})
            ),
        }
    }
}

/// `browser_screenshot`'s `filename`, taken out of the call (the app's browser only captures): the PNG's name under
/// `.nexus/artifacts/`, where the conversation shows an agent's media. A bare name (`login.png`) or that folder's path
/// (`.nexus/artifacts/login.png`); nothing else, so a call never writes outside the folder. `None` when the call
/// saves nothing.
fn screenshot_file(message: &mut Value) -> Result<Option<String>, String> {
    if message["method"] != "tools/call" || message["params"]["name"] != "browser_screenshot" {
        return Ok(None);
    }
    let Some(filename) = message["params"]["arguments"]
        .as_object_mut()
        .and_then(|arguments| arguments.remove("filename"))
    else {
        return Ok(None);
    };
    let filename = filename.as_str().unwrap_or_default();
    let filename = filename.strip_prefix("./").unwrap_or(filename);
    let name = filename
        .strip_prefix(ARTIFACTS_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(filename);
    let valid = (5..=100).contains(&name.len())
        && !name.starts_with('.')
        && name.to_ascii_lowercase().ends_with(".png")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(format!(
            "filename must be a .png file name of letters, digits, '.', '_' or '-' (such as login.png), saved under {ARTIFACTS_DIR}/."
        ));
    }
    Ok(Some(name.to_string()))
}

/// The app's answer to a screenshot, with its image saved as `name` under `root`'s `.nexus/artifacts/` and the saved
/// path added as text, for the agent to link. The image stays in the answer either way; a failed save says why.
fn save_screenshot(reply: &str, name: &str, root: &Path) -> String {
    let Ok(mut reply) = serde_json::from_str::<Value>(reply) else {
        return reply.to_string();
    };
    let Some(content) = reply["result"]["content"].as_array_mut() else {
        return reply.to_string();
    };
    let data = content
        .iter()
        .find(|item| item["type"] == "image")
        .and_then(|item| item["data"].as_str())
        .map(|data| base64::engine::general_purpose::STANDARD.decode(data));
    let note = match data {
        Some(Ok(bytes)) => {
            let dir = root.join(ARTIFACTS_DIR);
            match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(name), bytes)) {
                Ok(()) => json!({"saved": format!("{ARTIFACTS_DIR}/{name}")}),
                Err(error) => json!({"error": format!("The screenshot was not saved: {error}")}),
            }
        }
        _ => json!({"error": "The screenshot was not saved: the browser returned no image."}),
    };
    content.push(json!({"type":"text","text":note.to_string()}));
    reply.to_string()
}

/// Route pull request and secret tools through the authenticated socket. Ask the file owner about release support.
/// Without `relay` (no app socket), the server is the Gateway's alone.
pub fn route(
    message: &Value,
    gateway: impl FnOnce(&Value) -> Option<Value>,
    relay: Option<&dyn Fn(&Value) -> Value>,
) -> Option<Value> {
    let Some(relay) = relay else {
        return gateway(message);
    };
    let tool = message["params"]["name"].as_str().unwrap_or_default();
    match message["method"].as_str().unwrap_or_default() {
        "tools/call"
            if PULL_WATCH_TOOL_NAMES.contains(&tool) || tool == SECRET_TOOL_NAME || tool == RELEASE_TOOL_NAME =>
        {
            message.get("id")?;
            Some(relay(message))
        }
        "tools/list" => {
            let mut answer = gateway(message)?;
            if let Some(tools) = answer["result"]["tools"].as_array_mut() {
                tools.extend(pull_watch_tool_definitions());
                let probe = json!({"jsonrpc":"2.0","id":message["id"],"method":crate::secret_files::CAPABILITIES});
                let mut request = secret_tool_definition();
                if relay(&probe)["result"]["release"] == true {
                    if let Some(text) = request["description"].as_str() {
                        request["description"] = json!(format!(
                            "{text} Call release_secret with the returned grant_id as soon as the work finishes."
                        ));
                    }
                    tools.push(request);
                    tools.push(release_tool_definition());
                } else {
                    tools.push(request);
                }
            }
            Some(answer)
        }
        _ => gateway(message),
    }
}

/// Relays one call of the pull request tools or `request_secret` to the app's socket ([`app_socket_env`]), and
/// answers it. `request_secret` waits for the person: the app answers within its wait, so it reads a little longer.
pub fn relay_to_app(address: &SocketAddr, token: &str, message: &Value) -> Value {
    let (tools, wait) = if message["method"] == crate::secret_files::CAPABILITIES {
        (crate::secret_files::OWNER_TOOLS, Duration::from_secs(2))
    } else if message["params"]["name"] == RELEASE_TOOL_NAME {
        (crate::secret_files::OWNER_TOOLS, REPLY_WAIT)
    } else if message["params"]["name"] == SECRET_TOOL_NAME {
        (SECRET_TOOLS, SECRET_WAIT + Duration::from_secs(30))
    } else {
        (PULL_REQUEST_TOOLS, REPLY_WAIT)
    };
    let request = json!({"token": token, "tools": tools, "message": message});
    crate::app_socket::relayed(message, crate::app_socket::relay(address, &request, wait))
}

/// The built-in server's loop (`nexus_client::mcp::serve`'s): one JSON-RPC message a line in, its answer a line out,
/// each routed by [`route`]. A line that is not JSON gets a parse error.
pub fn serve_lines(
    input: impl BufRead,
    out: &mut dyn FnMut(&str),
    gateway: &dyn Fn(&Value) -> Option<Value>,
    relay: Option<&dyn Fn(&Value) -> Value>,
) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(message) => route(&message, gateway, relay),
            Err(_) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}})),
        };
        if let Some(answer) = answer {
            out(&answer.to_string());
        }
    }
}

/// A tool's input schema in the form Gemini's function calling takes (Antigravity's models): exactly one `type` per
/// property. The contract writes a nullable or mixed property as a type list (`["string", "null"]`), which Gemini
/// refuses, and with it the whole request; an `anyOf` of types is refused the same way. A list becomes its one type,
/// plus `nullable` when it named `null`. A property of several types is served as `string`: the contract's
/// number-or-string amounts (`monthlyUsd`, `amountUsd`) read a decimal string exactly. Everything else stays as it is.
pub fn gemini_schema(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::Array(types)) = map.get("type").cloned() {
                let named: Vec<&Value> = types.iter().filter(|t| *t != "null").collect();
                let one = match named.as_slice() {
                    [one] => Some((*one).clone()),
                    [] => None,
                    many => Some(
                        many.iter()
                            .find(|t| **t == "string")
                            .copied()
                            .unwrap_or(many[0])
                            .clone(),
                    ),
                };
                match one {
                    Some(one) => map.insert("type".into(), one),
                    None => map.remove("type"),
                };
                if named.len() < types.len() {
                    map.insert("nullable".into(), Value::Bool(true));
                }
            }
            for value in map.values_mut() {
                gemini_schema(value);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(gemini_schema),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(arguments: Value) -> Value {
        json!({"id":1,"method":"tools/call","params":{"name":"browser_screenshot","arguments":arguments}})
    }

    #[test]
    fn a_screenshot_filename_names_a_png_under_the_artifacts_folder_only() {
        let mut call = shot(json!({"filename":"login.png","tab":"t1"}));
        assert_eq!(screenshot_file(&mut call), Ok(Some("login.png".into())));
        // Taken out: the app's browser only captures.
        assert_eq!(call["params"]["arguments"], json!({"tab":"t1"}));
        for path in [".nexus/artifacts/flow-1.png", "./.nexus/artifacts/flow-1.png"] {
            assert_eq!(
                screenshot_file(&mut shot(json!({"filename":path}))),
                Ok(Some("flow-1.png".into()))
            );
        }
        assert_eq!(screenshot_file(&mut shot(json!({}))), Ok(None));
        assert_eq!(
            screenshot_file(
                &mut json!({"id":1,"method":"tools/call","params":{"name":"browser_read","arguments":{"filename":"a.png"}}})
            ),
            Ok(None)
        );
        for bad in [
            json!("../x.png"),
            json!("a/b.png"),
            json!("/tmp/x.png"),
            json!("C:\\x.png"),
            json!("x.jpg"),
            json!(".png"),
            json!(".hidden.png"),
            json!(3),
        ] {
            assert!(screenshot_file(&mut shot(json!({"filename":bad}))).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_saved_screenshot_is_written_and_named_in_the_answer() {
        let root = std::env::temp_dir().join(format!("nexus-shot-{}", std::process::id()));
        let reply = json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"image","data":"iVBORw==","mimeType":"image/png"}]}});
        let saved: Value =
            serde_json::from_str(&save_screenshot(&reply.to_string(), "login.png", &root)).expect("json");
        assert_eq!(
            std::fs::read(root.join(".nexus/artifacts/login.png")).expect("the file"),
            [0x89, b'P', b'N', b'G']
        );
        assert_eq!(saved["result"]["content"][0]["type"], "image");
        assert_eq!(
            saved["result"]["content"][1]["text"],
            json!({"saved":".nexus/artifacts/login.png"}).to_string()
        );
        // No image (the browser refused): the answer says it was not saved.
        let refused = json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"{}"}],"isError":true}});
        let answer: Value = serde_json::from_str(&save_screenshot(&refused.to_string(), "x.png", &root)).expect("json");
        assert!(
            answer["result"]["content"][1]["text"]
                .as_str()
                .is_some_and(|text| text.contains("not saved"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// `setPersonBudget`'s body as the contract writes it: a nullable string and a nullable number-or-string.
    #[test]
    fn gemini_schemas_take_one_type_per_property() {
        let mut schema = json!({"type": "object", "properties": {"body": {"type": "object", "properties": {
            "monthlyUsdDecimal": {"type": ["string", "null"], "pattern": "^[0-9]+$"},
            "monthlyUsd": {"type": ["number", "string", "null"]},
            "units": {"type": "array", "items": {"type": "object", "properties": {"level": {"type": ["integer", "null"]}}}},
            "name": {"type": "string"},
        }, "anyOf": [{"required": ["monthlyUsd"]}, {"required": ["monthlyUsdDecimal"]}]}}});
        gemini_schema(&mut schema);
        let body = &schema["properties"]["body"]["properties"];
        assert_eq!(
            body["monthlyUsdDecimal"],
            json!({"type": "string", "nullable": true, "pattern": "^[0-9]+$"})
        );
        // Several types: the string form, which the contract reads exactly (Gemini refuses an `anyOf` of types too).
        assert_eq!(body["monthlyUsd"], json!({"type": "string", "nullable": true}));
        assert_eq!(
            body["units"]["items"]["properties"]["level"],
            json!({"type": "integer", "nullable": true})
        );
        assert_eq!(body["name"], json!({"type": "string"}));
    }
}

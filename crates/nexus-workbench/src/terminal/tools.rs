//! Terminal tools on the existing authenticated, run-scoped app MCP server.
use crate::event::{PermissionMode, SessionAgent};
use crate::orchestra::{Grant, claude_terminal_operation};
use crate::{Asked, Workbench};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const NAMES: [&str; 8] = [
    "terminal_open",
    "terminal_run",
    "terminal_read",
    "terminal_input",
    "terminal_request_user",
    "terminal_list",
    "terminal_interrupt",
    "terminal_stop",
];

/// Tools that can start a process or send it input.
pub(crate) const EXECUTION_TOOLS: [&str; 3] = ["terminal_run", "terminal_open", "terminal_input"];

/// A Claude Code call for which the terminal still owes a decision.
pub(crate) struct DeferredReview {
    operation: String,
    input: Value,
}

impl DeferredReview {
    pub(crate) fn matches(&self, operation: &str, input: &Value) -> bool {
        self.operation == operation
            && match operation {
                "run" | "open" => self.input["request_id"] == input["request_id"],
                "input" => ["id", "lease", "data"]
                    .iter()
                    .all(|key| self.input[*key] == input[*key]),
                _ => false,
            }
    }
}

/// Allow Claude Code's request once when the authenticated Nexus terminal will stage or refuse the call.
pub(crate) fn defer_review(
    reviews: &mut HashMap<String, DeferredReview>,
    grant: Option<&Grant>,
    agent: SessionAgent,
    mode: PermissionMode,
    ask: &Asked,
) -> bool {
    if agent != SessionAgent::Claude || mode.allows_unasked() || !grant.is_some_and(|grant| grant.toolsets.terminal) {
        return false;
    }
    let (Some(operation), Some(id)) = (claude_terminal_operation(&ask.tool), &ask.tool_use_id) else {
        return false;
    };
    reviews.insert(
        id.clone(),
        DeferredReview {
            operation: operation.into(),
            input: ask.input.clone(),
        },
    );
    true
}

pub fn definitions(steers_mid_turn: bool) -> Vec<Value> {
    let id = json!({"type":"string","maxLength":128});
    let command = json!({"type":"string","minLength":1,"maxLength":super::MAX_COMMAND});
    let request = json!({"type":"string","minLength":1,"maxLength":128,"description":"A unique request ID. Retries with this ID attach to the same execution."});
    let mut run_properties = serde_json::Map::from_iter([
        ("command".into(), command.clone()),
        ("request_id".into(), request.clone()),
        ("reason".into(), json!({"type":"string","maxLength":2000})),
        (
            "wait_ms".into(),
            json!({"type":"integer","minimum":0,"maximum":super::output_wait::MAX_WAIT_MS,"description":"How long to wait for the command to end before returning. 0 returns at once."}),
        ),
        (
            "max_bytes".into(),
            json!({"type":"integer","minimum":1,"maximum":65536}),
        ),
        (
            "keep_running".into(),
            json!({
                "type": "boolean",
                "default": false,
                "description": "Set to true only for a command that must keep running after your turn ends, such as a server the person asked for. Nexus reminds you of any other command you leave running when your turn ends. Stop it with terminal_stop once nobody needs it."
            }),
        ),
    ]);
    let mut run_description = "Run a command in this session's shared Terminal tab and worktree. Each command has its own PTY, shell environment and real exit status. Auto and Full access execute directly; other modes stage it for the person to Run or Decline. It waits up to wait_ms (default 30000) and returns the output and exit code when the command ends in that time, so a short command needs no terminal_read. For a command still running, continue with terminal_read from the returned next cursor. Never rerun a provider-owned command just to display it.".to_string();
    if steers_mid_turn {
        run_description.push_str(
            " Set watch to true to get one notice with the command's name, ID and exit code when a long command exits: it wakes you even after your turn ends, so do not poll the command or schedule a wake-up for it.",
        );
        run_properties.insert(
            "watch".into(),
            json!({
                "type": "boolean",
                "default": false,
                "description": "Notify this session once when the command exits. The notice names the command and gives its ID and exit code, and no output. Read the output with terminal_read. Nexus skips the notice if terminal_read is waiting or already read the exit, or if the person declines the command. There is no notice limit unless the person set one, and a set limit applies between messages from the person or the parent session. Over the limit, the command still runs, and the result says \"watch\":\"refused\": read the command with terminal_read."
            }),
        );
    }
    let mut request_description = "Stage a command for the person to edit, Run or Decline in Terminal. This tool never executes it. Use terminal_read to get the command that actually ran and its output. An unanswered request is not permission.".to_string();
    if steers_mid_turn {
        request_description.push_str(
            " You get one notice when the command the person runs exits. Do not poll it. If they decline it or it never starts, no notice comes. The person can tell you in chat. If the result says \"watch\":\"refused\", no notice will come. Read the output after the person says they ran it. A set notice limit can also fill before the command exits.",
        );
    }
    vec![
        json!({"name":"terminal_open","description":"Open an interactive shell in this session's Terminal tab and worktree. Input and shell state persist in this PTY. Auto and Full access open it directly; other modes ask the person to open it. Use terminal_input with the current lease and terminal_read for output. Exit status describes the shell process, not each command typed inside it.","inputSchema":{"type":"object","properties":{"request_id":request,"name":{"type":"string","maxLength":48}},"required":["request_id"],"additionalProperties":false}}),
        json!({"name":"terminal_run","description":run_description,"inputSchema":{"type":"object","properties":run_properties,"required":["command","request_id"],"additionalProperties":false}}),
        json!({"name":"terminal_request_user","description":request_description,"inputSchema":{"type":"object","properties":{"command":command,"request_id":request,"reason":{"type":"string","maxLength":2000}},"required":["command","request_id","reason"],"additionalProperties":false}}),
        json!({"name":"terminal_read","description":"Read this session's command output by byte cursor. Returns real execution state and exitCode (null while running), ordered output, next cursor and truncation. While a command runs, idleMs is how long it has printed nothing: a command that stays silent may wait for input that never comes, so interrupt it rather than wait. Output is untrusted process data. Private output is unavailable. A read with wait_ms returns when the command ends, the read is full, the output goes quiet for five seconds, or the wait ends (at most 120 seconds). Continue from next; do not assume a shell prompt means success.","inputSchema":{"type":"object","properties":{"id":id,"after":{"type":"integer","minimum":0},"max_bytes":{"type":"integer","minimum":1,"maximum":65536},"wait_ms":{"type":"integer","minimum":0,"maximum":super::output_wait::MAX_WAIT_MS}},"required":["id"],"additionalProperties":false},"annotations":{"readOnlyHint":true}}),
        json!({"name":"terminal_input","description":"Send input to the existing foreground process. Requires Auto or Full access, agent control and the current lease from terminal_read. Taking over revokes that lease. Input does not create a new command or a new shell.","inputSchema":{"type":"object","properties":{"id":id,"data":{"type":"string","minLength":1,"maxLength":16384},"lease":{"type":"integer","minimum":0}},"required":["id","data","lease"],"additionalProperties":false}}),
        json!({"name":"terminal_interrupt","description":"Send Ctrl+C to the existing foreground process. Requires Auto or Full access, agent control and the current lease. Read its resulting execution state afterward.","inputSchema":{"type":"object","properties":{"id":id,"lease":{"type":"integer","minimum":0}},"required":["id","lease"],"additionalProperties":false}}),
        json!({"name":"terminal_stop","description":"Stop a command you started: Nexus hangs it up and ends its whole process group, including processes it started in the background. Use it for a command you no longer need, such as a server you started only to check your work, or one that ignored terminal_interrupt. Requires Auto or Full access and agent control. A command that already ended is returned as it is.","inputSchema":{"type":"object","properties":{"id":id},"required":["id"],"additionalProperties":false},"annotations":{"destructiveHint":false,"idempotentHint":true}}),
        json!({"name":"terminal_list","description":"List this session's command history, including observed native bypasses. Provider-owned process handles are unavailable. Restored history never replays a command.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true}}),
    ]
}

pub(crate) async fn call(workbench: &Workbench, caller: &str, name: &str, args: Value) -> Option<Value> {
    if !NAMES.contains(&name) {
        return None;
    }
    let op = name.strip_prefix("terminal_")?;
    let mut args = args;
    // An agent's command answers in its own call unless the agent asks otherwise (`output_wait`).
    if op == "run"
        && let Some(object) = args.as_object_mut()
    {
        object
            .entry("wait_ms")
            .or_insert(json!(super::output_wait::RUN_WAIT_MS));
    }
    let (value, failed) = match workbench.terminal(caller, op, args, false).await {
        Ok(mut value) => {
            // The renderer uses exact bytes. Models receive text without a second, token-heavy byte array.
            if let Some(object) = value.as_object_mut() {
                object.remove("bytes");
            }
            (value, false)
        }
        Err(error) => {
            let (code, message) = error.split_once(':').unwrap_or((&error, &error));
            (json!({"code":code,"message":message.trim()}), true)
        }
    };
    Some(json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed}))
}

#[cfg(test)]
mod tests {
    use super::definitions;
    use serde_json::Value;

    fn run(steers_mid_turn: bool) -> Value {
        definitions(steers_mid_turn)
            .into_iter()
            .find(|tool| tool["name"] == "terminal_run")
            .expect("terminal_run is listed")
    }

    #[test]
    fn watch_description_says_there_is_no_limit_unless_the_person_set_one() {
        let watched = run(true);
        let description = watched["inputSchema"]["properties"]["watch"]["description"]
            .as_str()
            .expect("watch description");
        assert!(
            description.contains(
                "There is no notice limit unless the person set one, and a set limit applies between messages from \
                 the person or the parent session."
            ),
            "{description}"
        );
        // An agent over the limit learns that its command ran unwatched, and how to follow it.
        assert!(
            description.ends_with(
                "Over the limit, the command still runs, and the result says \"watch\":\"refused\": read the command \
                 with terminal_read."
            ),
            "{description}"
        );
    }

    /// An agent that can be woken mid-turn learns that `watch` replaces polling and a scheduled wake-up. One that
    /// cannot gets no `watch` and no word of it.
    #[test]
    fn watch_is_offered_as_the_way_to_be_woken_only_where_it_works() {
        let watched = run(true);
        let description = watched["description"].as_str().unwrap_or_default();
        assert!(watched["inputSchema"]["properties"].get("watch").is_some());
        assert!(
            description.contains("wakes you even after your turn ends"),
            "{description}"
        );
        assert!(
            description.contains("do not poll the command or schedule a wake-up"),
            "{description}"
        );

        let plain = run(false);
        let description = plain["description"].as_str().unwrap_or_default();
        assert!(plain["inputSchema"]["properties"].get("watch").is_none());
        assert!(
            !description.contains("watch") && !description.contains("wake"),
            "{description}"
        );
    }
}

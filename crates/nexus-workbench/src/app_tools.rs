//! The built-in `nexus` server's own tools that the app answers, as data: their names, limits and `tools/list`
//! definitions. The pull request watch (`nexus-pull-requests`) and `request_secret` (`nexus-desktop-mcp`) re-export
//! them; `nexus-host` lists and relays them on a person's own server, where no desktop crate builds.

use std::time::Duration;

use serde_json::{Value, json};

use crate::mcp_servers::SECRET_WAIT;

/// The tools of the built-in `nexus` MCP server that reach the pull request watch: watch one, and list, attach and
/// detach the session's pull requests.
pub const PULL_WATCH_TOOL_NAMES: [&str; 5] = [
    "watch_pull_request",
    "unwatch_pull_request",
    "list_pull_requests",
    "attach_pull_requests",
    "detach_pull_requests",
];
/// The most pull requests one attach or detach call names.
pub const MAX_PULLS_PER_CALL: usize = 20;

/// The pull request tools' definitions, for the server's `tools/list`.
pub fn pull_watch_tool_definitions() -> Vec<Value> {
    let target = json!({"type": "object", "properties": {
        "url": {"type": "string", "description": "The pull request's GitHub URL, or the merge request's GitLab URL. Required for shared-folder sessions unless number is given; worktree sessions default to their branch."},
        "number": {"type": "integer", "minimum": 1, "description": "The pull request's number in this session's repository, when no url."},
    }, "additionalProperties": false});
    vec![
        json!({"name": PULL_WATCH_TOOL_NAMES[0],
            "description": format!("Watch this session's pull request, and get a message when a check fails, all checks pass, \
                a review or comment arrives, a merge conflict appears, or it merges or closes (which ends the watch). The \
                message comes as a new turn after the current one, never in the middle of it. Every change sends a \
                message, for as long as the watch runs. It works only while the person has \"Watch pull requests\" \
                on in Nexus's settings; with it off, the call is refused. Sessions on a remote machine, and computers \
                without the GitHub CLI (gh), or the GitLab CLI (glab) for a GitLab repository, are not watched."),
            "inputSchema": target,
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}),
        json!({"name": PULL_WATCH_TOOL_NAMES[1],
            "description": "Stop the watch this session started with watch_pull_request. The person's own \
                notifications go on.",
            "inputSchema": target,
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}),
        json!({"name": PULL_WATCH_TOOL_NAMES[2],
            "description": "List the pull requests attached to this session, with each one's number, title and state \
                as last read, and the ones detached from it. The app's sidebar and top bar show the attached ones.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}),
        json!({"name": PULL_WATCH_TOOL_NAMES[3],
            "description": format!("Attach pull requests to this session, such as one another session opened that \
                this session now works on. The app then shows them on this session, in the sidebar and the top bar, \
                and watches them for the person. Nothing changes on GitHub or GitLab. At most {MAX_PULLS_PER_CALL} per \
                call. A number is read in this session's repository; a URL may be any repository's."),
            "inputSchema": pull_list(),
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}),
        json!({"name": PULL_WATCH_TOOL_NAMES[4],
            "description": format!("Detach pull requests from this session: the app no longer shows or watches them \
                here, and does not attach one again when it finds it on this session's branch. Attach it again to undo. \
                Nothing changes on GitHub or GitLab: the pull request stays open. At most {MAX_PULLS_PER_CALL} per call."),
            "inputSchema": pull_list(),
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}),
    ]
}

/// The input of `attach_pull_requests` and `detach_pull_requests`: a list of URLs or numbers.
fn pull_list() -> Value {
    json!({"type": "object", "properties": {
        "pull_requests": {"type": "array", "minItems": 1, "maxItems": MAX_PULLS_PER_CALL,
            "items": {"type": ["string", "integer"]},
            "description": "Each pull request's GitHub URL, merge request's GitLab URL, or number in this session's \
                repository (42, \"#42\" or \"!42\")."},
    }, "required": ["pull_requests"], "additionalProperties": false})
}

/// `request_secret`'s name in the built-in server.
pub const SECRET_TOOL_NAME: &str = "request_secret";
/// How long a written secret file lives at most.
pub const SECRET_TTL: Duration = Duration::from_secs(15 * 60);
/// The longest secret name and reason a call may give.
pub const SECRET_MAX_NAME: usize = 80;
pub const SECRET_MAX_REASON: usize = 500;

/// `request_secret`'s definition, for the server's `tools/list`.
pub fn secret_tool_definition() -> Value {
    json!({"name": SECRET_TOOL_NAME,
        "description": format!("Ask the person for a secret (an API key, a password, a token) in a private card in this \
            session, instead of asking them to paste it into the chat. Wait for the answer, at most {} minutes. The \
            value never enters this conversation: you get the path of a file that holds it, readable only by this user, \
            deleted when this agent run ends or {} minutes after it is written. Read it only inside a shell command, \
            for example `API_KEY=\"$(cat <path>)\" the-command` or a tool's --from-file option. Never print it, echo \
            it, or copy it into files in the repository. In a cloud session, it works only while the person's Nexus app \
            is open.",
            SECRET_WAIT.as_secs() / 60, SECRET_TTL.as_secs() / 60),
        "inputSchema": {"type": "object", "properties": {
            "name": {"type": "string", "maxLength": SECRET_MAX_NAME, "description": "What the secret is, as the person knows it: \"OpenAI API key\", \"STRIPE_SECRET_KEY\"."},
            "reason": {"type": "string", "maxLength": SECRET_MAX_REASON, "description": "Why you need it, in one sentence the person reads before they answer."},
            "delivery": {"type": "string", "enum": ["file"], "description": "How you get it: \"file\", the path of a file that holds it (the only way, and the default)."},
        }, "required": ["name", "reason"], "additionalProperties": false},
        "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}})
}

pub const RELEASE_TOOL_NAME: &str = "release_secret";

pub fn release_tool_definition() -> Value {
    json!({"name":RELEASE_TOOL_NAME,
        "description":"Release a secret file as soon as you finish using it. Pass the grant_id from request_secret. Use all: true only when finished with every secret in this run. Repeating a release is safe.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "grant_id":{"type":"string","minLength":1,"description":"The grant ID returned by request_secret."},
            "all":{"type":"boolean","description":"Set true to release all secrets in this run."}
        }},
        "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":true,"openWorldHint":false}})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent learns that its pull request watch wakes it on every change, with no count of messages left.
    #[test]
    fn the_pull_request_watch_has_no_message_cap() {
        let tools = pull_watch_tool_definitions();
        let watch = tools
            .iter()
            .find(|tool| tool["name"] == PULL_WATCH_TOOL_NAMES[0])
            .expect("watch_pull_request is listed");
        let description = watch["description"].as_str().expect("description");
        assert!(
            description.contains("Every change sends a message, for as long as the watch runs."),
            "{description}"
        );
        assert!(!description.contains("At most"), "{description}");
    }

    /// The agent learns up front that the person's "Watch pull requests" switch gates the tool.
    #[test]
    fn the_pull_request_watch_names_the_switch_that_gates_it() {
        let tools = pull_watch_tool_definitions();
        let watch = tools
            .iter()
            .find(|tool| tool["name"] == PULL_WATCH_TOOL_NAMES[0])
            .expect("watch_pull_request is listed");
        let description = watch["description"].as_str().expect("description");
        assert!(description.contains("\"Watch pull requests\""), "{description}");
    }
}

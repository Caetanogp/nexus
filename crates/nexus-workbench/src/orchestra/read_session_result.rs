//! The MCP adapter for a page of a direct child's stored answer.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::Workbench;
use crate::event::SessionAgent;
use crate::linked::OrchError;

use super::tools::{NOT_THE_PERSON, bad, result, text_result};

pub const NAME: &str = "read_session_result";

/// Antigravity's app tools and their pre-approved grants stay on the existing crew catalog.
pub(super) fn supported(agent: SessionAgent) -> bool {
    agent != SessionAgent::Antigravity
}

pub(super) fn definition() -> Value {
    json!({
        "name": NAME,
        "title": "Read a truncated subsession answer or report",
        "description": format!(
            "Read the stored answer when a result preview offers {NAME}. Use its session and seq as session_id and \
             turn_end_seq (a report's seq is negative). Start at byte offset 0. The JSON answer gives text and \
             next_offset. Use that offset with the same session and sequence until next_offset is null. \
             {NOT_THE_PERSON}"
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "session_id": {"type": "string", "minLength": 1},
                "turn_end_seq": {"type": "integer"},
                "offset": {"type": "integer", "minimum": 0, "default": 0}
            },
            "required": ["session_id", "turn_end_seq"],
            "additionalProperties": false
        },
        "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    session_id: String,
    turn_end_seq: i64,
    #[serde(default)]
    offset: usize,
}

pub(super) async fn call(workbench: &Workbench, caller: &str, arguments: Option<&Value>, run: Option<&str>) -> Value {
    let input = arguments.and_then(|value| serde_json::from_value::<Input>(value.clone()).ok());
    let Some(input) = input.filter(|input| !input.session_id.is_empty() && input.turn_end_seq != 0) else {
        return result(Err(bad(
            "Use a session_id, the result's seq as turn_end_seq, and an optional byte offset.",
        )));
    };

    let workbench = workbench.clone();
    let caller = caller.to_owned();
    let run = run.map(str::to_owned);
    let page = tokio::task::spawn_blocking(move || {
        workbench.read_session_result_in_run(
            &caller,
            &input.session_id,
            input.turn_end_seq,
            input.offset,
            run.as_deref(),
        )
    })
    .await
    .map_err(|error| OrchError::from(error.to_string()))
    .and_then(|page| page);

    match page {
        // JSON keeps receipt lines inside the string. Escape tag delimiters so raw output has no result frames.
        Ok(page) => text_result(
            json!(page).to_string().replace('<', "\\u003c").replace('>', "\\u003e"),
            false,
        ),
        Err(error) => result(Err(error)),
    }
}

//! `keep_awake`: an agent on a cloud machine asks to keep the machine awake for work that the machine cannot see, such
//! as a deploy it waits on elsewhere or a service someone else uses. The hold is the machine's
//! ([`crate::machine_awake`]): the person sees it in the app and ends it with "Let it sleep". Work the machine sees
//! (a turn, a command left running, a sub-agent, a wake-up) already keeps it awake, so the tool says so.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::Workbench;
use crate::machine_awake::{HeldBy, MAX_HOLD, MachineAwake};

pub const NAME: &str = "keep_awake";

const MAX_MINUTES: u64 = MAX_HOLD.as_secs() / 60;

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "title": "Keep this cloud machine awake",
        "description": format!(
            "Keeps this cloud machine awake for minutes, at most {MAX_MINUTES}, even when no agent works. Use it only \
             for work the machine cannot see, such as waiting on a deploy or serving a preview someone uses. A turn, \
             a command left running, a sub-agent and a wake-up already keep the machine awake: do not call it for \
             them. A hold that ends later stays. The person sees the hold and its reason, and can end it. \
             minutes 0 ends a hold an agent set."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "minutes": {"type": "integer", "minimum": 0, "maximum": MAX_MINUTES,
                    "description": "How long from now. 0 ends a hold an agent set."},
                "reason": {"type": "string", "minLength": 1, "maxLength": 200,
                    "description": "What the machine stays awake for, for the person."}
            },
            "required": ["minutes", "reason"],
            "additionalProperties": false
        },
        "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
    })
}

fn refusal(code: &str, message: impl Into<String>) -> Value {
    let error = json!({"code": code, "message": message.into()});
    json!({"content": [{"type": "text", "text": error.to_string()}], "isError": true})
}

fn parse(args: &Map<String, Value>) -> Result<(u64, String), String> {
    if args.keys().any(|key| key != "minutes" && key != "reason") {
        return Err("keep_awake only accepts minutes and reason.".into());
    }
    let minutes = args
        .get("minutes")
        .and_then(Value::as_u64)
        .filter(|minutes| *minutes <= MAX_MINUTES)
        .ok_or_else(|| format!("minutes is a whole number from 0 to {MAX_MINUTES}."))?;
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty() && reason.chars().count() <= 200)
        .ok_or("reason is text of 1 to 200 characters.")?;
    Ok((minutes, reason.to_string()))
}

/// Calls the tool for session `caller` at `now` (epoch ms).
pub(crate) fn call(workbench: &Workbench, caller: &str, args: &Map<String, Value>, now: i64) -> Value {
    apply(workbench.machine_awake().as_deref(), caller, args, now)
}

/// The tool's answer on the machine's state `awake` (None: not a cloud machine).
fn apply(awake: Option<&MachineAwake>, caller: &str, args: &Map<String, Value>, now: i64) -> Value {
    let Some(awake) = awake else {
        return refusal("not_cloud", "Only a cloud machine keeps itself awake on request.");
    };
    let (minutes, reason) = match parse(args) {
        Ok(parsed) => parsed,
        Err(message) => return refusal("bad_input", message),
    };
    let answer = if minutes == 0 {
        match awake.hold(now) {
            Some(hold) if hold.by == HeldBy::Person => {
                return refusal("person_hold", "The person's hold stays: only the person ends it.");
            }
            _ => awake.release(now).map(|_| Value::Null),
        }
    } else {
        awake
            .keep_awake(Duration::from_secs(minutes * 60), HeldBy::Agent, &reason, caller, now)
            .map(|hold| json!(hold))
    };
    match answer {
        Ok(hold) => json!({"content": [{"type": "text", "text": json!({"hold": hold}).to_string()}], "isError": false}),
        Err(message) => refusal("not_saved", message),
    }
}

#[cfg(test)]
#[path = "keep_awake_tests.rs"]
mod tests;

//! The app toolset: `find_app_action` and `do_app_action`, the two tools through which an agent reaches the action
//! catalog ([`crate::app_actions`]). Two tools whatever the catalog holds, so the context they cost stays flat.
//!
//! Every `do_app_action` passes the policy gate first: the action exists, the caller is in the signed-in organization,
//! a change is refused in Plan mode, and each target is one the person owns ([`Owned`]).

use serde_json::{Map, Value, json};

use super::{AppActions, tools::result};
use crate::Workbench;
use crate::app_actions::{self, Action, Owned, Runs, Tier};
use crate::linked::{OrchCode, OrchError};

pub const FIND: &str = "find_app_action";
pub const DO: &str = "do_app_action";
/// The toolset's tools, in the order `tools/list` gives them.
pub const NAMES: [&str; 2] = [FIND, DO];

/// The toolset's line in the server's `instructions`.
pub const INSTRUCTIONS: &str = "To change the Nexus app for the person (archive, pin, rename, snooze or open sessions; \
    create, pin, archive or fold projects; open or change Settings), find the action with find_app_action, then run it \
    with do_app_action.";

/// Keep proposal payloads out of the transcript, even if validation refuses them.
pub(crate) fn redact_arguments(event: &mut crate::event::WbEvent) {
    use crate::event::WbEvent;
    let (tool, input) = match event {
        WbEvent::Tool { name, input, .. } => (name, input),
        WbEvent::Approval { tool, input, .. } => (tool, input),
        _ => return,
    };
    if (tool == DO || tool.ends_with("_do_app_action") || tool.ends_with("/do_app_action"))
        && let Some(id @ (app_actions::mcp::ADD | app_actions::acp_setup::PROPOSE)) =
            input.get("id").and_then(Value::as_str)
    {
        *input = json!({"id": id});
    }
}

pub(crate) fn definitions() -> Vec<Value> {
    vec![
        find_definition(),
        json!({
            "name": DO,
            "title": "Run a Nexus app action",
            "description": "Runs a Nexus app action from find_app_action.",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}, "args": {"type": "object"}},
                "required": ["id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false},
        }),
    ]
}

pub(crate) fn find_definition() -> Value {
    json!({
        "name": FIND,
        "title": "Find a Nexus app action",
        "description": "Finds the Nexus app actions available to this session. Returns each id, summary, and args schema.",
        "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "additionalProperties": false},
        "annotations": {"readOnlyHint": true, "openWorldHint": false},
    })
}

/// Answers `name` for session `caller`. None: not one of this toolset's tools.
pub(crate) async fn call(
    workbench: &Workbench,
    caller: &str,
    grant: Option<&super::Grant>,
    name: &str,
    args: &Map<String, Value>,
) -> Option<Value> {
    let answer = match name {
        FIND => find(
            args,
            grant.is_none_or(|grant| grant.toolsets.app == AppActions::Full),
            grant.is_some_and(|grant| app_actions::mcp::available(workbench, caller, grant)),
            app_actions::acp_setup::available(workbench, caller, grant).await,
        ),
        DO => {
            let id = args.get("id").and_then(Value::as_str);
            let acp_setup = id
                .and_then(app_actions::action)
                .is_some_and(|action| matches!(action.runs, Runs::AcpSetup(_)));
            let origin = grant
                .filter(|_| matches!(id, Some(app_actions::mcp::ADD | app_actions::mcp::STATUS)))
                .and_then(|grant| app_actions::mcp::origin(workbench, caller, grant));
            let acp_turn = (id == Some(app_actions::acp_setup::PROPOSE))
                .then(|| app_actions::acp_setup::received_turn(workbench, caller, grant))
                .flatten();
            let workbench = workbench.clone();
            let caller = caller.to_string();
            let args = args.clone();
            let grant = grant.cloned();
            // Store work is blocking (SQLite): off the async workers.
            nexus_task::spawn_blocking(move || {
                run(&workbench, &caller, grant.as_ref(), origin.as_ref(), &args, acp_turn)
            })
            .await
            .unwrap_or_else(|error| {
                if acp_setup {
                    Ok(app_actions::acp_setup::unavailable())
                } else {
                    Err(OrchError::from(error.to_string()))
                }
            })
        }
        _ => return None,
    };
    Some(result(answer))
}

fn find(args: &Map<String, Value>, full: bool, mcp_setup: bool, acp_setup: bool) -> Result<Value, OrchError> {
    let query = app_actions::query_arg(args)?;
    let actions: Vec<Value> = app_actions::find(query)
        .into_iter()
        .filter(|action| match action.runs {
            Runs::Mcp(_) => mcp_setup,
            Runs::AcpSetup(_) => acp_setup,
            Runs::Store(_) if action.id == app_actions::acp_setup::LIST_PROFILES => full && acp_setup,
            Runs::Store(_) | Runs::Window(_) | Runs::Undo => full,
        })
        .map(|action| action.describe())
        .collect();
    Ok(json!({ "actions": actions }))
}

fn run(
    workbench: &Workbench,
    caller: &str,
    grant: Option<&super::Grant>,
    origin: Option<&app_actions::setup_rights::Origin>,
    args: &Map<String, Value>,
    acp_turn: Option<String>,
) -> Result<Value, OrchError> {
    let id = match args.get("id") {
        Some(Value::String(id)) => id.as_str(),
        _ => {
            return Err(OrchError::new(
                OrchCode::BadInput,
                "id is an action id from find_app_action.",
            ));
        }
    };
    let Some(action) = app_actions::action(id) else {
        return Err(OrchError::new(
            OrchCode::UnknownAction,
            format!("No action has the id {id}. Call find_app_action."),
        ));
    };
    if let Runs::AcpSetup(action) = action.runs {
        return Ok(action.run(workbench, caller, grant, args.get("args"), acp_turn));
    }
    let args = args.get("args").unwrap_or(&Value::Null);
    if let Runs::Mcp(action) = action.runs {
        return Ok(action.run(workbench, caller, grant, origin, args));
    }
    if grant.is_some_and(|grant| grant.toolsets.app != AppActions::Full) {
        return Err(OrchError::new(
            OrchCode::UnknownAction,
            "Only setup actions are available in this session.",
        ));
    }
    if action.id == app_actions::acp_setup::LIST_PROFILES
        && !app_actions::acp_setup::available_now(workbench, caller, grant)
    {
        return Ok(app_actions::acp_setup::unavailable());
    }
    let title = gate(workbench, caller, action)?;
    if let Runs::Undo = action.runs {
        let token = match args.get("token") {
            Some(Value::String(token)) => token,
            _ => return Err(OrchError::new(OrchCode::BadInput, "token is the undo token.")),
        };
        let result = workbench.undo_app_action(token, Some(caller))?;
        workbench.tell_app_action(caller, &title, action, &result, None);
        return Ok(json!({"status": "done", "result": result}));
    }
    if action.tier == Tier::Confirm {
        // The person answers on a card; the agent hears the answer as a message.
        return workbench.ask_app_action(caller, action, args.clone());
    }
    let targets = Owned::new(workbench);
    let outcome = match action.runs {
        // The window that shows the caller runs it; none open answers `ui_unavailable`.
        Runs::Window(run) => {
            app_actions::window::run_window(workbench, &targets, caller, run, &app_actions::args_object(args)?)?
        }
        _ => app_actions::run_store(workbench, &targets, action, args)?,
    };
    if action.tier == Tier::Read || outcome.undo.is_empty() {
        // A read, or a change that changed nothing: nothing to show or undo.
        return Ok(json!({"status": "done", "result": outcome.result}));
    }
    let token = workbench.keep_app_undo(caller, outcome.undo);
    workbench.tell_app_action(caller, &title, action, &outcome.result, Some(token.clone()));
    Ok(json!({"status": "done", "result": outcome.result, "undo": token}))
}

/// The policy gate: the caller is in the signed-in organization, and only reads run in Plan mode. Answers the
/// caller's title, which names it in the person's notices.
fn gate(workbench: &Workbench, caller: &str, action: &Action) -> Result<String, OrchError> {
    let record = workbench.record(caller)?;
    if !workbench.in_scope(&record.scope) {
        return Err(OrchError::new(
            OrchCode::OrgMismatch,
            "This session is not in the organization Nexus is signed in to.",
        ));
    }
    match action.tier {
        Tier::Read => {}
        Tier::Reversible | Tier::Confirm => {
            workbench.check_plan_mutation(&record, "change the Nexus app")?;
        }
    }
    Ok(record.summary.title)
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;

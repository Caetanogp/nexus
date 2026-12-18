use serde_json::{Value, json};

use crate::{
    Store,
    app_actions::{self, ActionQuery, Tier},
    linked::{OrchCode, OrchError},
    local_acp::Run,
    orchestra::actions::{DO, FIND, find_definition},
};

const CURRENT: &str = "session.current";
const SUMMARY: &str = "Read this local ACP session's ID, title, and registered project ID.";

pub(super) enum Tool {
    Find,
    Read,
}

impl Tool {
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            FIND => Some(Self::Find),
            DO => Some(Self::Read),
            _ => None,
        }
    }

    pub(super) fn call(self, run: &Run, store: &Store, args: &Value) -> Result<Value, OrchError> {
        let args = app_actions::args_object(args)?;
        match self {
            Self::Find => {
                let query = ActionQuery::new(app_actions::query_arg(&args)?);
                let actions: Vec<Value> = query
                    .score(CURRENT, SUMMARY)
                    .map(|_| app_actions::describe_action(CURRENT, SUMMARY, Tier::Read, no_args()))
                    .into_iter()
                    .collect();
                Ok(json!({"actions": actions}))
            }
            Self::Read => {
                if args.get("id").and_then(Value::as_str) != Some(CURRENT) {
                    return Err(OrchError::new(
                        OrchCode::UnknownAction,
                        "Call find_app_action for the available action.",
                    ));
                }
                if !args.iter().all(|(name, value)| {
                    name == "id" || name == "args" && value.as_object().is_some_and(|args| args.is_empty())
                }) {
                    return Err(OrchError::new(
                        OrchCode::BadInput,
                        "This action takes no target or arguments.",
                    ));
                }
                let session = run.current_thread(store)?;
                Ok(json!({"status": "done", "result": {
                    "id": session.id, "title": session.title, "projectId": session.project_id,
                }}))
            }
        }
    }
}

pub(super) fn definitions() -> [Value; 2] {
    [
        find_definition(),
        json!({
            "name": DO,
            "description": SUMMARY,
            "inputSchema": {
                "type": "object", "properties": {"id": {"const": CURRENT}, "args": no_args()},
                "required": ["id"], "additionalProperties": false,
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": false},
        }),
    ]
}

fn no_args() -> Value {
    json!({"type": "object", "additionalProperties": false})
}

#[cfg(test)]
#[test]
fn the_builtin_catalog_does_not_claim_the_local_session_action() {
    assert!(app_actions::action(CURRENT).is_none());
}

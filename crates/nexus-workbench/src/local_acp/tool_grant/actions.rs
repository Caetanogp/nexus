use serde_json::{Value, json};

use crate::local_acp::Run;
use crate::orchestra::actions::{DO, FIND};
use crate::{Store, Workbench};

const CURRENT: &str = "session.current";
const SUMMARY: &str = "Read the current local ACP session ID, title, and registered project ID.";
pub(super) const INSTRUCTIONS: &str =
    "Use find_app_action to discover scoped reads, then do_app_action to read your current local ACP session.";

pub(super) struct Caller<'a> {
    pub(super) run: &'a Run,
    pub(super) project: &'a str,
}

impl Caller<'_> {
    pub(super) fn title(&self, store: &Store) -> crate::Result<Option<String>> {
        self.run.scoped_title(store, self.project)
    }

    pub(super) fn call(&self, wb: &Workbench, tool: Tool, args: &Value) -> Result<Value, String> {
        let args = crate::app_actions::args_object(args).map_err(|error| error.to_string())?;
        match tool {
            Tool::Find => {
                let query = match args.get("query") {
                    Some(Value::String(query)) if args.len() == 1 => query.trim().to_ascii_lowercase(),
                    None if args.is_empty() => String::new(),
                    _ => return Err("Supply only an optional text query.".into()),
                };
                let actions = if CURRENT.contains(&query) || SUMMARY.to_ascii_lowercase().contains(&query) {
                    vec![json!({"id": CURRENT, "summary": SUMMARY, "tier": "read", "args": no_args()})]
                } else {
                    Vec::new()
                };
                Ok(json!({"actions": actions}))
            }
            Tool::Read => {
                if args.get("id").and_then(Value::as_str) != Some(CURRENT) {
                    return Err("This action is outside the local ACP grant. Call find_app_action.".into());
                }
                if !args.iter().all(|(key, value)| {
                    key == "id" || key == "args" && value.as_object().is_some_and(|args| args.is_empty())
                }) {
                    return Err("The current session action takes no target or arguments.".into());
                }
                let title = wb
                    .reader()
                    .open_project_grant_store()
                    .and_then(|store| self.title(&store))
                    .ok()
                    .flatten()
                    .ok_or("The current local ACP session is unavailable.")?;
                Ok(json!({"status": "done", "result": {
                    "id": self.run.id(), "title": title, "projectId": self.project
                }}))
            }
        }
    }
}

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
}

pub(super) fn definitions() -> [Value; 2] {
    [
        json!({
            "name": FIND,
            "description": "Find read actions available to this local ACP session.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": DO,
            "description": SUMMARY,
            "inputSchema": {"type": "object", "properties": {"id": {"const": CURRENT}, "args": no_args()},
                "required": ["id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
    ]
}

fn no_args() -> Value {
    json!({"type": "object", "additionalProperties": false})
}

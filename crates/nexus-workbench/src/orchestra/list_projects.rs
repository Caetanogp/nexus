//! The schema and arguments for discovering subsession targets.

use serde_json::{Map, Value, json};

use super::tools::bad;
use crate::Workbench;
use crate::linked::OrchError;

pub const LIST_PROJECTS: &str = "list_projects";
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

pub(super) fn definition() -> Value {
    json!({
        "name": LIST_PROJECTS,
        "title": "List projects",
        "description": "Lists the projects open in Nexus on the computer this session runs on. Pass start_with as \
                        start_session's project. When can_start is false, refusal gives the project error a start would \
                        return. Other limits such as depth, spend and worktrees can still refuse a start. The person \
                        can unarchive a project in the app to make it visible here. With cross-project subsessions off, \
                        only this session's project is listed. This session's own project is not listed when it is \
                        archived, but start_session without project still runs there. A project whose folder is not \
                        a git repository has repos: the folder names of the repositories in it, which start_session \
                        takes as repo.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Match part of the name, GitHub owner/repo or folder in any case."},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "default": DEFAULT_LIMIT}
            },
            "additionalProperties": false
        },
        "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}
    })
}

pub(super) async fn call(workbench: &Workbench, caller: &str, args: &Map<String, Value>) -> Result<Value, OrchError> {
    let (query, limit) = parse(args)?;
    workbench.list_projects(caller, query, limit).await
}

fn parse(args: &Map<String, Value>) -> Result<(Option<&str>, usize), OrchError> {
    if args.keys().any(|key| key != "query" && key != "limit") {
        return Err(bad("list_projects only accepts query and limit."));
    }
    let query = args
        .get("query")
        .map(|value| value.as_str().ok_or_else(|| bad("query is a string.")))
        .transpose()?;
    let limit = match args.get("limit") {
        Some(value) => value
            .as_u64()
            .filter(|limit| (1..=MAX_LIMIT as u64).contains(limit))
            .ok_or_else(|| bad(format!("limit is an integer from 1 to {MAX_LIMIT}.")))? as usize,
        None => DEFAULT_LIMIT,
    };
    Ok((query, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linked::OrchCode;

    #[test]
    fn accepts_only_a_string_query_and_a_bounded_integer_limit() {
        assert_eq!(parse(&Map::new()).expect("defaults"), (None, 50));
        for limit in [1, 200] {
            let args = json!({"query": "Café", "limit": limit});
            assert_eq!(
                parse(args.as_object().expect("object")).expect("valid"),
                (Some("Café"), limit)
            );
        }
        for args in [
            json!({"query": null}),
            json!({"query": 42}),
            json!({"limit": null}),
            json!({"limit": "50"}),
            json!({"limit": 1.5}),
            json!({"limit": -1}),
            json!({"limit": 0}),
            json!({"limit": 201}),
            json!({"extra": true}),
        ] {
            assert_eq!(
                parse(args.as_object().expect("object")).expect_err("invalid").code,
                OrchCode::BadInput,
                "{args}"
            );
        }
    }
}

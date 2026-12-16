use serde_json::json;

use super::{ASKS, CHECK_USAGE, NAMES, SubsessionAgents, list};
use crate::event::SessionAgent;

#[test]
fn check_usage_definition_is_read_only_and_has_only_optional_filters() {
    let definitions = list(SubsessionAgents::all().with(SessionAgent::Codex, false));
    let definition = definitions
        .iter()
        .find(|tool| tool["name"] == "check_usage")
        .expect("check_usage definition");
    let mut agents = vec!["claude", "codex", "nexus", "antigravity"];
    if cfg!(feature = "opencode") {
        agents.push("opencode");
    }
    if cfg!(feature = "grok") {
        agents.push("grok");
    }
    assert_eq!(
        *definition,
        json!({
            "name": "check_usage",
            "title": "Check plan usage",
            "description": "Reports plan usage for proposed subsessions on this session's route. Information only. It blocks nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent": {
                        "type": "string",
                        "enum": agents,
                        "description": "A built-in session agent ID. Omit it to see all agents."
                    },
                    "model": {
                        "type": "string",
                        "minLength": 1,
                        "description": "A model name or ID to match against the plan's limits."
                    }
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}
        })
    );
    assert_eq!(NAMES.len(), 20);
    assert!(!ASKS.contains(&CHECK_USAGE));
}

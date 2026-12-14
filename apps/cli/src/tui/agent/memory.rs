//! Native shared memory tools and startup instructions for the Nexus agent.

use std::{path::Path, sync::LazyLock};

use nexus_agent_memory::{
    Sharing,
    tools::{self, AGENT_ENV, SESSION_ENV, SHARING_ENV, Session, ToolNames},
};
use serde_json::{Value, json};

use super::{
    prompt::Host,
    tools::{Action, Ask, Decision, call_named, clip},
};

const AGENT: &str = "nexus";
static DEFINITIONS: LazyLock<[Value; tools::NAMES.len()]> = LazyLock::new(tools::definitions);

pub fn load(
    host: Host,
    workspace: &Path,
    session_id: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Session> {
    let launch_session = match host {
        Host::Terminal => None,
        Host::Desktop if env(AGENT_ENV).as_deref() == Some(AGENT) => env(SESSION_ENV),
        Host::Desktop | Host::Program => return None,
    };
    // A cloud copy normally reads all its notes. The launch can still turn memory off.
    if env(SHARING_ENV).is_some_and(|mode| Sharing::from_env_value(&mode) == Sharing::Off) {
        return None;
    }
    let session_id = launch_session
        .or_else(|| session_id.map(String::from))
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let session = Session::from_mcp_env(workspace, &|name| match name {
        AGENT_ENV => Some(AGENT.into()),
        SESSION_ENV => Some(session_id.clone()),
        name => env(name),
    })?;
    (session.sharing != Sharing::Off).then_some(session)
}

pub fn append_startup(prompt: &mut String, workspace: &Path, session: &Session) {
    match session
        .store
        .launch_instructions(workspace, session.sharing, AGENT, ToolNames::Native, false)
    {
        Ok(notes) if !notes.is_empty() => {
            prompt.push_str("\n\n");
            prompt.push_str(&notes);
        }
        Ok(_) => {}
        Err(error) => eprintln!("Could not load shared memory: {error}"),
    }
}

pub fn specs() -> impl Iterator<Item = Value> {
    DEFINITIONS.iter().map(|spec| {
        json!({
            "type": "function",
            "function": {
                "name": spec["name"],
                "description": spec["description"],
                "parameters": spec["inputSchema"],
            }
        })
    })
}

pub fn run(
    session: &Session,
    name: &str,
    arguments: &str,
    ask: &mut dyn FnMut(Ask) -> Decision,
) -> Option<(String, Action)> {
    let spec = DEFINITIONS.iter().find(|spec| spec["name"] == name)?;
    let ask = (spec["annotations"]["readOnlyHint"] != true).then_some(ask);
    Some(call_named(name, arguments, ask, |args| {
        session.call(name, args).map(|output| clip(&output.to_string()))
    }))
}

#[cfg(test)]
#[path = "memory_tests.rs"]
pub(super) mod tests;

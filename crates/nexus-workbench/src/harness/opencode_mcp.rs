//! OpenCode's permission actions and ACP wrapper for MCP tool calls.

use std::borrow::Cow;
#[cfg(feature = "opencode")]
use std::sync::LazyLock;

#[cfg(feature = "opencode")]
use serde_json::Map;
use serde_json::Value;

use crate::acp::{McpTool, mcp_name_segment, tool_content_text};
#[cfg(feature = "opencode")]
use crate::mcp_servers::{BUILTIN, SessionMcp, nexus_tools_safe_without_approval};
#[cfg(feature = "opencode")]
use crate::orchestra::{self, SERVER, Toolsets};
#[cfg(feature = "opencode")]
use crate::{event::PermissionMode, terminal};

#[cfg(feature = "opencode")]
static NEXUS_READS: LazyLock<std::collections::BTreeSet<String>> = LazyLock::new(nexus_tools_safe_without_approval);

/// The tool actions the OpenCode opt-in permits when Nexus adds the server.
#[cfg(feature = "opencode")]
pub fn opencode_read_actions() -> impl Iterator<Item = String> {
    let all = Toolsets {
        crew: true,
        report: true,
        terminal: true,
        ..Default::default()
    };
    nexus_read_actions()
        .chain(app_allows(all, PermissionMode::Plan, true).map(|tool| format!("{SERVER}_{}", sanitize(&tool))))
}

#[cfg(feature = "opencode")]
fn nexus_read_actions() -> impl Iterator<Item = String> {
    NEXUS_READS.iter().map(|tool| format!("{BUILTIN}_{}", sanitize(tool)))
}

/// OpenCode matches the last rule and keeps case and hyphens in MCP actions.
/// See https://opencode.ai/docs/permissions/#actions.
#[cfg(feature = "opencode")]
pub(super) fn permissions(mcp: &SessionMcp, mode: PermissionMode, allow_reads: bool) -> Map<String, Value> {
    let effect = super::opencode::mcp_effect(mode);
    let names = mcp.names();
    let mut rules = Map::new();
    let prefix = |server: &str| format!("{}_", sanitize(server));
    let app_tools = mcp.app_servers.session_tools;
    let mut custom_prefixes = Vec::new();
    let builtin = mcp.has_builtin_nexus();
    for name in &names {
        let prefix = prefix(name);
        rules.insert(format!("{prefix}*"), Value::String(effect.into()));
        if !(name == BUILTIN && builtin || name == SERVER && app_tools.is_some()) {
            custom_prefixes.push(prefix);
        }
    }
    if allow_reads && builtin {
        for action in nexus_read_actions() {
            // A configured server may share an action namespace with the built-in one.
            if !custom_prefixes.iter().any(|prefix| action.starts_with(prefix)) {
                rules.insert(action, Value::String("allow".into()));
            }
        }
    }
    if let Some(toolsets) = app_tools {
        for tool in app_allows(toolsets, mode, allow_reads) {
            let action = format!("{SERVER}_{}", sanitize(&tool));
            if !custom_prefixes.iter().any(|prefix| action.starts_with(prefix)) {
                rules.insert(action, Value::String("allow".into()));
            }
        }
    }
    if app_tools.is_some_and(|tools| tools.terminal) && mode != PermissionMode::BypassPermissions {
        for tool in terminal::lease_write_tools() {
            rules.insert(format!("{SERVER}_{tool}"), Value::String("deny".into()));
        }
    }
    rules
}

#[cfg(feature = "opencode")]
pub(super) fn app_allows(toolsets: Toolsets, mode: PermissionMode, allow_reads: bool) -> impl Iterator<Item = String> {
    orchestra::definitions(toolsets, false, crate::linked::SubsessionAgents::all())
        .into_iter()
        .filter_map(move |tool| {
            let name = tool["name"].as_str()?;
            (allow_reads && (tool["annotations"]["readOnlyHint"] == true || orchestra::tools::delivers_result(name))
                || mode != PermissionMode::Plan && terminal::stages_command_tool(name)
                || app_action_allowed(name, mode))
            .then(|| name.to_owned())
        })
}

/// The app actions run unasked, as Claude Code and Codex pre-allow them: `do_app_action`'s policy gate decides what
/// runs, and each change shows the person an Undo notice. `find_app_action` only reads the catalog. In Plan (and in
/// OpenCode's plan agent) `do_app_action` follows the server's deny, since the gate reads the session's mode, not the
/// agent's.
#[cfg(feature = "opencode")]
fn app_action_allowed(name: &str, mode: PermissionMode) -> bool {
    use orchestra::actions::{DO, FIND};
    name == FIND || name == DO && mode != PermissionMode::Plan
}

pub(super) fn app_server_name(name: &str) -> bool {
    let name = sanitize(name).to_ascii_lowercase();
    name == crate::orchestra::SERVER
        || name
            .strip_prefix(crate::orchestra::SERVER)
            .is_some_and(|suffix| suffix.starts_with('_'))
}

fn sanitize(name: &str) -> String {
    name.chars().map(|c| if name_char(c) { c } else { '_' }).collect()
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

fn tool_calls(output: &Value) -> Option<&[Value]> {
    Some(output.pointer("/metadata/toolCalls")?.as_array()?.as_slice())
}

pub(super) fn tool_name<'a>(update: &'a Value, servers: &[String]) -> Option<McpTool<'a>> {
    if update["kind"] == "execute" {
        return None;
    }
    let [call] = tool_calls(&update["rawOutput"])? else {
        return None;
    };
    let (server, tool) = call["tool"].as_str()?.split_once('.')?;
    let input = call.get("input").map(Cow::Borrowed);
    if !mcp_name_segment(server)
        || !mcp_name_segment(tool)
        || server.ends_with('_')
        || tool.starts_with('_')
        || !servers.iter().any(|name| name == server)
    {
        return None;
    }
    Some(McpTool {
        name: format!("mcp__{server}__{tool}"),
        input,
    })
}

/// Execute puts its call metadata in rawOutput and the result text in ACP content.
pub(super) fn tool_output<'a>(raw: &Value, content: &'a [Value]) -> Option<&'a str> {
    tool_calls(raw)?;
    let [entry] = content else { return None };
    tool_content_text(entry)
}

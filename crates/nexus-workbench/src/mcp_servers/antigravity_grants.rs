use serde_json::Value;

use super::{BROWSER, BUILTIN, nexus_tools_safe_without_approval};
use crate::{browser_routing, linked::SubsessionAgents, orchestra};

/// Built-in MCP servers with Antigravity tool grants.
pub const ANTIGRAVITY_GRANT_SERVERS: [&str; 3] = [BUILTIN, orchestra::SERVER, BROWSER];

/// These grants skip Antigravity's check in Auto and Default, as the live probe confirmed.
/// Grant only read-only tools. Terminal tools are excluded on purpose.
/// Confirm a tool has no side effects before adding its name to the expected set.
pub fn antigravity_allow_rules() -> Vec<String> {
    let mut rules: Vec<_> = nexus_tools_safe_without_approval()
        .into_iter()
        .map(|name| format!("mcp({BUILTIN}/{name})"))
        .collect();
    // `find_app_action` only reads the action catalog; `do_app_action` stays under agy's own check.
    let app_tools = orchestra::tools::list(SubsessionAgents::all())
        .into_iter()
        .chain(orchestra::actions::definitions())
        .filter(is_read_only);
    rules.extend(tool_rules(orchestra::SERVER, app_tools));
    let browser_tools = browser_routing::tool_definitions().into_iter().filter(is_read_only);
    rules.extend(tool_rules(BROWSER, browser_tools));
    rules.sort_unstable();
    rules.dedup();
    rules
}

fn is_read_only(tool: &Value) -> bool {
    tool["annotations"]["readOnlyHint"] == true
}

fn tool_rules(server: &str, tools: impl Iterator<Item = Value>) -> impl Iterator<Item = String> {
    tools.map(move |tool| {
        let name = tool["name"].as_str().expect("built-in tool name");
        format!("mcp({server}/{name})")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_grants_match_the_reviewed_read_only_set() {
        let expected = [
            "mcp(nexus/checkPage)",
            "mcp(nexus/connectors)",
            "mcp(nexus/currentTenant)",
            "mcp(nexus/describeConnector)",
            "mcp(nexus/getAgentAdoption)",
            "mcp(nexus/getAgentPolicy)",
            "mcp(nexus/getAgentSession)",
            "mcp(nexus/getBilling)",
            "mcp(nexus/getBillingStatement)",
            "mcp(nexus/getChatUsage)",
            "mcp(nexus/getDesignSystem)",
            "mcp(nexus/getOrgSettings)",
            "mcp(nexus/getOrganizationPolicy)",
            "mcp(nexus/getPage)",
            "mcp(nexus/getPageSource)",
            "mcp(nexus/getPersonBudget)",
            "mcp(nexus/getProviderKey)",
            "mcp(nexus/getSpendCall)",
            "mcp(nexus/getTeam)",
            "mcp(nexus/getTeamBudget)",
            "mcp(nexus/getTeamPolicy)",
            "mcp(nexus/githubApp)",
            "mcp(nexus/listAgentSessions)",
            "mcp(nexus/listAuditEvents)",
            "mcp(nexus/listBillingStatements)",
            "mcp(nexus/listBudgets)",
            "mcp(nexus/listDesignSystems)",
            "mcp(nexus/listMembers)",
            "mcp(nexus/listModels)",
            "mcp(nexus/listNotifications)",
            "mcp(nexus/listOperatorControls)",
            "mcp(nexus/listOrgDomains)",
            "mcp(nexus/listOrgs)",
            "mcp(nexus/listPageComments)",
            "mcp(nexus/listPageTrash)",
            "mcp(nexus/listPages)",
            "mcp(nexus/listPendingTeamMembers)",
            "mcp(nexus/listProviderKeys)",
            "mcp(nexus/listRepositories)",
            "mcp(nexus/listSpendCalls)",
            "mcp(nexus/listTeams)",
            "mcp(nexus/listTokens)",
            "mcp(nexus/listWriteGrants)",
            "mcp(nexus/modules)",
            "mcp(nexus/readConnector)",
            "mcp(nexus/read_nexus_docs)",
            "mcp(nexus/recall)",
            "mcp(nexus/search_nexus_docs)",
            "mcp(nexus/spend)",
            "mcp(nexus/usage)",
            "mcp(nexus_app/check_usage)",
            "mcp(nexus_app/find_app_action)",
            "mcp(nexus_app/inbox_status)",
            "mcp(nexus_app/list_projects)",
            "mcp(nexus_app/list_schedules)",
            "mcp(nexus_app/list_sessions)",
            "mcp(nexus_app/message_status)",
            "mcp(nexus_browser/browser_console)",
            "mcp(nexus_browser/browser_read)",
            "mcp(nexus_browser/browser_tabs)",
        ];

        assert_eq!(antigravity_allow_rules(), expected);
    }
}

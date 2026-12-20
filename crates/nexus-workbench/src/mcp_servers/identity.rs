//! Custom definitions cross this boundary before Nexus adds its own servers.
//! Settings retains the original names so the person can rename a conflicting entry.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::{BROWSER, BUILTIN, McpServer};
use crate::{app_tools, browser_routing, orchestra};

/// A Settings or plugin name that cannot impersonate a built-in server.
pub struct CustomName<'a>(&'a str);

impl<'a> CustomName<'a> {
    pub fn parse(name: &'a str) -> Result<Self, String> {
        // Restrict managed names to characters Claude and OpenCode preserve unchanged.
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(format!(
                "“{name}” can't be a server's name: use letters, digits, - and _."
            ));
        }
        if Self::reserved(name) {
            return Err(format!("Nexus reserves {name} for its tools. Choose another name."));
        }
        Ok(Self(name))
    }

    pub fn reserved(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        [BUILTIN, orchestra::SERVER, BROWSER].iter().any(|id| {
            lower
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.is_empty() || suffix == "_" || suffix.starts_with("__"))
        }) || (lower.starts_with(BUILTIN) && ACTION_PREFIXES.contains(&lower))
    }

    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

/// OpenCode and Antigravity join the server and tool with one underscore.
/// Each split in a built-in action can give another server the same action.
/// For example, nexus_app_terminal plus run would mean nexus_app plus terminal_run.
static ACTION_PREFIXES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let mut prefixes = BTreeSet::new();
    let mut add = |server: &str, tool: &str| {
        for (i, _) in tool.match_indices('_') {
            prefixes.insert(format!("{server}_{}", &tool[..i]).to_ascii_lowercase());
        }
    };
    for tool in nexus_client::mcp_catalog::tool_names()
        .iter()
        .map(String::as_str)
        .chain(app_tools::PULL_WATCH_TOOL_NAMES)
        .chain([app_tools::SECRET_TOOL_NAME, app_tools::RELEASE_TOOL_NAME])
        .chain(nexus_agent_memory::tools::NAMES)
        .chain(nexus_client::mcp_catalog::DOCS_TOOL_NAMES)
    {
        add(BUILTIN, tool);
    }
    let all = orchestra::Toolsets {
        crew: true,
        report: true,
        browser: true,
        terminal: true,
        app: orchestra::AppActions::Full,
        memory: true,
        bots: true,
        awake: true,
        bot_memory: true,
    };
    for tool in orchestra::definitions(all, true, crate::linked::SubsessionAgents::all()) {
        add(orchestra::SERVER, tool["name"].as_str().expect("app tool name"));
    }
    for tool in browser_routing::tool_definitions() {
        add(BROWSER, tool["name"].as_str().expect("browser tool name"));
    }
    prefixes
});

impl McpServer {
    /// Select only the keys this server declares from its own credential store.
    pub fn declared_values(&self, values: &super::Values) -> Option<(String, BTreeMap<String, String>)> {
        let saved = values.get(&self.name)?;
        let own: BTreeMap<_, _> = self
            .secrets
            .iter()
            .filter_map(|secret| Some((secret.clone(), saved.get(secret)?.clone())))
            .collect();
        (!own.is_empty()).then(|| (self.name.clone(), own))
    }

    pub fn active_custom(&self) -> bool {
        self.enabled && CustomName::parse(&self.name).is_ok()
    }
}

/// Older clients can send disabled or reserved definitions and unrelated values.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Incoming {
    servers: Vec<McpServer>,
    values: super::Values,
    opencode_allow_mcp_reads: bool,
}

impl From<Incoming> for super::Handed {
    fn from(input: Incoming) -> Self {
        Self {
            opencode_allow_mcp_reads: input.opencode_allow_mcp_reads,
            ..super::handed(&input.servers, &input.values)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_identity_distinguishes_action_splits_from_unrelated_prefixes() {
        for name in [
            "nexus.request",
            "nexus app",
            "nexus/app",
            "nexus😀app",
            "NEXUS_APP__run",
            "nexus_watch_pull",
            "nexus_request",
            "Nexus_App_Terminal",
            "nexus_browser_browser_new",
            "nexus_browser_",
            "nexus_browser__other",
            "nexus__tool",
        ] {
            assert!(CustomName::parse(name).is_err(), "{name}");
        }
        for name in [
            "nexus-app",
            "nexus_desktop",
            "nexus_browser_notes",
            "nexus_apparel",
            "nexus_requester",
            "other__notes",
        ] {
            assert!(CustomName::parse(name).is_ok(), "{name}");
        }
    }
}

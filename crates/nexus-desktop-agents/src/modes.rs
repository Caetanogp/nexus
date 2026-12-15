//! The permission modes a session agent offers, and their words: the menus' order and names, which mode an agent
//! starts in, and whether it takes Auto or a local plan. Plain functions of the agent, from its `Harness` and
//! `nexus-agents` entry.

use nexus_workbench::event::{PermissionMode, SessionAgent};

/// The permission modes in the menu's order, Claude Desktop's, with Claude's
/// own names and words. Bypass permissions sits after a line. Another agent says some in its own words (`mode_words`).
pub const MODES: [(PermissionMode, &str, &str); 5] = [
    (PermissionMode::Default, "Manual", "Asks before each edit and command."),
    (
        PermissionMode::AcceptEdits,
        "Accept edits",
        "Edits files on its own. Asks before other commands.",
    ),
    (
        PermissionMode::Plan,
        "Plan",
        "Reads and plans. Changes nothing until you approve.",
    ),
    (
        PermissionMode::Auto,
        "Auto",
        "Runs without asking. A safety check reviews each action first.",
    ),
    (
        PermissionMode::BypassPermissions,
        "Bypass permissions",
        "Never asks. Use it only in a sandbox or a virtual machine.",
    ),
];

/// A mode's name and what it does, in the agent's own words where the design gives them
/// (Codex's), else Claude's (`MODES`).
pub fn mode_words(agent: SessionAgent, mode: PermissionMode) -> (&'static str, &'static str) {
    if agent == SessionAgent::Acp {
        return ("Agent managed", "The agent decides when to ask");
    }
    agent
        .permission_settings()
        .map(|settings| (settings, "The agent decides when to ask"))
        .unwrap_or_else(|| match (agent, mode) {
            (SessionAgent::Codex, PermissionMode::Default) => (
                "Ask for approval",
                "Asks before it edits files outside the project or uses the internet.",
            ),
            (SessionAgent::Codex, PermissionMode::Auto) => {
                ("Approve for me", "Asks only for actions a reviewer flags as unsafe.")
            }
            (SessionAgent::Codex, PermissionMode::BypassPermissions) => (
                "Full access",
                "Any file on this computer and the internet, without asking.",
            ),
            _ => MODES
                .iter()
                .find(|(each, ..)| *each == mode)
                .map_or(("Manual", ""), |&(_, name, hint)| (name, hint)),
        })
}

/// Whether `agent` takes Auto: Gateway's router picks its model, so it needs a route through Gateway (Claude Code,
/// Codex). An agent that runs only on its plan, and Nexus's own agent, take none.
pub fn takes_auto(agent: SessionAgent) -> bool {
    agent
        .coding()
        .is_some_and(|coding| coding.entry().billing.gateway.is_some())
}

/// The mode `agent` starts in: `picked` when the agent offers it, else its default.
pub fn mode_for_agent(agent: SessionAgent, picked: Option<PermissionMode>) -> PermissionMode {
    let behavior = nexus_workbench::harness::harness(agent);
    picked
        .filter(|mode| behavior.offered_modes().contains(mode))
        .unwrap_or_else(|| behavior.default_mode())
}

/// Whether `agent` offers a plan on this computer (the person's own subscription).
pub fn local_plan_agent(agent: SessionAgent) -> bool {
    nexus_workbench::harness::harness(agent).offers_local_plan()
}

/// A mode's label and hint for permissions UI that still uses the pre-canon copy (side chat, legacy panels).
pub fn permission_copy(agent: SessionAgent, mode: PermissionMode) -> (&'static str, &'static str) {
    if agent == SessionAgent::Acp {
        return mode_words(agent, mode);
    }
    agent
        .permission_settings()
        .map(|settings| (settings, "The agent decides when to ask"))
        .unwrap_or_else(|| {
            let (_, label, hint) = MODES
                .iter()
                .copied()
                .find(|(each, ..)| *each == mode)
                .unwrap_or(MODES[0]);
            (label, hint)
        })
}

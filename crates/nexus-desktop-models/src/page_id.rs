//! Which page of Nexus UI the app shows: navigation's one identifier, shared by the pages, the setup lines and the agents.

/// A page of Nexus UI that the app can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageId {
    // Places, in the sidebar.
    Overview,
    Usage,
    /// The Assistant: only with an agent API (`agent.rs`).
    Agent,
    /// The Assistant's other views (`assistant_views.rs`): Discover, What Nexus knows, Approvals,
    /// Passwords and payments and Privacy. Only with an agent API, as the Assistant.
    AgentDiscover,
    AgentMemory,
    AgentApprovals,
    AgentVault,
    AgentPrivacy,
    /// Watches: what Nexus watches for the person.
    AgentWatches,
    // You: account and access.
    Referrals,
    Subscriptions,
    Agents,
    Devices,
    ApiExplorer,
    // You: customize.
    /// The person's own connector accounts: Settings › Connections.
    Connectors,
    Mcp,
    Skills,
    /// The public catalog: what people and companies publish on Nexus, to add from here.
    Browse,
    /// The person's instructions, which every agent session Nexus starts for them gets.
    Instructions,
    /// "Bring your setup": Claude Code, Cursor and Codex setups found on this computer, imported into Nexus.
    ImportSetup,
    // You: this computer.
    Gateways,
    Worktrees,
    Subsessions,
    Hooks,
    Servers,
    Cloud,
    DesktopApp,
    KeepAwake,
    LocalSessions,
    SharedMemory,
    Privacy,
    // The organization.
    /// Who in the organization can use each connector, and its own accounts: Settings › Integrations.
    ConnectorRules,
    Members,
    Teams,
    Policy,
    Providers,
    Audit,
    General,
    DesignSystems,
    Repositories,
    Billing,
}

impl PageId {
    pub const ALL: [PageId; 41] = [
        PageId::Overview,
        PageId::Usage,
        PageId::Agent,
        PageId::AgentDiscover,
        PageId::AgentMemory,
        PageId::AgentApprovals,
        PageId::AgentVault,
        PageId::AgentPrivacy,
        PageId::AgentWatches,
        PageId::Referrals,
        PageId::Subscriptions,
        PageId::Agents,
        PageId::Devices,
        PageId::ApiExplorer,
        PageId::Connectors,
        PageId::Mcp,
        PageId::Skills,
        PageId::Browse,
        PageId::Instructions,
        PageId::ImportSetup,
        PageId::Gateways,
        PageId::Worktrees,
        PageId::Subsessions,
        PageId::Hooks,
        PageId::Servers,
        PageId::Cloud,
        PageId::DesktopApp,
        PageId::KeepAwake,
        PageId::LocalSessions,
        PageId::SharedMemory,
        PageId::Privacy,
        PageId::ConnectorRules,
        PageId::Members,
        PageId::Teams,
        PageId::Policy,
        PageId::Providers,
        PageId::Audit,
        PageId::General,
        PageId::DesignSystems,
        PageId::Repositories,
        PageId::Billing,
    ];

    /// The page Nexus UI draws at `path` (`settings/members`), for `NEXUS_OPEN_PAGE`.
    pub fn from_web_path(path: &str) -> Option<PageId> {
        let path = path.trim_matches('/');
        PageId::ALL.into_iter().find(|id| id.web_path() == path)
    }

    /// A place has the main area to itself; any other page is a section of Settings.
    pub fn is_place(self) -> bool {
        matches!(self, PageId::Overview | PageId::Usage | PageId::Agent) || self.is_assistant_view()
    }

    /// One of the Assistant's views beside its chat.
    pub fn is_assistant_view(self) -> bool {
        matches!(
            self,
            PageId::AgentDiscover
                | PageId::AgentMemory
                | PageId::AgentApprovals
                | PageId::AgentVault
                | PageId::AgentPrivacy
                | PageId::AgentWatches
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            PageId::Overview => "Overview",
            PageId::Usage => "Usage",
            PageId::Agent => "Nexus",
            PageId::AgentDiscover => "Discover",
            // Nexus UI's name for the view; "What Nexus knows" before the design named it.
            PageId::AgentMemory => "Memory",
            PageId::AgentApprovals => "Approvals",
            PageId::AgentVault => "Passwords and payments",
            PageId::AgentPrivacy => "Privacy",
            PageId::AgentWatches => "Watches",
            PageId::Referrals => "Referrals",
            PageId::Subscriptions => "Subscriptions",
            PageId::Agents => "Agents and plans",
            PageId::Devices => "Devices",
            PageId::ApiExplorer => "API Explorer",
            PageId::Connectors => "Connections",
            PageId::ConnectorRules => "Integrations",
            PageId::Mcp => "MCP servers",
            PageId::Skills => "Skills",
            PageId::Browse => "Browse",
            PageId::Instructions => "Instructions",
            PageId::ImportSetup => "Bring your setup",
            PageId::Gateways => "Gateways",
            PageId::Worktrees => "Projects & worktrees",
            PageId::Subsessions => "Subsessions",
            PageId::Hooks => "Hooks",
            PageId::Servers => "Remote servers",
            PageId::Cloud => "Cloud",
            PageId::DesktopApp => "Desktop app",
            PageId::KeepAwake => "Keep awake",
            PageId::LocalSessions => "Local sessions",
            PageId::SharedMemory => "Shared memory",
            PageId::Privacy => "Privacy",
            PageId::Members => "Members",
            PageId::Teams => "Teams",
            PageId::Policy => "Model policy",
            PageId::Providers => "Providers",
            PageId::Audit => "Audit log",
            PageId::General => "General",
            PageId::DesignSystems => "Design systems",
            PageId::Repositories => "Repositories",
            PageId::Billing => "Billing",
        }
    }

    /// Where Nexus UI draws it, under `/app/<org>/`.
    pub fn web_path(self) -> &'static str {
        match self {
            PageId::Overview => "overview",
            PageId::Usage => "usage",
            PageId::Agent => "agent",
            // Nexus UI's views of the Assistant (`?view=`).
            PageId::AgentDiscover => "agent?view=discover",
            PageId::AgentMemory => "agent?view=memory",
            PageId::AgentApprovals => "agent?view=approvals",
            PageId::AgentVault => "agent?view=vault",
            PageId::AgentPrivacy => "agent?view=privacy",
            PageId::AgentWatches => "agent?view=watches",
            PageId::Referrals => "referrals",
            PageId::Subscriptions => "settings/plan-usage",
            PageId::Agents => "settings/agents",
            PageId::Devices => "settings/devices",
            PageId::ApiExplorer => "settings/api-explorer",
            PageId::Connectors => "settings/connectors",
            // Desktop only: Nexus UI's connectors page holds both sides; this build draws the organization's apart.
            PageId::ConnectorRules => "settings/connector-rules",
            PageId::Mcp => "settings/mcp",
            PageId::Skills => "skills",
            // Desktop only: Nexus UI's catalog is the public Explore page.
            PageId::Browse => "settings/browse",
            // Desktop only: Nexus UI has no page for it yet.
            PageId::Instructions => "settings/instructions",
            // Desktop only: it reads this computer's files.
            PageId::ImportSetup => "settings/import-setup",
            PageId::Gateways => "settings/gateways",
            PageId::Worktrees => "settings/worktrees",
            PageId::Subsessions => "settings/subsessions",
            // Desktop only: the Nexus app's Computer page holds it (`#hooks`); this build draws it.
            PageId::Hooks => "settings/hooks",
            PageId::Servers => "settings/servers",
            PageId::Cloud => "settings/cloud",
            PageId::DesktopApp => "settings/this-computer",
            PageId::KeepAwake => "settings/keep-awake",
            PageId::LocalSessions => "settings/local-sessions",
            PageId::SharedMemory => "settings/shared-memory",
            PageId::Privacy => "settings/privacy",
            PageId::Members => "settings/members",
            PageId::Teams => "settings/teams",
            PageId::Policy => "settings/model-policy",
            PageId::Providers => "settings/providers",
            PageId::Audit => "settings/audit",
            PageId::General => "settings/general",
            PageId::DesignSystems => "settings/design-systems",
            PageId::Repositories => "settings/repositories",
            PageId::Billing => "settings/billing",
        }
    }
}

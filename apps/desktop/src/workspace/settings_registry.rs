//! Settings' map: the Nexus app's registry (`ui/src/components/nexus-ui/settings-navigation.ts`, `settingsNav`), in
//! Rust. Navigation, search, history and old links read it. Each destination and field has the Nexus app's stable ID:
//! its slug (`computer`) and its anchor (`branch-prefix`). A test reads the TypeScript file and fails when the two
//! maps differ, so a change there needs one here.
//!
//! Global holds Preferences and Computer, for every account. The current account's groups follow: Account, People,
//! Controls, Tools, Activity and Admin. A destination this build does not draw opens in the browser, by name.
//!
//! A destination is drawn from [`SettingsSection`]s. Preferences, Computer, Subscriptions and Integrations stack
//! several native views on one page, with a section index. Old sections (Appearance, Gateways, MCP servers…) stay valid
//! places: each opens its destination at its own section.

use super::SettingsSection;
#[cfg(test)]
use crate::pages::PageExt as _;
use crate::pages::PageId;
use crate::pages::assistant_views::Part as AssistantPart;

/// A group of the nav (`SettingsGroupId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Global,
    Account,
    People,
    Controls,
    Tools,
    Activity,
    Admin,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Group::Global,
        Group::Account,
        Group::People,
        Group::Controls,
        Group::Tools,
        Group::Activity,
        Group::Admin,
    ];

    /// The small label over the rows; Global has none.
    pub fn label(self) -> &'static str {
        match self {
            Group::Global => "",
            Group::Account => "Account",
            Group::People => "People",
            Group::Controls => "Controls",
            Group::Tools => "Tools",
            Group::Activity => "Activity",
            Group::Admin => "Admin",
        }
    }
}

/// A destination of Settings: one row of the nav.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Dest {
    Preferences,
    Computer,
    /// Where your sessions run off this computer: your own Linux servers and Nexus cloud. Stored per person, so it
    /// is not part of This computer.
    CloudMachines,
    KeepAwake,
    LocalProviders,
    Privacy,
    Subscriptions,
    ApiKeys,
    Developer,
    Devices,
    Referrals,
    Members,
    Teams,
    Budgets,
    Policy,
    Providers,
    Slack,
    /// The person's own connector accounts and this computer's MCP servers. This build titles it Connections.
    Integrations,
    /// This build's own: the organization's connector rules, for owners and admins. Nexus UI keeps them on
    /// its one connectors page, so the parity tests leave this row out.
    ConnectorRules,
    Skills,
    Repositories,
    Usage,
    Audit,
    General,
    Design,
    Billing,
    Data,
    /// The organization's cloud rules: where cloud machines run, when they sleep and where they connect. Nexus UI
    /// draws the page; this build opens it in the browser.
    CloudPolicy,
    /// What you added from the catalog. Nexus UI draws the page; this build opens it in the browser.
    Installed,
    /// This build's own: who is signed in, and Sign out. Opened from the account's name, not a row.
    Account,
    /// Account › Assistant (brand v5 A4): the Assistant's settings, shown with an agent API and in Local mode. Its page
    /// lists the Assistant's views, and each opens inside Settings (`settings_assistant.rs`). Its web address is the
    /// browser's way in only where the Assistant is not here.
    Assistant,
}

/// What decides which rows show (`SettingsNavOptions`). This build is the desktop app, and draws Members and
/// Repositories itself, so `desktop` and `serverPages` are always on.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Visibility {
    pub managed_gateway: bool,
    pub local_providers: bool,
    pub signed_out: bool,
    pub billing: bool,
    pub usage: bool,
    pub referrals: bool,
    pub providers: bool,
    pub slack: bool,
    pub personal: bool,
    /// The app has an agent API, so the Assistant shows (`nexus_desktop_core::agent::configured`).
    pub assistant: bool,
    /// Account › Developer apps: Gateway has `/v1/developer/clients` (`NEXUS_OAUTH_CLIENT_TIERS=on`).
    pub developer: bool,
    /// An owner or admin (`policy.manage`): the organization's connector rules show.
    pub connector_rules: bool,
}

impl Visibility {
    /// From `GET /v1/tenants/me`'s permissions, as `settings-search.tsx` reads them.
    pub fn from_account(account: Option<&crate::gateway::Account>, managed_gateway: bool) -> Visibility {
        let can = |permission: &str| account.is_some_and(|account| account.permissions.iter().any(|p| p == permission));
        Visibility {
            managed_gateway,
            local_providers: false,
            signed_out: false,
            billing: can("org.billing"),
            usage: can("spend.read_all"),
            referrals: can("referrals.read"),
            providers: can("provider_keys.manage"),
            slack: can("chat_apps.manage"),
            personal: account.is_some_and(|account| account.personal),
            assistant: false,
            developer: false,
            connector_rules: can("policy.manage"),
        }
    }

    pub fn signed_out(managed_gateway: bool) -> Visibility {
        Visibility {
            managed_gateway,
            local_providers: true,
            signed_out: true,
            ..Visibility::all()
        }
    }

    /// With the Assistant's row, when the app has an agent API.
    pub fn with_assistant(self, assistant: bool) -> Visibility {
        Visibility { assistant, ..self }
    }

    /// Every shared row, for address resolution and the Nexus app's test fixtures.
    pub fn all() -> Visibility {
        Visibility {
            managed_gateway: false,
            local_providers: false,
            signed_out: false,
            billing: true,
            usage: true,
            referrals: true,
            providers: true,
            slack: true,
            personal: false,
            assistant: true,
            developer: true,
            connector_rules: true,
        }
    }
}

/// A setting on a destination (`SettingsField`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Field {
    pub account: Option<crate::settings_fields::AccountField>,
    pub label: &'static str,
    pub description: &'static str,
    pub anchor: &'static str,
    pub keywords: &'static [&'static str],
    /// The section here that draws it; None for a browser destination.
    pub section: Option<SettingsSection>,
}

const fn field(
    label: &'static str,
    description: &'static str,
    anchor: &'static str,
    keywords: &'static [&'static str],
    section: SettingsSection,
) -> Field {
    Field {
        account: None,
        label,
        description,
        anchor,
        keywords,
        section: Some(section),
    }
}

const fn account_field(
    label: &'static str,
    description: &'static str,
    control: crate::settings_fields::AccountField,
    keywords: &'static [&'static str],
    section: SettingsSection,
) -> Field {
    Field {
        account: Some(control),
        ..field(label, description, control.0, keywords, section)
    }
}

use SettingsSection as S;

const PREFERENCES_SECTIONS: &[SettingsSection] = &[S::Appearance, S::Notifications, S::Shortcuts];
const COMPUTER_SECTIONS: &[SettingsSection] = &[
    S::Page(PageId::Gateways),
    S::Page(PageId::Worktrees),
    S::Page(PageId::Hooks),
    S::Page(PageId::Subsessions),
    S::Page(PageId::DesktopApp),
    S::Page(PageId::LocalSessions),
    S::Page(PageId::SharedMemory),
];
const CLOUD_MACHINES_SECTIONS: &[SettingsSection] = &[S::Page(PageId::Cloud), S::Page(PageId::Servers)];
const SUBSCRIPTIONS_SECTIONS: &[SettingsSection] = &[S::Page(PageId::Agents)];
const INTEGRATIONS_SECTIONS: &[SettingsSection] = &[S::Page(PageId::Connectors), S::Page(PageId::Mcp)];
/// Skills, and the instructions every cloud agent session gets: what Nexus gives an agent besides tools. Bring your
/// setup imports both, and MCP servers, from Claude Code, Cursor and Codex.
const SKILLS_SECTIONS: &[SettingsSection] = &[
    S::Page(PageId::Skills),
    S::Page(PageId::Browse),
    S::Page(PageId::Instructions),
    S::Page(PageId::ImportSetup),
];

impl Dest {
    /// Every destination, in the nav's order.
    pub const ALL: [Dest; 31] = [
        Dest::Preferences,
        Dest::Computer,
        Dest::CloudMachines,
        Dest::KeepAwake,
        Dest::LocalProviders,
        Dest::Privacy,
        Dest::Subscriptions,
        Dest::ApiKeys,
        Dest::Developer,
        Dest::Devices,
        Dest::Referrals,
        Dest::Members,
        Dest::Teams,
        Dest::Budgets,
        Dest::Policy,
        Dest::Providers,
        Dest::Slack,
        Dest::Integrations,
        Dest::ConnectorRules,
        Dest::Skills,
        Dest::Repositories,
        Dest::Usage,
        Dest::Audit,
        Dest::General,
        Dest::Design,
        Dest::Billing,
        Dest::Data,
        Dest::CloudPolicy,
        Dest::Installed,
        Dest::Account,
        Dest::Assistant,
    ];

    /// The stable ID: the Nexus app's page slug under `/settings/`.
    pub fn slug(self) -> &'static str {
        match self {
            Dest::Preferences => "preferences",
            Dest::Computer => "computer",
            Dest::CloudMachines => "cloud-machines",
            Dest::CloudPolicy => "cloud-policy",
            Dest::Installed => "installed",
            Dest::KeepAwake => "keep-awake",
            Dest::Privacy => "privacy",
            Dest::Subscriptions => "subscriptions",
            Dest::ApiKeys => "api-keys",
            Dest::Developer => "developer",
            Dest::Devices => "devices",
            Dest::Referrals => "referrals",
            Dest::Members => "members",
            Dest::Teams => "teams",
            Dest::Budgets => "budgets",
            Dest::Policy => "model-policy",
            Dest::Providers => "providers",
            Dest::LocalProviders => "local-providers",
            Dest::Slack => "slack",
            Dest::Integrations => "integrations",
            Dest::ConnectorRules => "connector-rules",
            Dest::Skills => "skills",
            Dest::Repositories => "repositories",
            Dest::Usage => "usage",
            Dest::Audit => "audit",
            Dest::General => "general",
            Dest::Design => "design-systems",
            Dest::Billing => "billing",
            Dest::Data => "data",
            Dest::Account => "account",
            Dest::Assistant => "assistant",
        }
    }

    /// Nexus UI's path under `/app/<org>/`, for a browser handoff.
    pub fn web_path(self) -> String {
        match self {
            Dest::Referrals => "referrals".into(),
            Dest::Skills => "skills".into(),
            Dest::Usage => "usage".into(),
            Dest::Assistant => "agent?view=memory".into(),
            // Its page under Integrations. The old `settings/slack` redirects there.
            Dest::Slack => "settings/connectors/slack".into(),
            other => format!("settings/{}", other.slug()),
        }
    }

    /// The row's one-word label.
    pub fn label(self) -> &'static str {
        match self {
            Dest::Preferences => "Preferences",
            Dest::Computer => "Computer",
            Dest::CloudMachines => "Cloud machines",
            Dest::CloudPolicy => "Cloud policy",
            Dest::Installed => "Installed",
            Dest::KeepAwake => "Keep awake",
            Dest::Privacy => "Privacy",
            Dest::Subscriptions => "Subscriptions",
            Dest::ApiKeys => "Keys",
            Dest::Developer => "Developer apps",
            Dest::Devices => "Devices",
            Dest::Referrals => "Referrals",
            Dest::Members => "Members",
            Dest::Teams => "Teams",
            Dest::Budgets => "Budgets",
            Dest::Policy => "Policy",
            Dest::Providers => "Providers",
            Dest::LocalProviders => "Local providers",
            Dest::Slack => "Slack",
            Dest::Integrations => "Integrations",
            Dest::ConnectorRules => "Integrations",
            Dest::Skills => "Skills",
            Dest::Repositories => "Repositories",
            Dest::Usage => "Usage",
            Dest::Audit => "Audit",
            Dest::General => "General",
            Dest::Design => "Design",
            Dest::Billing => "Billing",
            Dest::Data => "Data",
            Dest::Account => "Account",
            Dest::Assistant => "Nexus",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Dest::Preferences | Dest::Computer | Dest::KeepAwake | Dest::Privacy | Dest::LocalProviders => {
                Group::Global
            }
            Dest::Assistant
            | Dest::Subscriptions
            | Dest::ApiKeys
            | Dest::Developer
            | Dest::Devices
            | Dest::Referrals
            | Dest::CloudMachines
            | Dest::Installed
            | Dest::Account => Group::Account,
            Dest::Members | Dest::Teams => Group::People,
            Dest::Budgets | Dest::Policy | Dest::Providers => Group::Controls,
            // Slack is a connector: the Nexus app shows it on Integrations, under Tools.
            Dest::Integrations | Dest::ConnectorRules | Dest::Skills | Dest::Repositories | Dest::Slack => Group::Tools,
            Dest::Usage | Dest::Audit => Group::Activity,
            Dest::General | Dest::Design | Dest::Billing | Dest::Data | Dest::CloudPolicy => Group::Admin,
        }
    }

    pub fn description(self, visibility: &Visibility) -> &'static str {
        match self {
            Dest::Preferences => "How Nexus looks, alerts you and answers your keys on this device.",
            Dest::Computer => "Gateways, worktrees, subsessions, the app and its history, on this computer only.",
            Dest::CloudMachines => "Where your sessions run when this computer is off: Nexus cloud and your servers.",
            Dest::CloudPolicy => {
                "Where your organization's cloud machines run, when they sleep and where they connect."
            }
            Dest::Installed => "Bots, setups and themes you added from the catalog. Update or remove them.",
            Dest::KeepAwake => "Which agent work keeps this computer awake, and for how long.",
            Dest::Privacy => "Local conversation discovery, outside access and account privacy controls.",
            Dest::Subscriptions => {
                "Choose how each coding agent pays, and manage the Claude and ChatGPT accounts on this computer."
            }
            Dest::ApiKeys => "API keys that authenticate your tools and scripts against Gateway.",
            Dest::Developer => "Register a fork of a Nexus app and get its client ID.",
            Dest::Devices => "The devices that can read your synced sessions, and pairing a new one.",
            Dest::Referrals => "Earn credit for your Personal account and track referral rewards.",
            Dest::Members => "People and their roles.",
            Dest::Teams => "Team membership and organization units.",
            Dest::Budgets => {
                "Organization budget, default and individual person limits, card usage limit and team caps. Setting a cap does not buy credits."
            }
            Dest::Policy if visibility.personal => "Which models and tools you can use.",
            Dest::Policy => "Which models and tools teams can use.",
            Dest::Providers => "Provider API keys and organization model access.",
            Dest::LocalProviders => "Manage API keys and model servers saved on this computer.",
            Dest::Slack => "Slack workspaces bound to this organization.",
            Dest::Integrations => "Your own accounts on other services, and the MCP servers on this computer.",
            Dest::ConnectorRules => {
                "Who in your organization can use each connector, its shared account, and what agents may change."
            }
            Dest::Skills => "Your skills, and the ones your organization shares.",
            Dest::Repositories => "Repositories connected through the Nexus GitHub App.",
            Dest::Usage => "Activity and model costs. Spending limits are set in Budgets.",
            Dest::Audit => "Review changes to settings and access.",
            Dest::General if visibility.personal => "Your account's name, logo and address.",
            Dest::General => "Your organization's name, logo and address.",
            Dest::Design => "The tokens and notes Nexus Design makes and checks designs with.",
            Dest::Billing => "Buy credits, check credit balances, and manage payments and receipts.",
            Dest::Data => "How long chats are kept, and who can open what you share.",
            Dest::Account => "Who you are signed in as, and signing out.",
            Dest::Assistant => "Your Nexus: what it knows and what it does without asking.",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Dest::Preferences => &["appearance", "accessibility", "shortcuts", "notifications"],
            Dest::Computer => &["this computer", "this mac", "machine", "desktop app"],
            Dest::CloudMachines => &["cloud", "servers", "cloud machine"],
            Dest::CloudPolicy => &["cloud", "idle", "egress", "placement", "own cloud", "cloud machine"],
            Dest::Installed => &["catalog", "plugins", "installed", "update", "remove", "uninstall"],
            Dest::KeepAwake => &["sleep", "awake", "display", "screen", "idle", "wake-up"],
            Dest::Privacy => &["private", "isolation", "separate", "permissions"],
            Dest::Subscriptions => &[
                "plan usage",
                "subscription",
                "quota",
                "limits",
                "routing",
                "coding agents",
            ],
            Dest::ApiKeys => &["api keys", "token", "credentials", "authentication", "secret"],
            Dest::Developer => &[
                "oauth",
                "client id",
                "client_id",
                "fork",
                "app",
                "developer",
                "register",
                "scopes",
                "revoke",
            ],
            Dest::Devices => &[
                "encryption",
                "end-to-end",
                "pairing",
                "trusted",
                "qr code",
                "revoke",
                "browser",
                "fingerprint",
            ],
            Dest::Referrals => &["invite", "friend"],
            Dest::Members => &["users", "invite", "permissions", "access"],
            Dest::Teams => &["groups", "departments", "members"],
            Dest::Budgets => &["limit", "cap", "spending", "default", "person"],
            Dest::Policy => &[
                "model policy",
                "rules",
                "allowlist",
                "blocklist",
                "permissions",
                "access",
                "allowed",
                "denied",
            ],
            Dest::LocalProviders => &[
                "api key",
                "byok",
                "bring your own key",
                "anthropic",
                "openai",
                "model server",
            ],
            Dest::Providers => &["byok", "bring your own key", "anthropic", "openai", "credentials"],
            Dest::Slack => &["chat", "workspace", "install", "app"],
            Dest::Integrations => &["mcp", "model context protocol", "connectors", "connections", "tools"],
            Dest::ConnectorRules => &[
                "connectors",
                "who can use",
                "availability",
                "organization account",
                "agent writes",
                "write grants",
            ],
            Dest::Skills => &["skill md", "library", "slash", "promotions"],
            Dest::Repositories => &["repo", "github", "gitlab", "indexing"],
            Dest::Usage => &["costs", "calls", "reports", "consumption"],
            Dest::Audit => &["audit log", "history", "activity", "events"],
            Dest::General => &["organization", "workspace", "company"],
            Dest::Design => &[
                "design",
                "tokens",
                "brand",
                "css variables",
                "tailwind",
                "default",
                "nexus design",
            ],
            Dest::Billing => &["invoice", "payment", "credits", "buy", "top up", "referral rewards"],
            Dest::Data => &["retention", "sharing", "privacy"],
            // This build's words for its own page.
            Dest::Account => &["profile", "sign out", "email"],
            Dest::Assistant => &["agent", "nexus", "memory", "approvals", "your agent"],
        }
    }

    /// Old addresses that open this destination (`also`), beside `/settings/<slug>`.
    pub fn also(self) -> &'static [&'static str] {
        match self {
            Dest::Preferences => &["/settings"],
            Dest::Computer => &[
                "/settings/this-computer",
                "/settings/gateways",
                "/settings/worktrees",
                "/settings/local-sessions",
            ],
            Dest::CloudMachines => &["/settings/servers", "/settings/cloud"],
            Dest::Subscriptions => &["/settings/plan-usage", "/settings/agents"],
            Dest::ApiKeys => &["/keys"],
            Dest::Members => &["/members"],
            Dest::Teams => &["/teams"],
            Dest::Budgets => &["/budgets"],
            Dest::Providers => &["/settings/provider-keys"],
            Dest::Integrations => &["/settings/mcp", "/settings/connectors"],
            Dest::Repositories => &["/repositories", "/settings/github"],
            Dest::Audit => &["/audit"],
            Dest::Billing => &["/billing"],
            _ => &[],
        }
    }

    /// Whether this account sees the row (`settingsNav`'s filters). Account is never a row.
    pub fn visible(self, visibility: &Visibility) -> bool {
        match self {
            Dest::LocalProviders => visibility.local_providers,
            Dest::Referrals => visibility.referrals,
            Dest::Developer => visibility.developer,
            Dest::Members | Dest::Teams => !visibility.personal,
            Dest::Providers => visibility.providers,
            Dest::Slack => visibility.slack,
            Dest::Billing => visibility.billing,
            Dest::Usage => visibility.usage,
            Dest::Account => false,
            Dest::Assistant => visibility.assistant,
            Dest::ConnectorRules => visibility.connector_rules,
            Dest::CloudPolicy | Dest::Installed => !visibility.signed_out,
            _ => true,
        }
    }

    /// The sections drawn on its page, top to bottom. Empty: this build does not draw it, and it opens in the browser.
    pub fn sections(self) -> &'static [SettingsSection] {
        match self {
            Dest::Preferences => PREFERENCES_SECTIONS,
            Dest::Computer => COMPUTER_SECTIONS,
            Dest::CloudMachines => CLOUD_MACHINES_SECTIONS,
            Dest::KeepAwake => &[S::Page(PageId::KeepAwake)],
            Dest::Privacy => &[S::Page(PageId::Privacy)],
            Dest::Subscriptions => SUBSCRIPTIONS_SECTIONS,
            Dest::Integrations => INTEGRATIONS_SECTIONS,
            Dest::ConnectorRules => &[S::Page(PageId::ConnectorRules)],
            Dest::ApiKeys => &[S::ApiKeys],
            Dest::Account => &[S::Account],
            Dest::Devices => &[S::Page(PageId::Devices)],
            Dest::Referrals => &[S::Page(PageId::Referrals)],
            Dest::Members => &[S::Page(PageId::Members)],
            Dest::Teams => &[S::Page(PageId::Teams)],
            Dest::Policy => &[S::Page(PageId::Policy)],
            Dest::Providers => &[S::Page(PageId::Providers)],
            Dest::LocalProviders => &[S::LocalProviders],
            Dest::Repositories => &[S::Page(PageId::Repositories)],
            Dest::Audit => &[S::Page(PageId::Audit)],
            Dest::General | Dest::Data => &[S::Page(PageId::General)],
            Dest::Design => &[S::Page(PageId::DesignSystems)],
            Dest::Billing => &[S::Page(PageId::Billing)],
            Dest::Usage | Dest::Budgets => &[S::Page(PageId::Usage)],
            Dest::Skills => SKILLS_SECTIONS,
            Dest::Assistant => &[S::Assistant],
            Dest::Developer | Dest::Slack | Dest::CloudPolicy | Dest::Installed => &[],
        }
    }

    /// The section a nav row opens: the page's first.
    pub fn target(self) -> Option<&'static str> {
        (self == Dest::Budgets).then_some("usage-limits")
    }

    pub fn first(self) -> Option<SettingsSection> {
        self.sections().first().copied()
    }

    pub fn first_for(self, visibility: &Visibility) -> Option<SettingsSection> {
        if visibility.signed_out {
            self.sections()
                .iter()
                .copied()
                .find(|section| !section.needs_account())
                .or_else(|| self.first())
        } else {
            self.first()
        }
    }

    /// Its settings, for search (`fields`). Visibility removes the ones this account cannot use.
    pub fn fields(self, visibility: &Visibility) -> Vec<Field> {
        let gateways = S::Page(PageId::Gateways);
        let worktrees = S::Page(PageId::Worktrees);
        let app = S::Page(PageId::DesktopApp);
        match self {
            Dest::KeepAwake => {
                let page = S::Page(PageId::KeepAwake);
                vec![
                    field(
                        "Keep this computer awake while agents work",
                        "Agents' work holds off idle sleep.",
                        "keep-awake",
                        &["sleep", "caffeinate"],
                        page,
                    ),
                    field(
                        "Keep the display on",
                        "Off: the screen may dim and lock, and the computer stays awake.",
                        "keep-awake-display",
                        &["screen", "dim", "lock"],
                        page,
                    ),
                    field(
                        "Activity scope",
                        "Which activities hold the computer awake: turns, background commands, wake-ups, sub-agents, subsessions and other machines.",
                        "keep-awake-scope",
                        &["wake-up", "background command", "sub-agent"],
                        page,
                    ),
                ]
            }
            Dest::Preferences => {
                let mut fields = vec![
                    field(
                        "Theme",
                        "Follow your system, or choose light or dark mode.",
                        "theme",
                        &["appearance", "color", "colour"],
                        S::Appearance,
                    ),
                    field(
                        "Language",
                        "Show the app in English, Spanish or Portuguese, or follow your computer.",
                        "language",
                        &[
                            "idioma",
                            "locale",
                            "translation",
                            "español",
                            "português",
                            "spanish",
                            "portuguese",
                        ],
                        S::Appearance,
                    ),
                    field(
                        "Transparency",
                        "Let your desktop show through the window: opaque, frost or glass, or fine-tune it.",
                        "transparency",
                        &[
                            "frost",
                            "glass",
                            "opaque",
                            "blur",
                            "fine-tune",
                            "slider",
                            "custom",
                            "translucent",
                            "see-through",
                            "vibrancy",
                        ],
                        S::Appearance,
                    ),
                    field(
                        "Text size",
                        "Scale text in the app, code, and terminal.",
                        "text-size",
                        &["font", "zoom", "larger", "smaller", "scale"],
                        S::Appearance,
                    ),
                    field(
                        "Reduce motion",
                        "Reduce animated effects in the app.",
                        "reduce-motion",
                        &["animations", "movement", "accessibility"],
                        S::Appearance,
                    ),
                    field(
                        "Mark a found setting",
                        "How a setting you pick in Search settings shows where it is, after the page moves to it.",
                        super::found_mark_setting::ANCHOR,
                        &[
                            "highlight",
                            "focus",
                            "flash",
                            "animation",
                            "search result",
                            "found",
                            "jump",
                            "trace",
                        ],
                        S::Appearance,
                    ),
                    field(
                        "Agent logos",
                        "Show which agent runs each session, as Claude's or Codex's mark.",
                        "agent-logos",
                        &["icon", "claude", "codex", "provider", "harness", "badge"],
                        S::Appearance,
                    ),
                    field(
                        "Minimal composer",
                        "One line to type in, with the project, model and usage under it. Off: the classic box with its toolbar.",
                        "minimal-composer",
                        &["composer", "classic", "toolbar", "prompt box", "input", "compact"],
                        S::Appearance,
                    ),
                    field(
                        "Pin the prompt while scrolling",
                        "Scrolled up in a session, the message being answered stays at the top. Click it to go back to it.",
                        "pin-prompt",
                        &["pinned", "sticky", "floating", "last message", "scroll", "transcript"],
                        S::Appearance,
                    ),
                    field(
                        "Notifications",
                        "Get an alert when a session needs your attention.",
                        "notifications",
                        &["alerts", "sound", "banner", "finished", "completion"],
                        S::Notifications,
                    ),
                    field(
                        "Keyboard shortcuts",
                        "Find keyboard commands for moving around Nexus.",
                        "shortcuts",
                        &["hotkeys", "keybindings", "keys"],
                        S::Shortcuts,
                    ),
                ];
                fields.push(field(
                    "New design",
                    "Split the sidebar into a rail of tabs and the picked tab's list: Work, Chat, Inbox, Board and Artifacts.",
                    "new-design",
                    &["sidebar", "rail", "tabs", "layout", "redesign", "beta"],
                    S::Appearance,
                ));
                fields.push(field(
                    "Section in New session",
                    "Pick the section a new session goes in, beside its project.",
                    "new-session-section",
                    &["section", "group", "folder", "new session", "composer", "picker"],
                    S::Appearance,
                ));
                if !visibility.personal {
                    fields.push(field(
                        "Show team in sidebar",
                        "Show who on your team is online above your name in the sidebar.",
                        "show-team",
                        &["team", "presence", "teammates", "online", "sidebar", "members"],
                        S::Appearance,
                    ));
                    fields.push(account_field(
                        "Show when I'm online",
                        "Let teammates see when you have Nexus open, and what you are doing.",
                        super::team_presence::SHOW_ONLINE,
                        &[
                            "presence",
                            "online",
                            "status",
                            "team",
                            "privacy",
                            "green dot",
                            "activity",
                        ],
                        S::Appearance,
                    ));
                }
                fields
            }
            Dest::CloudMachines => vec![
                field(
                    "Servers",
                    "Run coding sessions on your own Linux machines.",
                    "servers",
                    &["ssh", "host", "remote"],
                    S::Page(PageId::Servers),
                ),
                field(
                    "Cloud",
                    "Run sessions on a cloud machine that keeps going when your laptop sleeps.",
                    "cloud",
                    &["cloud machine", "sandbox", "remote", "sleep", "github"],
                    S::Page(PageId::Cloud),
                ),
            ],
            Dest::Computer => {
                let mut fields = vec![
                    field(
                        "Gateways",
                        if visibility.managed_gateway {
                            "The gateway address set by your organization."
                        } else {
                            "Add or switch the gateway Nexus connects to."
                        },
                        "gateways",
                        &["connection", "endpoint", "environment", "server url"],
                        gateways,
                    ),
                    field(
                        "Gateway address",
                        "The endpoint for your current gateway.",
                        "gateway-address",
                        &["base url", "server address", "connection"],
                        gateways,
                    ),
                ];
                if !visibility.managed_gateway {
                    fields.push(field(
                        "Add a Gateway",
                        "Connect to another gateway address.",
                        "add-gateway",
                        &["endpoint", "connection"],
                        gateways,
                    ));
                }
                fields.extend([
                    field(
                        "Worktree location",
                        "Where new session checkouts are stored.",
                        "worktrees",
                        &["folder", "directory", "path", "worktree", "git", "checkouts"],
                        worktrees,
                    ),
                    field(
                        "Worktree cleanup",
                        "Remove session checkouts by rule, when nothing would be lost.",
                        "worktree-cleanup",
                        &["delete", "disk", "merged", "archived", "idle", "worktree"],
                        worktrees,
                    ),
                    field(
                        "Branch names",
                        "What new worktree branches start with.",
                        "branch-prefix",
                        &["prefix", "branch", "naming", "git"],
                        worktrees,
                    ),
                    field(
                        "Hooks",
                        "Run a command when a coding session finishes, needs you, merges or fails a check.",
                        "hooks",
                        &["hook", "script", "command", "automation", "event", "shell"],
                        S::Page(PageId::Hooks),
                    ),
                    field(
                        "Subsessions",
                        "Let agents start their own sessions, and set limits on them.",
                        "subsessions",
                        &["subsession", "orchestration", "delegation", "subagent", "limits"],
                        S::Page(PageId::Subsessions),
                    ),
                    field(
                        "Wake-ups from finished commands",
                        "Unlimited by default. Set a number to limit how many watched commands can wake a session before you send a message.",
                        "watch-notice-limit",
                        &["watch", "wake", "notices"],
                        S::Page(PageId::Subsessions),
                    ),
                    field(
                        "Project setup scripts",
                        "Commands to run before a coding session starts.",
                        "setup-scripts",
                        &["install", "initialization", "setup"],
                        worktrees,
                    ),
                    field(
                        "Global shortcut",
                        "Open Nexus from any app.",
                        "global-shortcut",
                        &["hotkey", "option space", "keyboard"],
                        app,
                    ),
                    field(
                        "Screen recording shortcut",
                        "Record your screen and voice for an agent.",
                        "record-shortcut",
                        &["capture", "recording"],
                        app,
                    ),
                    field(
                        "Open at login",
                        "Start Nexus when you sign in to this computer.",
                        "open-at-login",
                        &["startup", "launch", "boot", "automatic"],
                        app,
                    ),
                    field(
                        "Menu bar only",
                        "Keep Nexus in the menu bar without a Dock icon.",
                        "menu-bar-only",
                        &["tray", "dock", "icon"],
                        app,
                    ),
                    field(
                        "Follow the agent's edits",
                        "Changes opens on each file the agent edits.",
                        "follow-edits",
                        &["changes", "diff", "auto open", "side pane", "follow"],
                        app,
                    ),
                    field(
                        "Watch pull requests",
                        "Check each session's pull request in the background and tell you what needs fixing.",
                        "watch-pull-requests",
                        &[
                            "pull request",
                            "watch",
                            "checks",
                            "notifications",
                            "needs you",
                            "ci",
                        ],
                        app,
                    ),
                    field(
                        "Settle merged sessions",
                        "A session whose pull request merged moves to Settled on its own.",
                        "settle-merged",
                        &["pull request", "merged", "settle", "settled", "auto settle", "sidebar"],
                        app,
                    ),
                    field(
                        "Archive merged sessions",
                        "A session whose pull request merged goes to Archived, not Settled.",
                        "archive-merged",
                        &[
                            "pull request",
                            "merged",
                            "archive",
                            "settled",
                            "auto archive",
                            "sidebar",
                        ],
                        app,
                    ),
                    field(
                        "Credit Nexus as co-author",
                        "Adds a Co-authored-by: Nexus line to commits made in Nexus sessions.",
                        "commit-co-author",
                        &["co-author", "coauthor", "commit", "trailer", "git", "attribution"],
                        app,
                    ),
                    field(
                        "Desktop updates",
                        "Check your app version and available updates.",
                        "desktop-updates",
                        &["update", "upgrade", "version", "channel", "release"],
                        app,
                    ),
                    field(
                        "Shared memory",
                        "See and manage notes your coding agents share, for all projects or one repository.",
                        "shared-memory",
                        &[
                            "memory",
                            "remember",
                            "recall",
                            "import",
                            "export",
                            "notes",
                            "all projects",
                        ],
                        S::Page(PageId::SharedMemory),
                    ),
                    field(
                        "History",
                        "Find conversations from coding agents on this computer.",
                        "history",
                        &["local sessions", "terminal", "resume", "local conversations"],
                        S::Page(PageId::LocalSessions),
                    ),
                ]);
                fields
            }
            Dest::Privacy => vec![
                field(
                    "Show conversations from other apps",
                    "Choose whether Nexus reads local agent conversation titles and folders. Off by default.",
                    "local-session-history",
                    &[
                        "history",
                        "discover",
                        "scan",
                        "local sessions",
                        "isolation",
                        "separate",
                        "claude",
                        "codex",
                    ],
                    S::Page(PageId::Privacy),
                ),
                field(
                    "Let other apps use Code sessions",
                    "Review access for scripts, the nexus CLI and other agents.",
                    "outside-access",
                    &["outside access", "revoke", "consent", "permissions"],
                    S::Page(PageId::Privacy),
                ),
            ],
            Dest::Subscriptions => vec![
                field(
                    "Plan usage",
                    "Your Claude and ChatGPT accounts on this computer, and how much of each plan is used.",
                    "plan-usage",
                    &["quota", "limits", "claude max", "chatgpt"],
                    S::Page(PageId::Agents),
                ),
                account_field(
                    "Codex routing",
                    "Choose whether Nexus or your ChatGPT plan pays for Codex.",
                    crate::pages::CODEX_ROUTING,
                    &["openai", "route", "gateway"],
                    S::Page(PageId::Agents),
                ),
                account_field(
                    "Claude Code routing",
                    "Choose whether Nexus or your Claude plan pays for Claude Code.",
                    crate::pages::CLAUDE_ROUTING,
                    &["anthropic", "route", "gateway"],
                    S::Page(PageId::Agents),
                ),
            ],
            Dest::Policy => {
                let policy = S::Page(PageId::Policy);
                vec![
                    field(
                        "Chat default model",
                        "The default model for new chats.",
                        "default-model-chat",
                        &[],
                        policy,
                    ),
                    field(
                        "Claude Code default model",
                        "The default model for Claude Code.",
                        "default-model-claude",
                        &[],
                        policy,
                    ),
                    field(
                        "Codex default model",
                        "The default model for Codex.",
                        "default-model-codex",
                        &[],
                        policy,
                    ),
                    field(
                        "Web search",
                        "Let people turn on web search in a chat.",
                        "web-search",
                        &["internet", "browse", "online", "sources"],
                        policy,
                    ),
                    field(
                        "Model that searches",
                        "Pick the model that runs every chat's web search.",
                        "web-search-model-row",
                        &["search model", "cheapest", "pin"],
                        policy,
                    ),
                    field(
                        "Agents on personal plans",
                        "Let people use their own Claude or ChatGPT plan.",
                        "personal-agent-plans",
                        &["subscriptions", "licenses", "allow personal"],
                        policy,
                    ),
                ]
            }
            Dest::Integrations => vec![
                field(
                    "Connectors",
                    "Tools available through Nexus, their accounts, and who can use them.",
                    "connectors",
                    &[
                        "integrations",
                        "connections",
                        "connected accounts",
                        "oauth",
                        "agent writes",
                        "linear",
                        "github",
                        "slack",
                        "jira",
                        "notion",
                    ],
                    S::Page(PageId::Connectors),
                ),
                field(
                    "MCP servers",
                    "The built-in Nexus server and additional servers for your coding agents.",
                    "mcp-servers",
                    &["model context protocol", "tools"],
                    S::Page(PageId::Mcp),
                ),
            ],
            Dest::Skills => vec![
                field(
                    "Browse",
                    "Find setups, MCP servers, themes and bots that people publish on Nexus, and add them.",
                    "browse",
                    &[
                        "catalog",
                        "explore",
                        "marketplace",
                        "plugins",
                        "install",
                        "discover",
                        "staff picks",
                    ],
                    S::Page(PageId::Browse),
                ),
                field(
                    "Instructions",
                    "What every cloud agent session Nexus starts for you reads first.",
                    "instructions",
                    &["claude.md", "agents.md", "system prompt", "personal instructions"],
                    S::Page(PageId::Instructions),
                ),
                field(
                    "Bring your setup",
                    "Import skills, instructions and MCP servers from Claude Code, Cursor and Codex.",
                    "import-setup",
                    &[
                        "import",
                        "claude code",
                        "cursor",
                        "codex",
                        "migrate",
                        "switch",
                        "cursorrules",
                    ],
                    S::Page(PageId::ImportSetup),
                ),
            ],
            Dest::General => {
                let general = S::Page(PageId::General);
                vec![
                    field(
                        "Organization logo",
                        "The image shown in the account switcher and shared pages.",
                        "org-logo",
                        &["picture", "icon", "avatar", "branding"],
                        general,
                    ),
                    field(
                        "Organization name",
                        "The name shown to organization members.",
                        "org-name",
                        &["rename", "company", "workspace"],
                        general,
                    ),
                    field(
                        "Organization address",
                        "The address for your organization's pages.",
                        "org-address",
                        &["slug", "url"],
                        general,
                    ),
                    field(
                        "Approvals and requests for changes",
                        "Let automated reviewers approve or block pull requests.",
                        "review-events",
                        &[
                            "code review",
                            "nexus review",
                            "approve",
                            "request changes",
                            "pull request",
                        ],
                        general,
                    ),
                    field(
                        "Synced coding sessions",
                        "Choose what leaves a person's computer when coding sessions sync.",
                        "synced-sessions",
                        &[
                            "sync",
                            "encryption",
                            "recovery key",
                            "content policy",
                            "privacy",
                            "devices",
                        ],
                        general,
                    ),
                ]
            }
            Dest::Data => {
                vec![
                    field(
                        "Sharing and pages",
                        "Public links, email domains, expiry, and shared code sources.",
                        "sharing-settings",
                        &[
                            "external",
                            "artifacts",
                            "share",
                            "expiration",
                            "public pages",
                            "public links",
                            "readers",
                            "continue chat",
                        ],
                        S::Page(PageId::General),
                    ),
                    field(
                        "Chat retention",
                        "How long chats are kept.",
                        "retention-days",
                        &["delete", "retention", "days", "privacy"],
                        S::Page(PageId::General),
                    ),
                ]
            }
            Dest::ApiKeys if visibility.signed_out => vec![field(
                "API Explorer",
                "Call Gateway's endpoints with your access, and see each request and answer.",
                "api-explorer",
                &["api explorer", "request"],
                S::Page(PageId::ApiExplorer),
            )],
            // The Assistant's own views: search finds them, and each opens inside Settings.
            Dest::Assistant => AssistantPart::ALL
                .into_iter()
                .map(|part| Field {
                    account: None,
                    label: part.title(),
                    description: part.description(),
                    anchor: part.anchor(),
                    keywords: part.keywords(),
                    section: Some(S::AssistantView(part)),
                })
                .collect(),
            Dest::ConnectorRules => {
                let rules = S::Page(PageId::ConnectorRules);
                vec![
                    field(
                        "Who can use each connector",
                        "Turn a connector off, let people connect their own account, or lend the organization's.",
                        "who-can-use",
                        &["availability", "organization account", "teams", "turn off"],
                        rules,
                    ),
                    field(
                        "Changes from chat",
                        "Let agents in chat change things through connectors, and see each module's write grants.",
                        "agent-writes",
                        &["agent writes", "write grants", "chat writes"],
                        rules,
                    ),
                ]
            }
            _ => Vec::new(),
        }
    }
}

/// How wide a settings section's content is. Every form shares one width, so the title and the left edge stay put
/// between sections. Only a section that draws a table of fixed columns is wider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsWidth {
    Form,
    Table,
}

impl SettingsWidth {
    /// The content width in points, without the gutters that the settings shell adds.
    pub(super) fn points(self) -> f32 {
        use crate::pages::ui;
        match self {
            SettingsWidth::Form => ui::SETTINGS_COLUMN,
            SettingsWidth::Table => ui::PLACE_WIDTH - 2. * ui::PAGE_GUTTER,
        }
    }
}

impl SettingsSection {
    /// Members, Teams, Audit log and Repositories draw tables whose fixed columns need more than a form's width.
    pub(super) fn width(self) -> SettingsWidth {
        match self {
            S::Page(PageId::Members | PageId::Teams | PageId::Audit | PageId::Repositories) => SettingsWidth::Table,
            _ => SettingsWidth::Form,
        }
    }

    pub(super) fn content_width(self) -> f32 {
        self.width().points()
    }

    /// The destination whose page draws it. API Explorer sits under Keys: this build's own page, linked from there.
    pub(super) fn dest(self) -> Dest {
        match self {
            S::GatewayLink(dest) => dest,
            S::AssistantView(_) => Dest::Assistant,
            S::Page(PageId::ApiExplorer) => Dest::ApiKeys,
            // Plan usage is part of the Agents section now.
            S::Page(PageId::Subscriptions) => Dest::Subscriptions,
            S::Page(PageId::Usage) => Dest::Usage,
            section => Dest::ALL
                .into_iter()
                .find(|dest| dest.sections().contains(&section))
                .unwrap_or(Dest::Preferences),
        }
    }

    /// The stable ID of its section on the page (`/settings/computer#servers`).
    pub(super) fn anchor(self) -> &'static str {
        match self {
            S::Appearance => "appearance",
            S::LocalProviders => "local-providers",
            S::Notifications => "notifications",
            S::Shortcuts => "shortcuts",
            S::ApiKeys => "api-keys",
            S::Account => "account",
            S::GatewayLink(dest) => dest.slug(),
            S::Assistant => "assistant",
            S::AssistantView(part) => part.anchor(),
            S::Page(PageId::Gateways) => "gateways",
            S::Page(PageId::Worktrees) => "worktrees",
            S::Page(PageId::Hooks) => "hooks",
            S::Page(PageId::Servers) => "servers",
            S::Page(PageId::Cloud) => "cloud",
            S::Page(PageId::DesktopApp) => "app",
            S::Page(PageId::LocalSessions) => "history",
            S::Page(PageId::Subscriptions) => "plan-usage",
            S::Page(PageId::Agents) => "agents",
            S::Page(PageId::Mcp) => "mcp-servers",
            S::Page(PageId::Connectors) => "connectors",
            S::Page(PageId::ApiExplorer) => "api-explorer",
            S::Page(id) => id.web_path().rsplit('/').next().unwrap_or_default(),
        }
    }

    /// Its tab's name on its page. "Gateway" stays out of the words.
    pub(super) fn section_title(self) -> &'static str {
        match self {
            S::Appearance => "Appearance",
            S::Notifications => "Notifications",
            S::Shortcuts => "Shortcuts",
            S::Page(PageId::Gateways) => "Connection",
            S::Page(PageId::Worktrees) => "Projects",
            S::Page(PageId::Mcp) => "MCP servers",
            S::Page(PageId::Policy) => "Policy",
            S::Page(PageId::Providers) => "Provider keys",
            S::Page(PageId::Servers) => "Servers",
            S::Page(PageId::DesktopApp) => "App",
            S::Page(PageId::LocalSessions) => "History",
            S::Page(PageId::Subscriptions) => "Connected plans",
            S::Page(PageId::Connectors) => "Your accounts",
            S::Page(PageId::ConnectorRules) => "Integrations",
            S::Page(PageId::Agents) => crate::setup::agent::SETTINGS_PAGE,
            other => other.label(),
        }
    }
}

/// The section an address opens: `/settings/computer#servers`, an old page (`/settings/mcp`) or a section's old
/// address (`/settings/appearance`). None for an address that is not a section drawn here.
pub(super) fn resolve(path: &str) -> Option<SettingsSection> {
    if subsessions_anchor(path).is_some() {
        return Some(S::Page(PageId::Subsessions));
    }
    let (page, anchor) = match path.split_once('#') {
        Some((page, anchor)) => (page, Some(anchor)),
        None => (path, None),
    };
    let page = format!("/{}", page.trim_matches('/'));
    // An old page drawn here as a section keeps its own section.
    if let Some(id) = PageId::from_web_path(&page).filter(|id| !id.is_place()) {
        // Plan usage is part of Agents and plans now.
        let id = if id == PageId::Subscriptions {
            PageId::Agents
        } else {
            id
        };
        let section = S::Page(id);
        if anchor.is_none() || section.dest().sections().len() < 2 {
            return Some(section);
        }
    }
    // Cloud and Servers left This computer for Cloud machines; their old anchors open them there.
    if page == "/settings/computer" {
        match anchor {
            Some("servers") => return Some(S::Page(PageId::Servers)),
            Some("cloud") => return Some(S::Page(PageId::Cloud)),
            _ => {}
        }
    }
    let legacy = match page.as_str() {
        "/settings/appearance" => Some(S::Appearance),
        "/settings/notifications" => Some(S::Notifications),
        "/settings/shortcuts" => Some(S::Shortcuts),
        "/settings/account" => Some(S::Account),
        _ => None,
    };
    // Account › Assistant's web address is the Assistant's Memory view, which opens beside the chat, not in Settings.
    let dest = Dest::ALL.into_iter().find(|dest| {
        page == format!("/settings/{}", dest.slug())
            || (*dest != Dest::Assistant && page == format!("/{}", dest.web_path()))
            || dest.also().contains(&page.as_str())
    });
    let dest = match (legacy, dest) {
        (Some(section), _) => return Some(section),
        (None, Some(dest)) => dest,
        (None, None) => return None,
    };
    let sections = dest.sections();
    let by_anchor = anchor.and_then(|anchor| {
        sections
            .iter()
            .copied()
            .find(|section| section.anchor() == anchor)
            .or_else(|| {
                dest.fields(&Visibility::all())
                    .into_iter()
                    .find(|field| field.anchor == anchor)
                    .and_then(|field| field.section)
            })
    });
    // A place (Usage) opens in Settings from its row, but its address stays the place's own.
    by_anchor
        .or_else(|| sections.first().copied())
        .filter(|section| dest == Dest::Budgets || !matches!(section, S::Page(id) if id.is_place()))
}

/// The Settings links that normally open elsewhere have an inert page in the local workspace.
pub(super) fn resolve_local_gateway_link(path: &str) -> Option<SettingsSection> {
    let page = path.split(['?', '#']).next()?.trim_matches('/');
    match page {
        "settings/slack" | "settings/connectors/slack" => Some(S::GatewayLink(Dest::Slack)),
        _ => None,
    }
}

/// A part of this build's nav: "You" is about the person and this computer; the
/// second part is the organization's, labelled with its name (or "Personal").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    You,
    Org,
}

/// The rows of each part, in the order the Nexus web app shares. Some destinations sit under another row (`Dest::row`).
const YOU_ROWS: [Dest; 11] = [
    Dest::Account,
    Dest::Preferences,
    Dest::Computer,
    Dest::Assistant,
    Dest::Subscriptions,
    Dest::CloudMachines,
    Dest::Integrations,
    Dest::Installed,
    Dest::ApiKeys,
    Dest::Privacy,
    Dest::Referrals,
];
const ORG_ROWS: [Dest; 9] = [
    Dest::General,
    Dest::Members,
    Dest::Policy,
    Dest::CloudPolicy,
    Dest::ConnectorRules,
    Dest::Skills,
    Dest::Repositories,
    Dest::Usage,
    Dest::Audit,
];

impl Dest {
    /// Its name in this build's nav, page titles and search, where it differs from the shared label (which the
    /// parity tests keep equal to the Nexus app's).
    pub fn title(self) -> &'static str {
        match self {
            Dest::Computer => "This computer",
            Dest::Subscriptions => "Agents and plans",
            Dest::ApiKeys => "API keys",
            Dest::Members => "People",
            Dest::Policy => "Model access",
            Dest::Audit => "Audit log",
            other => other.label(),
        }
    }

    /// Its nav row's name, where a row holds several pages and says so: Developer holds API keys and Developer
    /// apps, Privacy and devices holds both, Integrations and Slack holds the connector rules and Slack, Usage and
    /// billing holds Usage, Budgets and Billing. The page keeps its own title.
    pub fn row_title(self) -> &'static str {
        match self {
            Dest::ApiKeys => "Developer",
            Dest::Privacy => "Privacy and devices",
            Dest::ConnectorRules => "Integrations and Slack",
            Dest::Usage => "Usage and billing",
            other => other.title(),
        }
    }

    /// The nav row that holds it: People holds Teams, Model access holds Providers, Usage holds Budgets (its
    /// Limits tab) and Billing, General holds Data (sharing and retention) and Design (its Branding row), This
    /// computer holds Local providers and Keep awake, Developer (API keys) holds Developer apps, Privacy holds
    /// Devices, and Integrations and Slack holds Slack.
    pub fn row(self) -> Dest {
        match self {
            Dest::KeepAwake | Dest::LocalProviders => Dest::Computer,
            Dest::Developer => Dest::ApiKeys,
            Dest::Devices => Dest::Privacy,
            Dest::Slack => Dest::ConnectorRules,
            Dest::Billing => Dest::Usage,
            Dest::Teams => Dest::Members,
            Dest::Providers => Dest::Policy,
            Dest::Budgets => Dest::Usage,
            Dest::Data | Dest::Design => Dest::General,
            other => other,
        }
    }

    /// The destinations whose sections this row holds, in order. Their sections are its sub-rows in the nav.
    pub fn tabs(self, visibility: &Visibility) -> Vec<Dest> {
        let tabs: &[Dest] = match self {
            Dest::Computer => &[Dest::Computer, Dest::LocalProviders, Dest::KeepAwake],
            Dest::ApiKeys => &[Dest::ApiKeys, Dest::Developer],
            Dest::Privacy => &[Dest::Privacy, Dest::Devices],
            Dest::ConnectorRules => &[Dest::ConnectorRules, Dest::Slack],
            Dest::Usage => &[Dest::Usage, Dest::Billing],
            Dest::Members => &[Dest::Members, Dest::Teams],
            Dest::Policy => &[Dest::Policy, Dest::Providers],
            Dest::General => &[Dest::General, Dest::Design],
            _ => return vec![self],
        };
        tabs.iter()
            .copied()
            .filter(|dest| *dest == self || dest.visible(visibility))
            .collect()
    }

    /// The sections of this row's destinations, in order. With more than one, each is a sub-row under the row in
    /// the nav (Preferences: Appearance, Notifications, Shortcuts).
    pub fn nav_sections(self, visibility: &Visibility) -> Vec<SettingsSection> {
        self.tabs(visibility)
            .into_iter()
            .flat_map(|dest| dest.sections().iter().copied())
            .collect()
    }
}

/// A place the nav's keyboard cursor can stand: a row, or a sub-row of the open row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NavItem {
    Row(Dest),
    Section(SettingsSection),
}

/// The nav's rows in order, with the sub-rows of the row that holds `open` under it.
pub(super) fn nav_items(visibility: &Visibility, open: Dest) -> Vec<NavItem> {
    let mut items = Vec::new();
    for dest in layout(visibility).into_iter().flat_map(|(_, rows)| rows) {
        items.push(NavItem::Row(dest));
        let sections = dest.nav_sections(visibility);
        if open.row() == dest && sections.len() > 1 {
            items.extend(sections.into_iter().map(NavItem::Section));
        }
    }
    items
}

/// This build's nav: its two parts and the rows this account sees in each.
pub(super) fn layout(visibility: &Visibility) -> Vec<(Part, Vec<Dest>)> {
    // A row this account cannot see still leaves its first visible tab as a row: Billing without Usage, Slack
    // without the connector rules.
    let shown = |rows: &[Dest]| -> Vec<Dest> {
        rows.iter()
            .filter_map(|row| {
                if *row == Dest::Account || row.visible(visibility) {
                    return Some(*row);
                }
                row.tabs(visibility).into_iter().find(|tab| tab != row)
            })
            .collect()
    };
    [(Part::You, shown(&YOU_ROWS)), (Part::Org, shown(&ORG_ROWS))]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

/// The rows of the nav this account sees, group by group; empty groups drop out.
pub(super) fn nav(visibility: &Visibility) -> Vec<(Group, Vec<Dest>)> {
    Group::ALL
        .into_iter()
        .map(|group| {
            let rows: Vec<Dest> = Dest::ALL
                .into_iter()
                .filter(|dest| {
                    dest.group() == group
                        && (dest.visible(visibility) || (visibility.signed_out && *dest == Dest::Account))
                })
                .collect();
            (group, rows)
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings › Privacy labels its account links with the same resolver the Settings navigation uses, through the
    /// hook `main` installs (`pages::install_settings_resolver`).
    #[test]
    fn account_link_labels_follow_the_same_native_resolver_as_navigation() {
        crate::pages::install_settings_resolver(crate::workspace::settings_path_is_native);
        for path in crate::pages::admin_account_link_paths() {
            assert!(resolve(path).is_some(), "{path} must open its native settings page");
            assert!(
                crate::pages::settings_path_is_native(path),
                "{path} must use the native navigation row"
            );
        }
    }

    /// Rows this build draws that the Nexus app's nav does not list as its own entries.
    fn only_here(dest: Dest) -> bool {
        matches!(
            dest,
            Dest::Account
                | Dest::Assistant
                | Dest::Slack
                | Dest::ConnectorRules
                | Dest::LocalProviders
                | Dest::Developer
                | Dest::KeepAwake
                | Dest::CloudMachines
                | Dest::CloudPolicy
                | Dest::Installed
        )
    }

    /// The Nexus web app's settings registry, as written: a copy of its `settings-navigation.ts`
    /// (`fixtures/settings-navigation.ts`). Refresh it when the web's registry changes.
    fn registry_source() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/settings-navigation.ts");
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("read {path}: {error}"))
    }

    /// Every quoted string right after `marker` in `source`, in order.
    fn quoted_after(source: &str, marker: &str) -> Vec<String> {
        source
            .match_indices(marker)
            .filter_map(|(at, _)| {
                let rest = source[at + marker.len()..].strip_prefix('"')?;
                rest.split_once('"').map(|(value, _)| value.to_string())
            })
            .collect()
    }

    /// The `settingsNav` function's body, without the search code after it.
    fn nav_source() -> String {
        let source = registry_source();
        let start = source.find("export function settingsNav").expect("settingsNav");
        let end = source[start..]
            .find("export function settingsKicker")
            .expect("settingsKicker")
            + start;
        source[start..end].to_string()
    }

    #[test]
    fn destinations_match_the_nexus_desktop_registry_in_order() {
        let source = nav_source();
        // `entry("slug", "Label", …`: each destination, in the nav's order.
        let theirs: Vec<(String, String)> = source
            .match_indices("entry(\"")
            .map(|(at, _)| {
                let rest = &source[at + 7..];
                let (slug, after) = rest.split_once("\", \"").expect("a label after the slug");
                (slug.to_string(), after.split_once('"').expect("label").0.to_string())
            })
            // The web's `connectors` row is Nexus UI's browser twin of `integrations`, not shown on desktop. Its
            // `overview` row is the Gateway home the web sidebar dropped; desktop keeps Overview
            // as a place of its own (`pages/`). Its `assistant` row is Nexus UI's Personality page, shown
            // only with `NEXUS_UI_ASSISTANT_SETTINGS`; this build's Assistant row opens the Assistant's own views.
            // Developer apps belongs to Nexus UI, which discovers support through its developer-clients query.
            .filter(|(slug, _)| !matches!(slug.as_str(), "connectors" | "overview" | "assistant" | "developer"))
            .collect();
        // The two Assistant rows open different pages, so their places and fields differ by design.
        let ours: Vec<(String, String)> = Dest::ALL
            .into_iter()
            // Slack is a nav row here, and a row on the Nexus app's Integrations page there. The
            // organization's connector rules are a row here and part of the Nexus app's connectors page.
            .filter(|dest| !only_here(*dest))
            .map(|dest| (dest.slug().to_string(), dest.label().to_string()))
            .collect();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn groups_match_the_nexus_desktop_registry() {
        let source = nav_source();
        let ids = quoted_after(&source, "id: ");
        let ours: Vec<String> = Group::ALL
            .iter()
            .map(|group| format!("{group:?}").to_lowercase())
            .collect();
        assert_eq!(ours, ids);
        for group in Group::ALL.into_iter().filter(|group| *group != Group::Global) {
            assert!(
                source.contains(&format!("label: \"{}\", part: \"account\"", group.label())),
                "{group:?}"
            );
        }
        // Each destination sits in the group that holds it there.
        for dest in Dest::ALL.into_iter().filter(|dest| !only_here(*dest)) {
            let at = source.find(&format!("entry(\"{}\"", dest.slug())).expect("entry");
            let group_at = source[..at].rfind("id: \"").expect("group");
            let id = source[group_at + 5..].split('"').next().unwrap_or_default();
            assert_eq!(id, format!("{:?}", dest.group()).to_lowercase(), "{dest:?}");
        }
    }

    /// Fields managed by this app.
    const ONLY_HERE: &[&str] = &[
        "transparency",
        "language",
        "shared-memory",
        "subsessions",
        "commit-co-author",
        "watch-notice-limit",
        "minimal-composer",
        "pin-prompt",
        "found-setting",
        "show-team",
        "new-design",
        "new-session-section",
        "import-setup",
        "browse",
    ];

    #[test]
    fn fields_aliases_and_keywords_match_the_nexus_desktop_registry() {
        let source = nav_source();
        // This build's Assistant fields are its own views; the web row's are its Personality page's.
        for dest in Dest::ALL.into_iter().filter(|dest| *dest != Dest::Assistant) {
            let Some(start) = source.find(&format!("entry(\"{}\"", dest.slug())) else {
                continue;
            };
            let end = Dest::ALL
                .iter()
                .filter_map(|other| source.find(&format!("entry(\"{}\"", other.slug())))
                .filter(|at| *at > start)
                .min()
                .unwrap_or(source.len());
            let body = &source[start..end];
            let fields: Vec<Field> = dest
                .fields(&Visibility::all())
                .into_iter()
                .filter(|field| !ONLY_HERE.contains(&field.anchor))
                .collect();
            let ours: Vec<String> = fields.iter().map(|field| field.anchor.to_string()).collect();
            assert_eq!(ours, quoted_after(body, "anchor: "), "{dest:?}'s fields");
            for field in fields {
                assert!(
                    body.contains(&format!("label: \"{}\"", field.label)),
                    "{dest:?}'s {} label",
                    field.anchor
                );
                for keyword in field.keywords {
                    assert!(
                        body.contains(&format!("\"{keyword}\"")),
                        "{dest:?} {} {keyword}",
                        field.anchor
                    );
                }
            }
            for also in dest.also() {
                assert!(body.contains(&format!("\"{also}\"")), "{dest:?} also {also}");
            }
            for keyword in dest.keywords() {
                assert!(body.contains(&format!("\"{keyword}\"")), "{dest:?} keyword {keyword}");
            }
        }
    }

    #[test]
    fn visibility_follows_the_account_as_the_nexus_app_does() {
        let rows =
            |visibility: &Visibility| -> Vec<Dest> { nav(visibility).into_iter().flat_map(|(_, rows)| rows).collect() };
        let all = rows(&Visibility::all());
        assert!(all.contains(&Dest::Members) && all.contains(&Dest::Billing) && all.contains(&Dest::Slack));
        assert!(!all.contains(&Dest::Account));

        // A personal account has no People. A member without the permissions sees no Providers, Slack, Referrals or
        // Billing.
        let personal = Visibility {
            personal: true,
            ..Visibility::default()
        };
        let groups: Vec<Group> = nav(&personal).into_iter().map(|(group, _)| group).collect();
        assert!(!groups.contains(&Group::People));
        let member = rows(&Visibility::default());
        for hidden in [
            Dest::Providers,
            Dest::Slack,
            Dest::Referrals,
            Dest::Billing,
            Dest::Usage,
            Dest::ConnectorRules,
        ] {
            assert!(!member.contains(&hidden), "{hidden:?}");
        }
        // Everyone keeps their own Integrations; only owners and admins get the organization's Integrations, in the
        // organization's part of this build's nav.
        assert!(member.contains(&Dest::Integrations));
        assert!(all.contains(&Dest::ConnectorRules));
        let parts = layout(&Visibility::all());
        let part_of = |dest: Dest| {
            parts
                .iter()
                .find(|(_, rows)| rows.contains(&dest))
                .map(|(part, _)| *part)
        };
        assert_eq!(part_of(Dest::Integrations), Some(Part::You));
        assert_eq!(part_of(Dest::ConnectorRules), Some(Part::Org));
        assert_eq!(Dest::Integrations.row_title(), "Integrations");
        assert_eq!(Dest::ConnectorRules.row_title(), "Integrations and Slack");
        assert!(
            Dest::Preferences
                .fields(&personal)
                .iter()
                .all(|field| field.anchor != "show-online")
        );

        // A locked Gateway offers no "Add a Gateway".
        let managed = Visibility {
            managed_gateway: true,
            ..Visibility::all()
        };
        assert!(
            Dest::Computer
                .fields(&managed)
                .iter()
                .all(|field| field.anchor != "add-gateway")
        );
    }

    #[test]
    fn gateway_permissions_drive_visibility_instead_of_role_names() {
        for role in ["owner", "admin", "member"] {
            let mut me = serde_json::json!({"tenant":{"id":"test", "kind":"company"}, "role":role});
            let account = crate::gateway::Account::from_json(&me).unwrap();
            assert!(!Visibility::from_account(Some(&account), false).billing);
            assert!(!Visibility::from_account(Some(&account), false).usage);
            me["permissions"] = serde_json::json!([
                "org.billing",
                "spend.read_all",
                "provider_keys.manage",
                "referrals.read",
                "chat_apps.manage"
            ]);
            let account = crate::gateway::Account::from_json(&me).unwrap();
            let visibility = Visibility::from_account(Some(&account), false);
            assert!(
                visibility.billing
                    && visibility.usage
                    && visibility.providers
                    && visibility.referrals
                    && visibility.slack
            );
            assert_eq!(account.role, role);
        }
    }

    #[test]
    fn every_native_settings_page_keeps_a_destination() {
        for id in PageId::ALL.into_iter().filter(|id| !id.is_place()) {
            let section = S::Page(id);
            assert!(
                section.dest().sections().contains(&section)
                    || matches!(id, PageId::ApiExplorer | PageId::Subscriptions),
                "{id:?} lost its destination"
            );
        }
        for section in [
            S::Appearance,
            S::Notifications,
            S::Shortcuts,
            S::ApiKeys,
            S::Account,
            S::Assistant,
        ] {
            assert!(section.dest().sections().contains(&section), "{section:?}");
        }
    }

    #[test]
    fn subsessions_anchors_open_the_same_field_at_launch_and_when_restored() {
        let cx = gpui_kit::TestAppContext::single();
        cx.update(|_| {
            let section = S::Page(PageId::Subsessions);
            for path in [
                "subsessions",
                "session-starts",
                "crew-spend-cap",
                "settings/subsessions#subsessions",
                "/settings#session-starts",
                "/settings/computer#session-starts",
                "/settings/worktrees#crew-spend-cap",
            ] {
                assert_eq!(resolve(path), Some(section), "{path}");
                assert_eq!(resolve_field(path), Some((section, "subsessions")), "{path}");
                assert!(
                    matches!(
                        super::super::last_place::place_of(path, None),
                        Some(super::super::Place::SettingsField(target, "subsessions")) if target == section
                    ),
                    "{path}"
                );
            }
            for term in ["subsession", "orchestration", "delegation", "subagent"] {
                assert!(
                    super::super::settings_search::search(term, &Visibility::all())
                        .iter()
                        .any(|hit| hit.dest == Dest::Computer && hit.section == Some(section)),
                    "{term}"
                );
            }
        });
    }

    #[test]
    fn watch_notice_limit_is_searchable_and_opens_its_row() {
        let section = S::Page(PageId::Subsessions);
        for path in [
            "/settings/computer#watch-notice-limit",
            "/settings/subsessions#watch-notice-limit",
        ] {
            assert_eq!(resolve(path), Some(section));
            assert_eq!(resolve_field(path), Some((section, "watch-notice-limit")));
        }
        for term in ["watch", "wake", "notices"] {
            assert!(
                super::super::settings_search::search(term, &Visibility::all())
                    .iter()
                    .any(|hit| {
                        hit.dest == Dest::Computer
                            && hit.section == Some(section)
                            && hit.anchor == Some("watch-notice-limit")
                    }),
                "{term}"
            );
        }
    }

    /// Subsessions is a section of This computer, after Hooks: no part of the nav holds it alone, and its old
    /// address opens it there.
    #[test]
    fn subsessions_is_a_section_of_this_computer() {
        let section = S::Page(PageId::Subsessions);
        assert_eq!(section.dest(), Dest::Computer);
        assert_eq!(section.anchor(), "subsessions");
        let sections = Dest::Computer.nav_sections(&Visibility::all());
        let hooks = sections.iter().position(|s| *s == S::Page(PageId::Hooks)).unwrap();
        assert_eq!(sections[hooks + 1], section);
        for path in ["/settings/subsessions", "/settings/computer#subsessions"] {
            assert_eq!(resolve(path), Some(section), "{path}");
        }
        let items = nav_items(&Visibility::all(), Dest::Computer);
        assert!(items.contains(&NavItem::Section(section)));
    }

    #[test]
    fn budgets_aliases_target_limits_without_changing_canonical_usage() {
        let usage = S::Page(PageId::Usage);
        assert_eq!(usage.dest(), Dest::Usage);
        assert_eq!(Dest::Usage.target(), None);
        assert_eq!(Dest::Budgets.first(), Some(usage));
        for path in [
            "/budgets",
            "/settings/budgets",
            "/settings/budgets#usage-limit",
            "/budgets#usage-limits",
        ] {
            assert_eq!(resolve(path), Some(usage), "{path}");
            assert_eq!(resolve_field(path), Some((usage, "usage-limits")), "{path}");
        }
        assert_eq!(resolve("/usage"), None);
        assert_eq!(resolve_field("/usage"), None);
    }

    #[test]
    fn old_addresses_open_their_section() {
        for (path, section) in [
            ("/settings", S::Appearance),
            ("/settings/preferences", S::Appearance),
            ("/settings/preferences#shortcuts", S::Shortcuts),
            ("/settings/appearance", S::Appearance),
            ("/settings/notifications", S::Notifications),
            ("/settings/computer", S::Page(PageId::Gateways)),
            ("/settings/privacy", S::Page(PageId::Privacy)),
            ("/settings/privacy#local-session-history", S::Page(PageId::Privacy)),
            ("/settings/privacy#outside-access", S::Page(PageId::Privacy)),
            ("/settings/computer#servers", S::Page(PageId::Servers)),
            ("/settings/computer#branch-prefix", S::Page(PageId::Worktrees)),
            ("/settings/this-computer", S::Page(PageId::DesktopApp)),
            ("/settings/local-sessions", S::Page(PageId::LocalSessions)),
            ("/settings/shared-memory", S::Page(PageId::SharedMemory)),
            ("/settings/computer#shared-memory", S::Page(PageId::SharedMemory)),
            ("/settings/plan-usage", S::Page(PageId::Agents)),
            ("/settings/agents", S::Page(PageId::Agents)),
            ("/settings/subscriptions#agent-codex", S::Page(PageId::Agents)),
            ("/settings/mcp", S::Page(PageId::Mcp)),
            ("/settings/integrations", S::Page(PageId::Connectors)),
            ("/settings/connectors", S::Page(PageId::Connectors)),
            ("/settings/integrations#mcp-servers", S::Page(PageId::Mcp)),
            ("/settings/skills", S::Page(PageId::Skills)),
            ("/skills", S::Page(PageId::Skills)),
            ("/settings/integrations#connectors", S::Page(PageId::Connectors)),
            ("/settings/api-keys", S::ApiKeys),
            ("/keys", S::ApiKeys),
            ("/settings/model-policy#web-search", S::Page(PageId::Policy)),
            ("/members", S::Page(PageId::Members)),
            ("/settings/api-explorer", S::Page(PageId::ApiExplorer)),
            ("/settings/connector-rules", S::Page(PageId::ConnectorRules)),
            ("/settings/connector-rules#who-can-use", S::Page(PageId::ConnectorRules)),
        ] {
            assert_eq!(resolve(path), Some(section), "{path}");
        }
        // Each connectors page links to the other by an address that opens it.
        assert_eq!(
            resolve(crate::pages::connectors_addresses().0),
            Some(S::Page(PageId::Connectors))
        );
        assert_eq!(
            resolve(crate::pages::connectors_addresses().1),
            Some(S::Page(PageId::ConnectorRules))
        );
        assert!(PageId::Skills.is_native());
        assert_eq!(S::Page(PageId::Skills).dest(), Dest::Skills);
        assert_eq!(resolve("/usage"), None);
        assert!(
            Dest::Data
                .fields(&Visibility::all())
                .iter()
                .all(|field| field.section == Some(S::Page(PageId::General)))
        );
        // Account › Assistant's web address is the Assistant's Memory view, not a Settings page: its fields resolve under
        // `/settings/assistant` (`the_assistant_page_and_its_views_open_inside_settings`).
        for dest in Dest::ALL.into_iter().filter(|dest| *dest != Dest::Assistant) {
            for field in dest.fields(&Visibility::all()) {
                if let Some(section) = field.section {
                    assert_eq!(resolve(&format!("{}#{}", dest.web_path(), field.anchor)), Some(section));
                }
            }
        }
    }

    #[test]
    fn data_addresses_open_general_without_changing_its_canonical_destination() {
        let general = S::Page(PageId::General);
        assert_eq!(Dest::Data.first(), Some(general));
        assert_eq!(general.dest(), Dest::General);
        for path in [
            "/settings/data",
            "/settings/data#sharing-settings",
            "/settings/data#retention-days",
        ] {
            assert_eq!(resolve(path), Some(general), "{path}");
        }
        assert_eq!(Dest::Data.row(), Dest::General);
        assert_eq!(Dest::Budgets.sections(), &[S::Page(PageId::Usage)]);
    }

    #[test]
    fn the_nav_layout_rows_and_tabs() {
        let all = Visibility::all();
        let plain = Visibility::default();
        for visibility in [&all, &plain] {
            let parts = layout(visibility);
            assert_eq!(parts[0].0, Part::You);
            assert_eq!(parts[0].1[0], Dest::Account, "Account is first");
            assert_eq!(parts[1].0, Part::Org);
        }
        let parts = layout(&all);
        assert_eq!(
            parts[0].1,
            YOU_ROWS
                .iter()
                .copied()
                .filter(|d| *d == Dest::Account || d.visible(&all))
                .collect::<Vec<_>>()
        );
        assert_eq!(parts[0].1.len(), 11);
        // Keep awake is a page inside This computer's fold, its last, not a row of its own.
        assert!(!parts[0].1.contains(&Dest::KeepAwake));
        assert_eq!(Dest::KeepAwake.row(), Dest::Computer);
        assert_eq!(Dest::Computer.tabs(&all), vec![Dest::Computer, Dest::KeepAwake]);
        assert_eq!(
            Dest::Computer.nav_sections(&all).last(),
            Some(&S::Page(PageId::KeepAwake))
        );
        let items = nav_items(&all, Dest::KeepAwake);
        assert!(items.contains(&NavItem::Section(S::Page(PageId::KeepAwake))));
        assert_eq!(resolve("/settings/keep-awake"), Some(S::Page(PageId::KeepAwake)));
        assert_eq!(
            resolve("/settings/keep-awake#keep-awake-display"),
            Some(S::Page(PageId::KeepAwake))
        );
        assert_eq!(parts[1].1.first(), Some(&Dest::General));
        assert!(parts[1].1.contains(&Dest::Members) && parts[1].1.contains(&Dest::Policy));
        // Hidden-by-permission rows drop out of the default layout, Account stays.
        let hidden = layout(&plain);
        assert!(hidden[0].1.contains(&Dest::Account));
        assert!(!hidden[0].1.contains(&Dest::Referrals));
        // Tabs live under their rows, never as rows.
        for (_, rows) in &parts {
            assert!(!rows.contains(&Dest::Teams) && !rows.contains(&Dest::Providers));
            assert!(!rows.contains(&Dest::Budgets) && !rows.contains(&Dest::Data) && !rows.contains(&Dest::Design));
        }
        assert_eq!(Dest::Teams.row(), Dest::Members);
        assert_eq!(Dest::Providers.row(), Dest::Policy);
        assert_eq!(Dest::Budgets.row(), Dest::Usage);
        assert_eq!(Dest::Data.row(), Dest::General);
        assert_eq!(Dest::Design.row(), Dest::General);
        assert_eq!(Dest::Skills.row(), Dest::Skills);
        assert_eq!(Dest::Members.tabs(&all), vec![Dest::Members, Dest::Teams]);
        assert_eq!(Dest::Policy.tabs(&all), vec![Dest::Policy, Dest::Providers]);
        assert_eq!(Dest::Usage.tabs(&all), vec![Dest::Usage, Dest::Billing]);
    }

    /// The order and row names the Nexus web app shares (You, then the organization).
    #[test]
    fn rows_follow_the_shared_order_and_names() {
        let titles = |visibility: &Visibility| -> Vec<Vec<&'static str>> {
            layout(visibility)
                .into_iter()
                .map(|(_, rows)| rows.into_iter().map(Dest::row_title).collect())
                .collect()
        };
        assert_eq!(
            titles(&Visibility::all()),
            vec![
                vec![
                    "Account",
                    "Preferences",
                    "This computer",
                    "Nexus",
                    "Agents and plans",
                    "Cloud machines",
                    "Integrations",
                    "Installed",
                    "Developer",
                    "Privacy and devices",
                    "Referrals",
                ],
                vec![
                    "General",
                    "People",
                    "Model access",
                    "Cloud policy",
                    "Integrations and Slack",
                    "Skills",
                    "Repositories",
                    "Usage and billing",
                    "Audit log",
                ],
            ]
        );
        // A hidden row leaves its first visible tab: Billing without Usage, Slack without the connector rules.
        let some = Visibility {
            usage: false,
            connector_rules: false,
            ..Visibility::all()
        };
        let org = &layout(&some)[1].1;
        assert!(org.contains(&Dest::Billing) && org.contains(&Dest::Slack));
        assert!(!org.contains(&Dest::Usage) && !org.contains(&Dest::ConnectorRules));
        // Pages keep their own titles; only the nav row names the group.
        assert_eq!(Dest::ApiKeys.title(), "API keys");
        assert_eq!(Dest::Privacy.nav_sections(&Visibility::all()).len(), 2);
    }

    /// One name for the page that holds the agents' setup: the sidebar row, the page heading, the section's own name
    /// and the setup line's link. A person finds it by the name they read.
    #[test]
    fn the_setup_link_names_the_agents_page() {
        let page = crate::setup::agent::SETTINGS_PAGE;
        assert_eq!(Dest::Subscriptions.row_title(), page, "the sidebar row");
        assert_eq!(Dest::Subscriptions.title(), page, "the page heading");
        assert_eq!(S::Page(PageId::Agents).section_title(), page);
        assert_eq!(PageId::Agents.label(), page);
        assert_eq!(crate::setup::agent::SETTINGS_LINK, format!("{page} ›"));
        assert!(Dest::Subscriptions.sections().contains(&S::Page(PageId::Agents)));
    }

    /// Cloud and Servers left This computer for Cloud machines. Old links open them there.
    #[test]
    fn cloud_and_servers_open_under_cloud_machines() {
        for (path, section) in [
            ("/settings/computer#servers", S::Page(PageId::Servers)),
            ("/settings/computer#cloud", S::Page(PageId::Cloud)),
            ("/settings/servers", S::Page(PageId::Servers)),
            ("/settings/cloud", S::Page(PageId::Cloud)),
            ("/settings/cloud-machines", S::Page(PageId::Cloud)),
        ] {
            assert_eq!(resolve(path), Some(section), "{path}");
            assert_eq!(section.dest(), Dest::CloudMachines, "{path}");
        }
        assert!(!Dest::Computer.sections().contains(&S::Page(PageId::Servers)));
        assert_eq!(Dest::CloudPolicy.web_path(), "settings/cloud-policy");
        assert_eq!(Dest::Installed.web_path(), "settings/installed");
        assert!(Dest::CloudPolicy.first().is_none(), "opens in the browser");
    }

    /// A4: Account › Assistant shows only with an agent API (and in Local mode), under Account. Its row opens its own
    /// page in Settings, and each of the Assistant's views opens inside Settings too. Its web address is the browser's
    /// way in, and never resolves to Settings.
    #[test]
    fn the_assistant_page_and_its_views_open_inside_settings() {
        assert_eq!(Dest::Assistant.group(), Group::Account);
        assert_eq!(Dest::Assistant.sections(), &[S::Assistant]);
        assert_eq!(
            Dest::Assistant.first_for(&Visibility::signed_out(false)),
            Some(S::Assistant)
        );
        assert!(!S::Assistant.needs_account(), "it explains itself without an account");
        assert_eq!(Dest::Assistant.web_path(), "agent?view=memory");
        let anchors: Vec<_> = Dest::Assistant
            .fields(&Visibility::all())
            .into_iter()
            .map(|field| (field.anchor, field.section))
            .collect();
        assert_eq!(
            anchors,
            AssistantPart::ALL.map(|part| (part.anchor(), Some(S::AssistantView(part)))),
            "every view is a field that opens inside Settings"
        );
        for part in AssistantPart::ALL {
            let view = S::AssistantView(part);
            assert_eq!(view.dest(), Dest::Assistant);
            assert!(view.needs_account());
            let path = format!("/settings/assistant#{}", part.anchor());
            assert_eq!(resolve(&path), Some(view), "{path}");
            assert_eq!(resolve_field(&path), None, "a view, not a field to scroll to");
        }
        assert_eq!(resolve("/settings/assistant"), Some(S::Assistant));
        assert_eq!(
            resolve("/agent?view=memory"),
            None,
            "the Memory view's address stays the Assistant's"
        );
        assert_eq!(resolve_local_gateway_link("/settings/assistant"), None);
        let without = Visibility::from_account(None, false);
        assert!(!Dest::Assistant.visible(&without));
        assert!(!layout(&without)[0].1.contains(&Dest::Assistant));
        let with = without.with_assistant(true);
        assert!(Dest::Assistant.visible(&with));
        assert!(layout(&with)[0].1.contains(&Dest::Assistant));
        assert!(
            nav(&with)
                .iter()
                .any(|(group, rows)| *group == Group::Account && rows.contains(&Dest::Assistant))
        );
    }

    /// A22·d: the Assistant's contact card opens Accounts natively, and its Settings where Account › Assistant goes
    /// (`pages/agent/contact_card.rs`).
    #[test]
    fn the_assistant_card_opens_the_homes_settings_has() {
        let accounts = crate::pages::agent::CARD_ACCOUNTS;
        assert!(
            resolve_field(accounts).is_some() || resolve(accounts).is_some(),
            "{accounts}"
        );
        assert_eq!(crate::pages::agent::CARD_SETTINGS, Dest::Assistant.web_path());
    }

    #[test]
    fn design_systems_opens_natively_under_the_existing_general_row() {
        assert_eq!(
            resolve("/settings/design-systems"),
            Some(S::Page(PageId::DesignSystems))
        );
        assert!(PageId::DesignSystems.is_native());
        assert_eq!(S::Page(PageId::DesignSystems).dest(), Dest::Design);
        assert_eq!(Dest::Design.row(), Dest::General);
        assert_eq!(
            Dest::General.nav_sections(&Visibility::all()),
            vec![S::Page(PageId::General), S::Page(PageId::DesignSystems)]
        );
    }

    #[test]
    fn the_open_row_shows_its_sections_as_sub_rows() {
        let all = Visibility::all();
        assert_eq!(
            Dest::Preferences.nav_sections(&all),
            vec![S::Appearance, S::Notifications, S::Shortcuts]
        );
        assert_eq!(
            Dest::Members.nav_sections(&all),
            vec![S::Page(PageId::Members), S::Page(PageId::Teams)]
        );
        assert_eq!(
            Dest::Privacy.nav_sections(&all),
            vec![S::Page(PageId::Privacy), S::Page(PageId::Devices)]
        );
        assert_eq!(Dest::Audit.nav_sections(&all), vec![S::Page(PageId::Audit)]);
        // Only the open row unfolds; a row with one section never does.
        let items = nav_items(&all, Dest::Teams);
        let people = items
            .iter()
            .position(|item| *item == NavItem::Row(Dest::Members))
            .unwrap();
        assert_eq!(items[people + 1], NavItem::Section(S::Page(PageId::Members)));
        assert_eq!(items[people + 2], NavItem::Section(S::Page(PageId::Teams)));
        assert!(!items.contains(&NavItem::Section(S::Appearance)));
        let audit = nav_items(&all, Dest::Audit);
        assert!(audit.iter().all(|item| matches!(item, NavItem::Row(_))));
    }

    #[test]
    fn only_table_sections_are_wider_than_a_form() {
        let tables = [PageId::Members, PageId::Teams, PageId::Audit, PageId::Repositories];
        let all = Visibility::all();
        for dest in Dest::ALL {
            for section in dest.nav_sections(&all) {
                let table = matches!(section, S::Page(id) if tables.contains(&id));
                let want = if table {
                    SettingsWidth::Table
                } else {
                    SettingsWidth::Form
                };
                assert_eq!(section.width(), want, "{section:?} under {dest:?}");
            }
        }
        assert!(SettingsWidth::Table.points() > SettingsWidth::Form.points());
    }

    #[test]
    fn model_access_and_this_computer_keep_one_width() {
        let all = Visibility::all();
        for row in [Dest::Policy, Dest::Computer, Dest::Preferences, Dest::Integrations] {
            let widths: Vec<_> = row
                .nav_sections(&all)
                .into_iter()
                .map(|section| section.width())
                .collect();
            assert!(
                widths.iter().all(|width| *width == SettingsWidth::Form),
                "{row:?} mixes widths: {widths:?}"
            );
        }
    }
}

/// Resolve Subsessions fields and their older Projects & worktrees addresses.
fn subsessions_anchor(path: &str) -> Option<&'static str> {
    let path = path.trim_matches('/');
    let anchor = match path.split_once('#') {
        Some(("settings" | "settings/computer" | "settings/worktrees" | "settings/subsessions", anchor)) => anchor,
        Some(_) => return None,
        None => path,
    };
    match anchor {
        "subsessions" | "session-starts" | "crew-spend-cap" => Some("subsessions"),
        "watch-notice-limit" => Some("watch-notice-limit"),
        _ => None,
    }
}

/// Resolve a known field independently of the caller's permissions. Visibility controls discovery, not routing.
pub(super) fn resolve_field(path: &str) -> Option<(SettingsSection, &'static str)> {
    if let Some(field) = subsessions_anchor(path) {
        return Some((S::Page(PageId::Subsessions), field));
    }
    let (page, anchor) = path.split_once('#').unwrap_or((path, ""));
    let dest = Dest::ALL.into_iter().find(|dest| {
        page.trim_matches('/') == format!("settings/{}", dest.slug())
            || dest
                .also()
                .iter()
                .any(|alias| alias.trim_matches('/') == page.trim_matches('/'))
    })?;
    // An Assistant view is a place of its own, not a field to scroll to: `resolve` opens it.
    if dest == Dest::Assistant {
        return None;
    }
    if dest == Dest::Budgets && matches!(anchor, "" | "usage-limits" | "usage-limit") {
        return Some((S::Page(PageId::Usage), "usage-limits"));
    }
    let anchor = if anchor.is_empty() { dest.target()? } else { anchor };
    dest.fields(&Visibility::all())
        .into_iter()
        .find(|field| field.anchor == anchor)
        .and_then(|field| field.section.map(|section| (section, field.anchor)))
}

#[cfg(test)]
mod local_provider_tests {
    use super::*;

    #[test]
    fn local_provider_route_and_search_are_independent_of_organization_providers() {
        assert_eq!(resolve("/settings/local-providers"), Some(S::LocalProviders));
        assert_eq!(resolve("/settings/providers"), Some(S::Page(PageId::Providers)));
        assert!(!Dest::LocalProviders.visible(&Visibility::default()));

        let local = Visibility::signed_out(false);
        assert!(Dest::LocalProviders.visible(&local));
        assert!(Dest::Providers.visible(&local));
        for query in ["BYOK", "bring your own key", "model server"] {
            let hits = crate::workspace::settings_search::search(query, &local);
            assert!(hits.iter().any(|hit| hit.section == Some(S::LocalProviders)), "{query}");
        }

        let member = Visibility {
            local_providers: true,
            ..Visibility::default()
        };
        assert!(Dest::LocalProviders.visible(&member));
        assert!(!Dest::Providers.visible(&member));
        assert!(Dest::Providers.visible(&Visibility::all()));
    }

    #[test]
    fn keyboard_nav_keeps_local_providers_after_computer_in_you() {
        let signed_in = Visibility {
            local_providers: true,
            ..Visibility::all()
        };
        let parts = layout(&signed_in);
        assert_eq!(parts[0].0, Part::You);
        assert!(parts[0].1.contains(&Dest::Integrations), "personal Connections");
        assert_eq!(parts[1].0, Part::Org);
        assert!(parts[1].1.contains(&Dest::ConnectorRules), "organization Integrations");
        assert!(!parts[1].1.contains(&Dest::LocalProviders));

        // Local providers is a section of This computer, right after its own sections.
        assert!(!parts[0].1.contains(&Dest::LocalProviders));
        assert_eq!(Dest::LocalProviders.row(), Dest::Computer);
        let rows = nav_items(&signed_in, Dest::LocalProviders);
        assert!(rows.contains(&NavItem::Section(S::LocalProviders)));
    }
}

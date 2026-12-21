//! Antigravity's session: `agy acp`, the Agent Client Protocol ([`crate::acp`]).
//! The run's Sandbox switch and last-known Auto support decide its launch flags.
//! The account policy decides which commands run unasked when the account lacks its own Auto mode.
//! The recorded ACP fixtures pin mode ordering, settings, read receipts, and idle turns.

use nexus_agents::AgentT;
use nexus_agents::Antigravity;
use nexus_local_agents::LocalAgentT;

use std::borrow::Cow;
use std::time::Duration;

use serde_json::{Value, json};

use super::{
    AccountFolders, AppTools, EVERY_MODE, Harness, Instructions, LEGACY_COMPACTION_INSTRUCTIONS_REFUSAL,
    LEGACY_TASK_CONTROL_HINTS, LinkedPolicy, McpDelivery, McpStatus, ModeSettings, PlanDepth, PlanFuture, PlanProbe,
    PlanSeen, RevertCursor, RunFacts, SessionFeatures, TaskControlHints, effort_under,
};
use crate::acp::{
    AppHttp, AutoMode, Driver, McpTool, ModeMapping, Profile, ProfileKind, ThinkingLevels, mcp_name_segment,
};
use crate::driver::{Protocol, Start};
use crate::event::{AgentCapabilities, Effort, PermissionMode, Via};
use crate::mcp_servers::{AppServers, McpServer, Values};
use crate::orchestra::{AppToolAccess, Toolsets};
use crate::plans;

/// Shown once on a new session or mode switch to Auto or Full access when agy does not offer ACP `auto`: agy's cloud
/// policy (not exposed over ACP) still decides which commands run without asking. Silent when a resumed conversation
/// reopens.
pub(crate) const ACCOUNT_POLICY_NOTICE: &str =
    "Your Antigravity account policy decides which commands run without asking.";

/// Whether Full access shows [`ACCOUNT_POLICY_NOTICE`]: only once this run's agy said it offers no `auto` (a managed
/// account). A Workspace admin can turn `always-proceed` off for such an account, and agy then asks despite
/// `--settings`. Auto shows the notice through its fallback. Full access never asks for `auto`, so an account whose
/// list names `auto` but refuses it shows no notice in Full access until an Auto request in the same run is refused.
fn full_access_follows_account_policy(mode: PermissionMode, auto_offered: Option<bool>) -> bool {
    mode == PermissionMode::BypassPermissions && auto_offered == Some(false)
}

/// The sign-in agy offers for a personal Google account.
const SIGN_IN: &str = "oauth-personal";
const SANDBOX_FLAG: &str = "--sandbox";
const APP_HTTP_SINCE: (u64, u64, u64) = (1, 5, 24);

static APP_HTTP: AppHttp = AppHttp {
    prepare: Some(|_, spawn| {
        Box::pin(async {
            let probe = super::acp_http::probe_spawn(spawn);
            super::acp_http::check_http(&probe)
                .await
                .ok_or_else(|| crate::acp::app_http_unchecked("Antigravity"))
        })
    }),
    // agy accepts authenticated HTTP servers without advertising the ACP capability.
    supports: |_, version| version.is_some_and(|version| !nexus_local_agents::older_than(version, APP_HTTP_SINCE)),
    tool_access: |spawn| {
        if spawn.args.iter().any(|arg| arg == SANDBOX_FLAG) {
            AppToolAccess::ReportOnly
        } else {
            AppToolAccess::NoTerminal
        }
    },
    shell: "run_command",
    shell_disabled_at_launch: false,
    discovery_notification: None,
    shell_aliases: &[],
};

/// How long agy stays silent, with no tool call running and no approval open, before a turn it started itself counts
/// as ended: agy says nothing when such a turn ends ([`Protocol::quiet`]).
pub(crate) const OWN_TURN_QUIET: Duration = Duration::from_secs(30);

/// agy's thinking levels: low, medium and high, and xhigh for the models `agy models` lists at it.
fn thought_level(effort: Effort) -> Option<&'static str> {
    match effort {
        Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
        Effort::Xhigh => Some("xhigh"),
        _ => None,
    }
}

/// The arguments for one run in `mode`: agy's global flags, then `acp`. `sandbox`: the Sandbox switch, which adds
/// `--sandbox` in every mode. `auto`: whether agy offers its `auto` mode, as its last run said; None when no run has
/// said. Auto without agy's `auto` also passes `--sandbox`, so `proceed-in-sandbox` has a sandbox to run in. agy reads
/// them as it starts, for that run. The conversation's id goes in `session/load`, not on the command line.
pub fn args(mode: PermissionMode, sandbox: bool, auto: Option<bool>) -> Vec<String> {
    let launch = LaunchSettings::new(mode, sandbox, auto);
    let mut args = Vec::new();
    if launch.sandbox {
        args.push(SANDBOX_FLAG.to_string());
    }
    if let Some(permission) = launch.permission {
        args.push("--settings".to_string());
        args.push(json!({ "toolPermission": permission }).to_string());
    }
    args.push("acp".to_string());
    args
}

/// Settings agy reads once, before ACP opens the conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LaunchSettings {
    sandbox: bool,
    permission: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolStatus {
    Available,
    Sandboxed,
    RestartRequired,
}

impl ToolStatus {
    fn describe(self, offered: bool) -> &'static str {
        match self {
            Self::Sandboxed => "unavailable in the sandbox",
            Self::RestartRequired => "unavailable until Antigravity restarts",
            Self::Available if offered => "offered",
            Self::Available => "unavailable",
        }
    }

    pub(crate) fn crew_refusal(self) -> Option<crate::linked::OrchError> {
        use crate::linked::{OrchCode, OrchError};
        let (code, message) = match self {
            Self::Sandboxed => (
                OrchCode::Sandboxed,
                "This Antigravity run is sandboxed, so it cannot start or manage subsessions. Turn off the Sandbox switch if it is on. Select a mode that runs outside the sandbox, then send a message.",
            ),
            Self::RestartRequired => (
                OrchCode::RestartRequired,
                "Antigravity needs a restart before it can start or manage subsessions. Send a message after this turn to apply its current settings.",
            ),
            Self::Available => return None,
        };
        Some(OrchError::new(code, message))
    }
}

impl LaunchSettings {
    pub(crate) fn new(mode: PermissionMode, sandbox: bool, auto: Option<bool>) -> Self {
        Self {
            sandbox: sandboxed(mode, sandbox, auto),
            permission: tool_permission(mode, auto),
        }
    }

    pub(crate) fn tool_status(self, expected: Self) -> ToolStatus {
        if self.sandbox {
            ToolStatus::Sandboxed
        } else if self != expected {
            ToolStatus::RestartRequired
        } else {
            ToolStatus::Available
        }
    }

    pub(crate) fn mode_settings(
        self,
        mode: PermissionMode,
        auto: Option<bool>,
        tools: Option<Toolsets>,
        expected: Self,
    ) -> ModeSettings {
        let mode_id = acp_mode_id(mode, auto);
        let mut settings = vec![("modeId", mode_id.into())];
        if let Some(permission) = self.permission {
            settings.push(("toolPermission", permission.into()));
        }
        if self.sandbox {
            settings.push((SANDBOX_FLAG, "on".into()));
        }
        if tools.is_some() {
            settings.push(("nexus_app tools", self.permission.unwrap_or(mode_id).into()));
        }
        let status = self.tool_status(expected);
        settings.push((
            "Terminal tools",
            ToolStatus::Available
                .describe(tools.is_some_and(|tools| tools.terminal))
                .into(),
        ));
        if tools.is_some() || status != ToolStatus::Available {
            settings.push((
                "Subsession tools",
                status.describe(tools.is_some_and(|tools| tools.crew)).into(),
            ));
        }
        ModeSettings(settings)
    }
}

/// The page guidance's line for agents whose tool answers reach the app, which then shows a published page as a card;
/// they print the link only when asked.
const PAGE_CARD_LINE: &str = "The app shows a published page as a card, so you need not print its link when you publish it. When the person asks for a page's link, give the link from the tool answer's `View it:` line.";
/// agy forwards no tool answer to the app (agy 1.5.15: an MCP tool's `tool_call_update` has no content), so the app
/// finds a page only in the reply; the built-in server adds the link to the answer (nexus-desktop-mcp's
/// `with_view_link`).
const PAGE_LINK_LINE: &str = "After you create or update a page, print the viewer link from the tool answer's `View it:` line in your reply: the app shows the page as a card from that link.";

/// The workbench's instructions as agy gets them, appended to its system prompt.
fn instructions(servers: &AppServers) -> String {
    let tools = servers.session_tools;
    let mut text = crate::driver::session_tool_instructions_for(super::ToolNames::Bare, tools)
        .replace(PAGE_CARD_LINE, PAGE_LINK_LINE);
    if servers.tool_access == AppToolAccess::ReportOnly {
        text = text.replacen(&format!("{}\n\n", crate::driver::SESSIONS_GUIDANCE), "", 1);
        text.push_str("\n\nThis Antigravity run uses its sandbox. It cannot start or manage subsessions. Tell the person when a request needs those tools.");
    }
    if !tools.is_some_and(|tools| tools.terminal) {
        text = format!("{text}\n\nUse {} for shell commands.", APP_HTTP.shell);
    }
    text
}

pub(crate) const ACP_PROFILE: Profile = Profile {
    steering: crate::acp::Steering::None,
    name: Cow::Borrowed("Antigravity"),
    sign_in: Some(Cow::Borrowed(SIGN_IN)),
    subscription_auth: None,
    sign_in_help: Cow::Borrowed("Run `agy` in a terminal and sign in with Google"),
    gateway_provider: None,
    app_http: Some(&APP_HTTP),
    kind: ProfileKind::BuiltIn {
        #[cfg(feature = "grok")]
        plan_usage: None,
        meta: |_, _, tools, memory| {
            let mut text = instructions(tools);
            crate::startup_memory::append(&mut text, memory);
            json!({ "antigravity": { "systemPrompt": { "append": text } } })
        },
    },
    modes: Some(ModeMapping {
        native: |mode| Some(mode_id(mode)),
        observed: |id| Some(mode_of(id)),
        accepts_unreported_opening: false,
        confirm_opening: false,
        requested: |mode, auto| Some(acp_mode_id(mode, auto)),
        at_start: |_, _| false,
        opening_notice: |_| None,
    }),
    auto: Some(AutoMode {
        id: "auto",
        unknown_mode_error: -32602,
        policy_notice: Cow::Borrowed(ACCOUNT_POLICY_NOTICE),
        notice_for: full_access_follows_account_policy,
    }),
    reports_auto_offered: true,
    levels: Some(ThinkingLevels {
        option: "thought_level",
        value: thought_level,
        unsupported: Cow::Borrowed("Antigravity thinks at low, medium, high or extra high."),
    }),
    mcp_result_wrapper: None,
    own_turn_quiet: OWN_TURN_QUIET,
    tool_presentation: None,
    mcp_tool_name: Some(mcp_tool_name),
    mcp_tool_output: None,
    tool_session_failure: None,
    wait_for_tool_kind: false,
};

/// Whether Auto runs as agy's own `auto` mode, whose classifier decides what runs: only once agy said it offers it
/// (a personal plan). Otherwise the app's `toolPermission` and sandbox stand in.
fn runs_agys_auto(mode: PermissionMode, auto_offered: Option<bool>) -> bool {
    mode == PermissionMode::Auto && auto_offered == Some(true)
}

/// agy's `toolPermission` for `mode`, passed in `--settings` for that run only ([`args`]). Auto's applies
/// only where agy has no `auto` mode of its own. None: the run passes none.
pub(crate) fn tool_permission(mode: PermissionMode, auto_offered: Option<bool>) -> Option<&'static str> {
    if runs_agys_auto(mode, auto_offered) {
        return None;
    }
    match mode {
        PermissionMode::Default | PermissionMode::AcceptEdits => Some("request-review"),
        PermissionMode::Plan => None,
        PermissionMode::Auto => Some("proceed-in-sandbox"),
        PermissionMode::BypassPermissions => Some("always-proceed"),
    }
}

/// Whether the run passes `--sandbox`: the Sandbox switch in every mode, and Auto without agy's own `auto`, so
/// `proceed-in-sandbox` has a sandbox to run in.
pub(crate) fn sandboxed(mode: PermissionMode, switch: bool, auto_offered: Option<bool>) -> bool {
    switch || (mode == PermissionMode::Auto && !runs_agys_auto(mode, auto_offered))
}

/// agy's modes. Auto runs as agy's auto mode. Full access runs as `accept-edits` with `always-proceed`
/// ([`tool_permission`]) on every plan: agy's auto "asks before irreversible actions" (its own mode description), and
/// Full access never asks.
pub(crate) fn mode_id(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Default => "default",
        PermissionMode::AcceptEdits | PermissionMode::BypassPermissions => "accept-edits",
        PermissionMode::Auto => "auto",
        PermissionMode::Plan => "plan",
    }
}

/// The session's mode for agy's mode `id`, as a session's answer names the one it runs. Ask first for one it does not
/// name or this client does not know.
pub(crate) fn mode_of(id: Option<&str>) -> PermissionMode {
    match id {
        Some("accept-edits") => PermissionMode::AcceptEdits,
        Some("auto") => PermissionMode::Auto,
        Some("plan") => PermissionMode::Plan,
        _ => PermissionMode::Default,
    }
}

/// The ACP `modeId` to send for `mode`: Auto sends `accept-edits` once agy is known to have no `auto` mode, so
/// workspace edits still auto-approve while `--settings` `toolPermission` governs tool approval. When agy has not said,
/// `auto` goes first, and a refusal sends `accept-edits` ([`crate::acp`]). Full access always sends `accept-edits`.
pub(crate) fn acp_mode_id(mode: PermissionMode, auto_offered: Option<bool>) -> &'static str {
    if mode == PermissionMode::Auto && auto_offered == Some(false) {
        "accept-edits"
    } else {
        mode_id(mode)
    }
}

/// agy 1.5.29 wraps MCP calls in `rawInput`. Legacy names need a passed server to resolve their underscores.
fn mcp_tool_name<'a>(update: &'a Value, servers: &[String]) -> Option<McpTool<'a>> {
    let name = update.get("name")?.as_str()?;
    if name == "call_mcp_tool" {
        let raw = &update["rawInput"];
        return Some(wrapped_mcp_tool(raw, servers).unwrap_or_else(|| McpTool {
            name: name.into(),
            input: Some(Cow::Borrowed(raw)),
        }));
    }
    let rest = name.strip_prefix("mcp_")?;
    let (server, tool) = servers
        .iter()
        .filter_map(|server| Some((server, rest.strip_prefix(server.as_str())?.strip_prefix('_')?)))
        .filter(|(_, tool)| !tool.is_empty())
        .max_by_key(|(server, _)| server.len())?;
    Some(McpTool {
        name: format!("mcp__{server}__{tool}"),
        input: None,
    })
}

fn wrapped_mcp_tool<'a>(raw: &'a Value, servers: &[String]) -> Option<McpTool<'a>> {
    let server = raw["ServerName"].as_str()?;
    let tool = raw["ToolName"].as_str()?;
    if !mcp_name_segment(server)
        || !mcp_name_segment(tool)
        || server.starts_with('_')
        || server.ends_with('_')
        || tool.starts_with('_')
    {
        return None;
    }
    // App cards and routing give these names special meaning. Keep unlaunched names in the raw wrapper.
    if matches!(
        server,
        crate::mcp_servers::BUILTIN | crate::mcp_servers::BROWSER | crate::orchestra::SERVER
    ) && !servers.iter().any(|passed| passed == server)
    {
        return None;
    }
    Some(McpTool {
        name: format!("mcp__{server}__{tool}"),
        input: Some(Cow::Borrowed(raw.get("Arguments").unwrap_or(raw))),
    })
}

impl Harness for Antigravity {
    /// The Sandbox switch and whether agy offers `auto` decide its flags ([`args`]).
    fn args(&self, start: &Start, run: &RunFacts) -> Vec<String> {
        args(start.mode, run.sandbox, run.auto_offered)
    }

    fn protocol(&self, start: &Start) -> Box<dyn Protocol> {
        Box::new(Driver::new(start, ACP_PROFILE))
    }

    /// agy reports no task controls over ACP.
    fn capabilities(&self, _version: Option<&str>) -> Option<AgentCapabilities> {
        None
    }

    fn live_capabilities(&self, version: Option<&str>, commands: Option<&[String]>) -> AgentCapabilities {
        AgentCapabilities {
            version: version.map(String::from),
            commands: commands.map(<[_]>::to_vec),
            ..AgentCapabilities::default()
        }
    }

    fn session_features(&self) -> SessionFeatures {
        SessionFeatures {
            native_commands: Some(super::NativeCommands { compact: None }),
            compact_instructions_refusal: Some(LEGACY_COMPACTION_INSTRUCTIONS_REFUSAL),
            live_rename: false,
            reads_account: false,
            skill_probe: None,
            effort_selection: true,
            cursor_starts_turn: false,
            local_only: true,
            deny_reason_as_message: true,
            steers_mid_turn: ACP_PROFILE.steering.supports_steering(),
        }
    }

    fn task_control_hints(&self) -> TaskControlHints {
        LEGACY_TASK_CONTROL_HINTS
    }

    fn linked_policy(&self) -> LinkedPolicy {
        LinkedPolicy {
            owes_turn_after_task: false,
            children_ready_to_count: false,
        }
    }

    /// agy's levels run from low to xhigh ([`thought_level`]). A ceiling below them (Codex's `none` or `minimal`)
    /// becomes low. One above them (`max`, `ultra`) is no ceiling: every level agy has is under it.
    fn child_effort(&self, effort: Option<Effort>, ceiling: Option<Effort>) -> Option<Effort> {
        match ceiling {
            Some(Effort::Disabled | Effort::Minimal) => effort_under(effort, Some(Effort::Low)),
            Some(Effort::Max | Effort::Ultra) => effort,
            ceiling => effort_under(effort, ceiling),
        }
    }

    /// Offered when the model's own list is unknown: the levels of agy's `thought_level` that every agy model takes
    /// ([`thought_level`]). Only some take xhigh.
    fn usual_efforts(&self) -> &'static [Effort] {
        &[Effort::Low, Effort::Medium, Effort::High]
    }

    fn label(&self) -> &'static str {
        self.entry().identity.name
    }

    fn log_title(&self) -> &'static str {
        self.entry().identity.name
    }

    fn fault_component(&self) -> &'static str {
        "agent_spawn.antigravity"
    }

    fn native_model(&self, id: &str) -> String {
        self.provider_model_id(id)
    }

    fn reads_model_catalog(&self) -> bool {
        true
    }

    fn uses_gateway_model_policy(&self) -> bool {
        true
    }

    fn answers_asks(&self) -> bool {
        false
    }

    /// No handoff carries an agy conversation.
    fn switches(&self) -> bool {
        false
    }

    fn syncs(&self) -> bool {
        true
    }

    fn mode_settings(&self, mode: PermissionMode, run: &RunFacts) -> ModeSettings {
        let launch = LaunchSettings::new(mode, run.sandbox, run.auto_offered);
        launch.mode_settings(mode, run.auto_offered, run.app_tools, launch)
    }

    fn no_auto_reason(&self) -> Option<&'static str> {
        None
    }

    fn offered_modes(&self) -> &'static [PermissionMode] {
        &EVERY_MODE
    }

    fn default_mode(&self) -> PermissionMode {
        PermissionMode::Auto
    }

    fn reads_plan_usage(&self) -> bool {
        true
    }

    fn reads_plan_on_demand(&self) -> bool {
        false
    }

    fn uses_plan_limits_for_launch(&self) -> bool {
        true
    }

    fn plan_reading_updates_login(&self) -> bool {
        true
    }

    fn plan_reading_matches_email(&self) -> bool {
        true
    }

    fn reports_plan_snapshots(&self) -> bool {
        false
    }

    fn offers_local_plan(&self) -> bool {
        false
    }

    fn read_plan(&self, probe: PlanProbe, depth: PlanDepth) -> Option<PlanFuture> {
        match depth {
            PlanDepth::Limits | PlanDepth::CachedOnly => Some(Box::pin(plans::antigravity(probe.program, probe.env))),
            PlanDepth::Report => Some(Box::pin(plans::antigravity_with_tier(
                probe.program,
                probe.env,
                plans::TierUpdate::Skip,
            ))),
            PlanDepth::TierOnly => None,
        }
    }

    fn plan_tier(&self, _name: &str) -> Option<&'static str> {
        Some("unknown")
    }

    fn observed_plan(&self, _observation: &Value) -> PlanSeen {
        PlanSeen::Keep
    }

    fn allows_subscription_fork(&self) -> bool {
        true
    }

    /// agy takes local servers in ACP's `session/new` and `session/load`, and saves their environment in plain text in
    /// its conversation file: each starts through the launcher, and its values stay with the app. The built-in server
    /// is told it serves agy ([`crate::mcp_servers::ANTIGRAVITY_CLIENT`]): one type per tool property for its Gemini
    /// models, and the viewer link in a page answer, which agy does not forward to the app.
    fn mcp_servers(&self, servers: &[McpServer], values: &Values) -> McpDelivery {
        use crate::mcp_servers::{ANTIGRAVITY_CLIENT, CLIENT_VAR, session_servers};
        let mut session = session_servers(servers, values);
        session.builtin_env(CLIENT_VAR, ANTIGRAVITY_CLIENT);
        McpDelivery::Session(session)
    }

    /// agy takes its servers in its session, already through the launcher ([`McpDelivery::Session`]).
    fn mcp_launcher(
        &self,
        _program: &str,
        _servers: &[McpServer],
        _values: &Values,
    ) -> Option<super::LauncherDelivery> {
        None
    }

    fn app_tools(&self) -> AppTools {
        AppTools::AcpHttp(&APP_HTTP)
    }

    fn mcp_status(&self) -> McpStatus {
        McpStatus::RUNTIME
    }

    fn instructions(&self) -> Instructions {
        Instructions::SessionTools(super::ToolNames::Bare)
    }

    fn accounts(&self) -> Option<AccountFolders> {
        None
    }

    fn creates_account_dirs(&self) -> bool {
        true
    }

    fn plan_payer(&self) -> Option<&'static str> {
        Some(self.entry().identity.plan)
    }

    fn revert_cursor(&self) -> RevertCursor {
        RevertCursor::NotOffered
    }

    fn launch_refusal(&self, via: Via, home: Option<&str>) -> Result<(), String> {
        use nexus_client::local_agents::{Login, antigravity_login};
        if via != crate::event::Via::Subscription {
            return Err("Antigravity runs on your Google AI plan only. Start the session on your plan.".into());
        }
        if antigravity_login(home) == Some(Login::ApiKey) {
            let dir = nexus_agents::Agent::Antigravity.entry().profile.dir;
            let settings = format!("~/{dir}/settings.json");
            return Err(format!(
                "Antigravity is set to use an API key: {settings} sets \"modelProvider\". Remove \"modelProvider\" from \
                 {settings}, then start the session again."
            ));
        }
        Ok(())
    }
}

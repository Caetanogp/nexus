//! Grok sessions use the shared ACP protocol on the person's Grok plan.
//! The reasoning level is Grok's `reasoning_effort` option. The session sets it as it opens, and again when it changes.

use std::borrow::Cow;
use std::time::Duration;

use nexus_agents::{AgentT, Grok};
use serde_json::{Value, json};

use super::{
    AccountFolders, AppTools, Harness, Instructions, LinkedPolicy, McpDelivery, McpStatus, ModeSettings, PlanDepth,
    PlanFuture, PlanProbe, PlanSeen, RevertCursor, RunFacts, SessionFeatures, TaskControlHints, effort_under,
};
use crate::acp::{AppDiscovery, AppHttp, Driver, ModeMapping, Profile, ProfileKind, SessionOpen, ThinkingLevels};
use crate::driver::{Protocol, Start};
use crate::event::{AgentCapabilities, Effort, PermissionMode, Via};
use crate::mcp_servers::{McpServer, Values, session_servers};

#[path = "grok_mcp.rs"]
mod mcp;

#[path = "grok_session_failure.rs"]
mod session_failure;

#[cfg(all(test, feature = "grok"))]
#[path = "grok_tests.rs"]
mod tests;

pub(crate) const AUTH: crate::acp::SubscriptionAuth = crate::acp::SubscriptionAuth {
    required: "grok.com",
    optional: &["cached_token"],
};

pub(crate) fn stdio_args() -> Vec<String> {
    vec!["agent".into(), "--no-leader".into(), "stdio".into()]
}

static APP_HTTP: AppHttp = AppHttp {
    prepare: Some(|_, spawn| {
        Box::pin(async {
            let mut probe = super::acp_http::probe_spawn(spawn);
            nexus_local_agents::grok::subscription_env(&mut probe.env);
            super::acp_http::check_http(&probe)
                .await
                .ok_or_else(|| crate::acp::app_http_unchecked("Grok"))
        })
    }),
    tool_access: |_| crate::orchestra::AppToolAccess::Full,
    shell: "run_terminal_command",
    shell_aliases: &["run_terminal_cmd"],
    supports: crate::acp::requires_http_advertisement,
    shell_disabled_at_launch: false,
    discovery_notification: Some(app_discovery),
};

fn app_discovery(method: &str, params: &Value) -> Option<AppDiscovery> {
    if method != "_x.ai/mcp/server_status" || params["name"] != crate::orchestra::SERVER {
        return None;
    }
    match params["status"].as_str() {
        Some("ready") => Some(AppDiscovery::Ready),
        Some("unavailable") => Some(AppDiscovery::Unavailable),
        _ => None,
    }
}

pub(crate) const ACP_PROFILE: Profile = Profile {
    steering: crate::acp::Steering::None,
    name: Cow::Borrowed("Grok"),
    sign_in: None,
    subscription_auth: Some(AUTH),
    sign_in_help: Cow::Borrowed("Run `grok login` in a terminal"),
    gateway_provider: None,
    app_http: Some(&APP_HTTP),
    kind: ProfileKind::BuiltIn {
        #[cfg(feature = "grok")]
        plan_usage: Some(crate::plans::grok::from_acp),
        meta: |mode, open, servers, memory| {
            let tools = servers.session_tools;
            let mut meta = json!({"yoloMode": false});
            // Grok 1.0.100 keeps the session/new rules in its system prompt and reuses them on session/load.
            if let SessionOpen::New = open {
                let mut text = crate::driver::session_tool_instructions_for(super::ToolNames::ServerQualified, tools);
                if tools.is_some_and(|tools| tools.terminal) {
                    use std::fmt::Write;
                    let server = crate::orchestra::SERVER;
                    let _ = write!(text, "\n\nPrefer `{server}__terminal_run` for terminal commands.");
                }
                crate::startup_memory::append(&mut text, memory);
                meta["rules"] = json!(mcp::instructions(text));
            }
            if let Some((key, enabled)) = auto_setting(mode) {
                meta[key] = json!(enabled);
            }
            meta
        },
    },
    modes: Some(ModeMapping {
        native: mode_id,
        observed: |id| match id {
            Some("ask" | "default") => Some(PermissionMode::Default),
            Some("plan") => Some(PermissionMode::Plan),
            _ => None,
        },
        requested: |mode, _| mode_id(mode),
        at_start: mode_requires_restart,
        opening_notice: |mode| {
            (mode == PermissionMode::Auto).then_some({
                "Grok's Auto-review decides which commands run without asking. If Auto-review is off, Grok asks first. \
                 To enable it, set `enabled = true` under `[auto_mode]` in `~/.grok/config.toml`."
            })
        },
        confirm_opening: true,
        accepts_unreported_opening: true,
    }),
    auto: None,
    reports_auto_offered: false,
    levels: Some(ThinkingLevels {
        option: "reasoning_effort",
        value: nexus_local_agents::grok::reasoning_effort,
        unsupported: Cow::Borrowed("Grok thinks at low, medium, high or extra high, as its model lists them."),
    }),
    tool_presentation: None,
    mcp_tool_name: Some(mcp::tool_name),
    mcp_tool_output: Some(|raw, _| mcp::tool_output(raw)),
    tool_session_failure: Some(session_failure::notice),
    wait_for_tool_kind: true,
    mcp_result_wrapper: None,
    own_turn_quiet: Duration::from_secs(30),
};

/// Auto uses Grok's base `ask` mode. Confirming `ask` leaves the opening Auto-review setting in effect.
fn mode_id(mode: PermissionMode) -> Option<&'static str> {
    match mode {
        PermissionMode::Default | PermissionMode::Auto => Some("ask"),
        PermissionMode::Plan => Some("plan"),
        _ => None,
    }
}

/// Grok reads this flag when it opens a session. Changing the base mode cannot turn Auto-review on or off.
fn auto_setting(mode: PermissionMode) -> Option<(&'static str, bool)> {
    mode_id(mode).map(|_| ("autoMode", mode == PermissionMode::Auto))
}

fn mode_requires_restart(started: PermissionMode, mode: PermissionMode) -> bool {
    (started == PermissionMode::Auto) != (mode == PermissionMode::Auto)
}

impl Harness for Grok {
    fn args(&self, _start: &Start, _run: &RunFacts) -> Vec<String> {
        stdio_args()
    }

    fn protocol(&self, start: &Start) -> Box<dyn Protocol> {
        Box::new(Driver::new(start, ACP_PROFILE))
    }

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
            compact_instructions_refusal: Some("Grok does not offer compaction in Nexus."),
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
        TaskControlHints {
            update_to_stop: "Grok does not offer task stop in Nexus.",
            cannot_background: "Grok does not offer background controls in Nexus.",
        }
    }

    fn linked_policy(&self) -> LinkedPolicy {
        LinkedPolicy {
            owes_turn_after_task: false,
            children_ready_to_count: false,
        }
    }

    /// Grok's levels run from low to xhigh ([`nexus_local_agents::grok::reasoning_effort`]). A ceiling below them
    /// (`none` or `minimal`) becomes low. One above them (`max` or `ultra`) is no ceiling: every level Grok has is
    /// under it, so the child's own level stays, and a child on the model's default stays on the default.
    fn child_effort(&self, effort: Option<Effort>, ceiling: Option<Effort>) -> Option<Effort> {
        match ceiling {
            Some(Effort::Disabled | Effort::Minimal) => effort_under(effort, Some(Effort::Low)),
            Some(Effort::Max | Effort::Ultra) => effort,
            ceiling => effort_under(effort, ceiling),
        }
    }

    /// Offered when the model's own list is unknown: low, medium and high, the levels every listed Grok model takes.
    /// Only some models take xhigh.
    fn usual_efforts(&self) -> &'static [Effort] {
        &[Effort::Low, Effort::Medium, Effort::High]
    }

    fn label(&self) -> &'static str {
        self.entry().identity.name
    }

    fn log_title(&self) -> &'static str {
        self.label()
    }

    fn fault_component(&self) -> &'static str {
        "agent_spawn.grok"
    }

    fn native_model(&self, id: &str) -> String {
        id.to_owned()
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

    fn switches(&self) -> bool {
        false
    }

    fn syncs(&self) -> bool {
        true
    }

    fn mode_settings(&self, mode: PermissionMode, run: &RunFacts) -> ModeSettings {
        let Some(id) = mode_id(mode) else {
            return ModeSettings(Vec::new());
        };
        let mut settings = vec![("modeId", id.to_owned()), ("yoloMode", "false".into())];
        settings.extend(auto_setting(mode).map(|(key, value)| (key, value.to_string())));
        if let Some(tools) = run.app_tools {
            let permission = if mode == PermissionMode::Auto {
                "Grok Auto-review"
            } else {
                "ask"
            };
            settings.push(("nexus_app", permission.into()));
            if tools.terminal {
                let commands = match mode {
                    PermissionMode::Plan => "blocked",
                    PermissionMode::Auto => "Grok Auto-review",
                    _ => "Grok and the Terminal tab ask",
                };
                settings.push(("Terminal commands", commands.into()));
            }
        }
        ModeSettings(settings)
    }

    fn no_auto_reason(&self) -> Option<&'static str> {
        None
    }

    fn offered_modes(&self) -> &'static [PermissionMode] {
        &[PermissionMode::Default, PermissionMode::Plan, PermissionMode::Auto]
    }

    fn default_mode(&self) -> PermissionMode {
        PermissionMode::Default
    }

    fn mode_change_requires_restart(&self, started: PermissionMode, next: PermissionMode) -> bool {
        mode_requires_restart(started, next)
    }

    fn reads_plan_usage(&self) -> bool {
        cfg!(feature = "grok")
    }

    fn reads_plan_on_demand(&self) -> bool {
        true
    }

    fn uses_plan_limits_for_launch(&self) -> bool {
        false
    }

    fn plan_reading_updates_login(&self) -> bool {
        false
    }

    fn plan_reading_matches_email(&self) -> bool {
        false
    }

    fn reports_plan_snapshots(&self) -> bool {
        true
    }

    fn offers_local_plan(&self) -> bool {
        true
    }

    fn read_plan(&self, probe: PlanProbe, depth: PlanDepth) -> Option<PlanFuture> {
        #[cfg(feature = "grok")]
        match depth {
            PlanDepth::Limits => Some(Box::pin(crate::plans::grok::read_live(
                probe,
                crate::plans::TierUpdate::Remember,
            ))),
            PlanDepth::Report => Some(Box::pin(crate::plans::grok::read_live(
                probe,
                crate::plans::TierUpdate::Skip,
            ))),
            PlanDepth::CachedOnly => Some(Box::pin(crate::plans::grok::read(probe.env))),
            PlanDepth::TierOnly => None,
        }
        #[cfg(not(feature = "grok"))]
        {
            let _ = (probe, depth);
            None
        }
    }

    fn plan_tier(&self, name: &str) -> Option<&'static str> {
        Some(match name {
            "free" => "free",
            "supergrok" => "supergrok",
            _ => "unknown",
        })
    }

    fn observed_plan(&self, _observation: &Value) -> PlanSeen {
        PlanSeen::Keep
    }

    fn allows_subscription_fork(&self) -> bool {
        false
    }

    fn mcp_servers(&self, servers: &[McpServer], values: &Values) -> McpDelivery {
        McpDelivery::Session(session_servers(servers, values))
    }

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
        Instructions::SessionTools(super::ToolNames::ServerQualified)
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

    fn launch_refusal(&self, via: Via, _home: Option<&str>) -> Result<(), String> {
        match via {
            Via::Nexus => Err(self.entry().route_unsupported()),
            Via::Subscription => Ok(()),
        }
    }
}

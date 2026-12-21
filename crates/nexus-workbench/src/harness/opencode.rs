//! OpenCode sessions use the shared ACP protocol with OpenCode's provider configuration.
//!
//! The picker's controls map to what OpenCode's ACP server offers. The model is its `model` option. The reasoning level
//! is its `effort` option, whose levels are the picked model's variants. Plan only uses its `plan` agent.
//! OpenCode reads permission rules at start. The plan agent applies its own MCP rules when selected.

use std::borrow::Cow;
#[cfg(feature = "opencode")]
use std::collections::HashMap;
use std::time::Duration;

use nexus_agents::{AgentT, Opencode};
#[cfg(feature = "opencode")]
use serde_json::Map;
use serde_json::{Value, json};

use super::{
    AccountFolders, AppTools, Harness, Instructions, LinkedPolicy, McpDelivery, McpStatus, ModeSettings, PlanDepth,
    PlanFuture, PlanProbe, PlanSeen, RevertCursor, RunFacts, SessionFeatures, TaskControlHints, effort_under,
};
use crate::acp::{Driver, ModeMapping, Profile, ProfileKind, ThinkingLevels};
use crate::driver::{Protocol, Start};
use crate::event::{AgentCapabilities, Effort, PermissionMode, Via};
#[cfg(feature = "opencode")]
use crate::mcp_servers::SessionMcp;
use crate::mcp_servers::{InheritedEnv, McpServer, Values, session_servers};

use super::opencode_mcp;

/// The variable OpenCode reads extra config from, over the person's own files.
pub(super) const CONFIG_VAR: &str = "OPENCODE_CONFIG_CONTENT";

pub(crate) const CHILD_READS_NOTICE: &str = "Reports and waits in this OpenCode subsession follow its permission mode. To run them without asking, turn on Allow OpenCode to run read-only Nexus MCP tools without asking in Settings > Agents > OpenCode. Send a message between turns to apply the change.";

const MODES: [PermissionMode; 4] = [
    PermissionMode::Default,
    PermissionMode::AcceptEdits,
    PermissionMode::BypassPermissions,
    PermissionMode::Plan,
];

static APP_HTTP: crate::acp::AppHttp = crate::acp::AppHttp {
    prepare: Some(super::opencode_launch::check),
    tool_access: |_| crate::orchestra::AppToolAccess::Full,
    shell: "Bash",
    shell_aliases: &[],
    supports: crate::acp::requires_http_advertisement,
    shell_disabled_at_launch: true,
    discovery_notification: None,
};

pub(crate) const ACP_PROFILE: Profile = Profile {
    steering: crate::acp::Steering::Extension,
    name: Cow::Borrowed("OpenCode"),
    sign_in: None,
    subscription_auth: None,
    sign_in_help: Cow::Borrowed("Configure a provider with `opencode auth login` in a terminal"),
    gateway_provider: Some("nexus"),
    app_http: Some(&APP_HTTP),
    kind: ProfileKind::BuiltIn {
        #[cfg(feature = "grok")]
        plan_usage: None,
        meta: |_, _, _, _| json!({}),
    },
    modes: Some(ModeMapping {
        native: agent_of,
        observed: |id| match id {
            Some("build") => Some(PermissionMode::Default),
            Some("plan") => Some(PermissionMode::Plan),
            _ => None,
        },
        requested: |mode, _| agent_of(mode),
        confirm_opening: false,
        accepts_unreported_opening: false,
        at_start: mode_requires_restart,
        opening_notice: |_| None,
    }),
    auto: None,
    reports_auto_offered: false,
    levels: Some(ThinkingLevels {
        option: "effort",
        value: |effort| match effort {
            Effort::Ultra => None,
            effort => Some(effort.as_str()),
        },
        unsupported: Cow::Borrowed("OpenCode takes only the reasoning levels its model lists."),
    }),
    tool_presentation: None,
    mcp_tool_name: Some(opencode_mcp::tool_name),
    mcp_tool_output: Some(opencode_mcp::tool_output),
    tool_session_failure: None,
    wait_for_tool_kind: false,
    mcp_result_wrapper: Some("execute"),
    own_turn_quiet: Duration::from_secs(30),
};

/// The OpenCode agent a mode runs: its read-only `plan` agent for Plan only, else its default `build` agent.
fn agent_of(mode: PermissionMode) -> Option<&'static str> {
    match mode {
        PermissionMode::Plan => Some("plan"),
        PermissionMode::Default | PermissionMode::AcceptEdits | PermissionMode::BypassPermissions => Some("build"),
        PermissionMode::Auto => None,
    }
}

fn rules(mode: PermissionMode) -> [(&'static str, &'static str); 4] {
    let (edit, rest) = match mode {
        PermissionMode::Default | PermissionMode::Plan | PermissionMode::Auto => ("ask", "ask"),
        PermissionMode::AcceptEdits => ("allow", "ask"),
        PermissionMode::BypassPermissions => ("allow", "allow"),
    };
    [
        ("edit", edit),
        ("bash", rest),
        ("webfetch", rest),
        ("external_directory", rest),
    ]
}

/// Subagents use the global rules from launch, even when the plan agent has stricter rules.
fn mode_requires_restart(started: PermissionMode, mode: PermissionMode) -> bool {
    rules(started) != rules(mode)
}

pub(super) fn mcp_effect(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Default | PermissionMode::AcceptEdits | PermissionMode::Auto => "ask",
        PermissionMode::Plan => "deny",
        PermissionMode::BypassPermissions => "allow",
    }
}

#[cfg(feature = "opencode")]
fn mode_config(mode: PermissionMode, mcp: &SessionMcp, allow_reads: bool) -> Map<String, Value> {
    let mut permission: Map<String, Value> = rules(mode)
        .into_iter()
        .map(|(tool, effect)| (tool.to_owned(), Value::String(effect.to_owned())))
        .collect();
    let toolsets_permission = |mode| {
        let mut rules = opencode_mcp::permissions(mcp, mode, allow_reads);
        if mcp.app_servers.session_tools.is_some_and(|tools| tools.terminal) {
            rules.insert("bash".into(), json!("deny"));
        }
        rules
    };
    permission.extend(toolsets_permission(mode));
    // A session opened in Plan only can switch live to Ask first.
    let build_mode = if mode == PermissionMode::Plan {
        PermissionMode::Default
    } else {
        mode
    };
    let agents = json!({
        "plan": {"permission": toolsets_permission(PermissionMode::Plan)},
        "build": {"permission": toolsets_permission(build_mode)},
    });
    let mut config = Map::new();
    config.insert("permission".into(), Value::Object(permission));
    config.insert("agent".into(), agents);
    if let Some(agent) = agent_of(mode) {
        config.insert("default_agent".into(), Value::String(agent.into()));
    }
    config
}

/// Puts `mode`'s config into the launch's `OPENCODE_CONFIG_CONTENT`, keeping what the launch already put there (Gateway's
/// provider). A narrower rule in the person's or project's config can override a wildcard here if their config lists
/// the same wildcard first, for example `db_*` followed by `db_query`.
#[cfg(feature = "opencode")]
pub fn with_mode(env: &mut HashMap<String, String>, mode: PermissionMode, mcp: &SessionMcp, allow_reads: bool) {
    edit_config(env, |config| config.extend(mode_config(mode, mcp, allow_reads)));
}

/// The workbench's guidance for this run's tools ([`crate::driver::session_tool_instructions_for`]). OpenCode reads it
/// from a file that its config's `instructions` names ([`with_instructions`]).
#[cfg(feature = "opencode")]
pub(crate) fn instructions_text(mcp: &SessionMcp) -> String {
    crate::driver::session_tool_instructions_for(super::ToolNames::Bare, mcp.app_servers.session_tools)
}

/// Adds `file` to the `instructions` list in the launch's `OPENCODE_CONFIG_CONTENT`. OpenCode joins the lists of all
/// its config files, so the person's and the project's instruction files stay.
#[cfg(feature = "opencode")]
pub fn with_instructions(env: &mut HashMap<String, String>, file: &std::path::Path) {
    let file = Value::String(file.to_string_lossy().into_owned());
    edit_config(env, |config| {
        let list = config.entry("instructions").or_insert_with(|| json!([]));
        if !list.is_array() {
            *list = json!([]);
        }
        let list = list.as_array_mut().expect("an array");
        if !list.contains(&file) {
            list.push(file);
        }
    });
}

#[cfg(feature = "opencode")]
fn edit_config(env: &mut HashMap<String, String>, edit: impl FnOnce(&mut Map<String, Value>)) {
    let mut config = env
        .get(CONFIG_VAR)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    edit(&mut config);
    env.insert(CONFIG_VAR.into(), Value::Object(config).to_string());
}

impl Harness for Opencode {
    fn args(&self, _start: &Start, _run: &RunFacts) -> Vec<String> {
        vec!["acp".into()]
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
            compact_instructions_refusal: Some("OpenCode does not offer compaction in Nexus."),
            live_rename: false,
            reads_account: false,
            skill_probe: None,
            effort_selection: true,
            cursor_starts_turn: false,
            local_only: false,
            deny_reason_as_message: false,
            steers_mid_turn: ACP_PROFILE.steering.supports_steering(),
        }
    }

    fn task_control_hints(&self) -> TaskControlHints {
        TaskControlHints {
            update_to_stop: "OpenCode does not offer task stop in Nexus.",
            cannot_background: "OpenCode does not offer background controls in Nexus.",
        }
    }

    fn linked_policy(&self) -> LinkedPolicy {
        LinkedPolicy {
            owes_turn_after_task: false,
            children_ready_to_count: false,
        }
    }

    fn child_effort(&self, effort: Option<Effort>, ceiling: Option<Effort>) -> Option<Effort> {
        effort_under(effort, ceiling)
    }

    /// None: each model lists its own levels, which the picker reads from the model list.
    fn usual_efforts(&self) -> &'static [Effort] {
        &[]
    }

    fn label(&self) -> &'static str {
        self.entry().identity.name
    }

    fn log_title(&self) -> &'static str {
        self.label()
    }

    fn fault_component(&self) -> &'static str {
        "agent_spawn.opencode"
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
        let terminal = run.app_tools.is_some_and(|tools| tools.terminal);
        let mut settings: Vec<(&'static str, String)> = rules(mode)
            .into_iter()
            .map(|(tool, effect)| {
                (
                    tool,
                    if tool == "bash" && terminal { "deny" } else { effect }.to_owned(),
                )
            })
            .collect();
        let mcp = mcp_effect(mode);
        settings.push(("MCP tools", mcp.into()));
        let reads = if run.opencode_mcp_reads == Some(true) {
            "allow"
        } else {
            mcp
        };
        if run.opencode_mcp_reads.is_some() {
            settings.push(("Built-in read-only MCP tools", reads.into()));
        }
        #[cfg(feature = "opencode")]
        if let Some(tools) = run.app_tools {
            settings.push(("nexus_app read and result tools", reads.into()));
            let allowed: Vec<_> = if reads == "allow" {
                opencode_mcp::app_allows(tools, PermissionMode::Plan, true).collect()
            } else {
                Vec::new()
            };
            if !allowed.is_empty() {
                settings.push(("nexus_app tools allowed unasked", allowed.join(", ")));
            }
            if tools.terminal {
                let commands = match mode {
                    PermissionMode::Plan => "blocked",
                    mode if mode.allows_unasked() => "run directly",
                    _ => "the Terminal tab asks",
                };
                settings.push(("Terminal commands", commands.into()));
            }
        }
        if let Some(agent) = agent_of(mode) {
            settings.push(("default_agent", agent.to_owned()));
        }
        ModeSettings(settings)
    }

    fn no_auto_reason(&self) -> Option<&'static str> {
        Some("OpenCode has no Auto mode: it has no reviewer that decides which actions run.")
    }

    fn offered_modes(&self) -> &'static [PermissionMode] {
        &MODES
    }

    fn mode_change_requires_restart(&self, current: PermissionMode, next: PermissionMode) -> bool {
        mode_requires_restart(current, next)
    }

    fn default_mode(&self) -> PermissionMode {
        PermissionMode::Default
    }

    fn reads_plan_usage(&self) -> bool {
        false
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

    fn read_plan(&self, _probe: PlanProbe, _depth: PlanDepth) -> Option<PlanFuture> {
        None
    }

    fn plan_tier(&self, _name: &str) -> Option<&'static str> {
        None
    }

    fn observed_plan(&self, _observation: &Value) -> PlanSeen {
        PlanSeen::Keep
    }

    fn allows_subscription_fork(&self) -> bool {
        false
    }

    fn mcp_servers(&self, servers: &[McpServer], values: &Values) -> McpDelivery {
        let mut session = session_servers(servers, values);
        session.strip_inherited_fence = true;
        // Code Mode and permission rules must use the same server namespace.
        let conflicts = |name: &str| opencode_mcp::app_server_name(name);
        session.remote.retain(|name| {
            if conflicts(name) {
                session.invalid_names.push(name.clone());
                false
            } else {
                true
            }
        });
        session.launchable.retain(|name, server| {
            if !name.is_ascii() || conflicts(name) {
                session.invalid_names.push(name.clone());
                return false;
            }
            server.inherited = InheritedEnv::NoCredentialsOrFence;
            true
        });
        McpDelivery::Session(session)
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
        Instructions::SessionFile(super::ToolNames::Bare)
    }

    fn accounts(&self) -> Option<AccountFolders> {
        None
    }

    fn creates_account_dirs(&self) -> bool {
        true
    }

    fn plan_payer(&self) -> Option<&'static str> {
        None
    }

    fn revert_cursor(&self) -> RevertCursor {
        RevertCursor::NotOffered
    }

    fn launch_refusal(&self, _via: Via, _home: Option<&str>) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "opencode_tests.rs"]
mod tests;

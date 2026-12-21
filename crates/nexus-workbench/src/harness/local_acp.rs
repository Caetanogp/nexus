use serde_json::Value;

use super::{
    AccountFolders, AppTools, Harness, Instructions, LinkedPolicy, McpDelivery, McpStatus, ModeSettings, PlanDepth,
    PlanFuture, PlanProbe, PlanSeen, RevertCursor, RunFacts, SessionFeatures, TaskControlHints,
};
use crate::driver::{Out, Protocol, Say, Start};
use crate::event::{AgentCapabilities, Effort, PermissionMode, Via};
use crate::local_acp::{Acp, LOCAL_ONLY, UNAVAILABLE};
use crate::mcp_servers::{McpServer, Values};

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) static APP_HTTP: crate::acp::AppHttp = crate::acp::AppHttp {
    prepare: None,
    tool_access: |_| crate::orchestra::AppToolAccess::MemoryOnly,
    shell: "",
    shell_aliases: &[],
    supports: crate::acp::requires_http_advertisement,
    shell_disabled_at_launch: false,
    discovery_notification: None,
};

impl Harness for Acp {
    fn args(&self, _start: &Start, _run: &RunFacts) -> Vec<String> {
        Vec::new()
    }

    fn protocol(&self, _start: &Start) -> Box<dyn Protocol> {
        Box::new(Unavailable)
    }

    fn capabilities(&self, _version: Option<&str>) -> Option<AgentCapabilities> {
        None
    }

    fn live_capabilities(&self, _version: Option<&str>, commands: Option<&[String]>) -> AgentCapabilities {
        AgentCapabilities {
            commands: commands.map(<[_]>::to_vec),
            ..AgentCapabilities::default()
        }
    }

    fn session_features(&self) -> SessionFeatures {
        SessionFeatures {
            native_commands: Some(super::NativeCommands { compact: None }),
            compact_instructions_refusal: None,
            live_rename: false,
            reads_account: false,
            skill_probe: None,
            effort_selection: false,
            cursor_starts_turn: false,
            local_only: true,
            deny_reason_as_message: false,
            steers_mid_turn: false,
        }
    }

    fn task_control_hints(&self) -> TaskControlHints {
        TaskControlHints {
            update_to_stop: "This agent does not offer task controls.",
            cannot_background: "This agent does not offer background tasks.",
        }
    }

    fn linked_policy(&self) -> LinkedPolicy {
        LinkedPolicy {
            owes_turn_after_task: false,
            children_ready_to_count: false,
        }
    }

    fn child_effort(&self, _effort: Option<Effort>, _ceiling: Option<Effort>) -> Option<Effort> {
        None
    }

    fn usual_efforts(&self) -> &'static [Effort] {
        &[]
    }

    fn label(&self) -> &'static str {
        "Custom ACP"
    }

    fn log_title(&self) -> &'static str {
        "Custom ACP session"
    }

    fn fault_component(&self) -> &'static str {
        "agent_spawn.acp"
    }

    fn native_model(&self, id: &str) -> String {
        id.to_string()
    }

    fn reads_model_catalog(&self) -> bool {
        false
    }

    fn uses_gateway_model_policy(&self) -> bool {
        false
    }

    fn answers_asks(&self) -> bool {
        false
    }

    fn switches(&self) -> bool {
        false
    }

    fn syncs(&self) -> bool {
        false
    }

    fn mode_settings(&self, _mode: PermissionMode, _run: &RunFacts) -> ModeSettings {
        ModeSettings(Vec::new())
    }

    fn no_auto_reason(&self) -> Option<&'static str> {
        Some("This agent manages its own permissions.")
    }

    fn offered_modes(&self) -> &'static [PermissionMode] {
        &[]
    }

    fn mode_change_requires_restart(&self, _started: PermissionMode, _next: PermissionMode) -> bool {
        false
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
        false
    }

    fn plan_reading_updates_login(&self) -> bool {
        false
    }

    fn plan_reading_matches_email(&self) -> bool {
        false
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

    fn mcp_servers(&self, _servers: &[McpServer], _values: &Values) -> McpDelivery {
        McpDelivery::NotOffered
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
        AppTools::NotOffered
    }

    fn mcp_status(&self) -> McpStatus {
        McpStatus {
            page_key: "data",
            status_keys: &[],
            reauthentication_failure: None,
        }
    }

    fn instructions(&self) -> Instructions {
        Instructions::OwnPrompt
    }

    fn accounts(&self) -> Option<AccountFolders> {
        None
    }

    fn creates_account_dirs(&self) -> bool {
        false
    }

    fn plan_payer(&self) -> Option<&'static str> {
        None
    }

    fn revert_cursor(&self) -> RevertCursor {
        RevertCursor::NotOffered
    }

    fn launch_refusal(&self, _via: Via, _home: Option<&str>) -> Result<(), String> {
        Err(LOCAL_ONLY.into())
    }
}

struct Unavailable;

impl Protocol for Unavailable {
    fn open(&mut self) -> Vec<Out> {
        vec![Out::Result {
            total_cost_usd: None,
            duration_ms: 0,
            error: Some(UNAVAILABLE.into()),
            interrupted: false,
            context_window: None,
        }]
    }

    fn say_with_seq(&mut self, _say: Say, _seq: Option<i64>) -> Vec<Out> {
        Vec::new()
    }

    fn read(&mut self, _line: &str) -> Vec<Out> {
        Vec::new()
    }
}

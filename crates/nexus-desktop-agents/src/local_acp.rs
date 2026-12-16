use nexus_desktop_core::settings::Settings;

use super::Mode;
use super::{AgentUi, ServerSetup};
use nexus_workbench::local_acp::Acp;

impl AgentUi for Acp {
    fn brand_slug(&self) -> &'static str {
        "acp"
    }

    fn settings_anchor(&self) -> &'static str {
        "agent-local-acp"
    }

    fn plan_usage_section_title(&self) -> Option<&'static str> {
        None
    }

    fn plan_usage_starts_open(&self) -> bool {
        false
    }

    fn plan_sign_in_note(&self) -> Option<&'static str> {
        None
    }

    fn plan_usage_details(
        &self,
        _plan: &nexus_workbench::plans::PlanUsage,
        _now: i64,
    ) -> Option<super::PlanUsageDetails> {
        None
    }

    fn short_name(&self) -> &'static str {
        "Custom ACP"
    }

    fn interrupt_title(&self) -> &'static str {
        "Stop this turn (Esc)."
    }

    fn plan_usage_help(&self) -> Option<&'static str> {
        None
    }

    fn sign_in_hint(&self) -> &'static str {
        "Sign in through the agent outside Nexus."
    }

    fn hint_in_terminal(&self) -> bool {
        false
    }

    fn plan_name(&self, _plan: Option<&str>) -> String {
        "Unavailable".into()
    }

    fn chosen_account(&self, _settings: &Settings) -> Option<String> {
        None
    }

    fn choose_account(&self, _settings: &mut Settings, _account: Option<String>) -> Result<(), String> {
        Err("Custom ACP agents manage their own accounts.".into())
    }

    fn switches_accounts(&self, _settings: &Settings) -> bool {
        false
    }

    fn set_switches_accounts(&self, _settings: &mut Settings, _on: bool) {}

    fn sign_out_args(&self) -> Option<&'static [&'static str]> {
        None
    }

    fn banks_resets(&self) -> bool {
        false
    }

    fn login_args(&self, _email: Option<&str>, _mode: Mode) -> Result<Vec<String>, String> {
        Err(self.sign_in_hint().into())
    }

    fn device_code(&self) -> bool {
        false
    }

    fn pastes_code(&self) -> bool {
        false
    }

    fn plan_needs_tier(&self) -> bool {
        false
    }

    fn extra_account_starts(&self) -> bool {
        false
    }

    fn windows_plan_note(&self) -> Option<&'static str> {
        None
    }

    fn signs_in_itself(&self, _api_key: bool, name: &str, _plan: &str) -> Option<(String, String)> {
        Some((format!("{name} manages its own sign-in."), self.sign_in_hint().into()))
    }

    fn server_setup(&self, _ssh: &str) -> Option<ServerSetup> {
        None
    }
}

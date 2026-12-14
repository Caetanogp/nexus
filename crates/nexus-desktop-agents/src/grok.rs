use nexus_desktop_core::settings::Settings;

use super::Mode;
use super::{AgentUi, ServerSetup};

mod usage;

/// Grok's `grok`: it runs on this computer only, with its own sign-in.
pub(super) struct Grok;

impl AgentUi for Grok {
    fn brand_slug(&self) -> &'static str {
        "grok"
    }

    fn settings_anchor(&self) -> &'static str {
        "agent-grok"
    }

    fn plan_usage_section_title(&self) -> Option<&'static str> {
        Some("Grok plan usage")
    }

    fn plan_usage_starts_open(&self) -> bool {
        true
    }

    fn plan_sign_in_note(&self) -> Option<&'static str> {
        Some(self.sign_in_hint())
    }

    fn plan_usage_details(
        &self,
        plan: &nexus_workbench::plans::PlanUsage,
        now: i64,
    ) -> Option<super::PlanUsageDetails> {
        usage::details(self, plan, now)
    }

    fn short_name(&self) -> &'static str {
        "Grok"
    }

    fn interrupt_title(&self) -> &'static str {
        "Stop this turn (Esc). The sub-agents it started may stop too."
    }

    /// Where to check usage when the log has no supported limit.
    fn plan_usage_help(&self) -> Option<&'static str> {
        Some("Run `grok` in a terminal, then type `/usage` to see it.")
    }

    fn sign_in_hint(&self) -> &'static str {
        "Run `grok login` in your terminal."
    }

    fn hint_in_terminal(&self) -> bool {
        true
    }

    fn plan_name(&self, plan: Option<&str>) -> String {
        plan.map_or_else(|| "Grok".into(), String::from)
    }

    fn chosen_account(&self, _settings: &Settings) -> Option<String> {
        None
    }

    fn choose_account(&self, _settings: &mut Settings, _account: Option<String>) -> Result<(), String> {
        Err("Grok uses its own sign-in.".into())
    }

    /// It has no extra accounts; the setting it reads is the shared one.
    fn switches_accounts(&self, settings: &Settings) -> bool {
        settings.rotate_accounts.unwrap_or(true)
    }

    fn set_switches_accounts(&self, settings: &mut Settings, on: bool) {
        settings.rotate_accounts = Some(on);
    }

    fn sign_out_args(&self) -> Option<&'static [&'static str]> {
        None
    }

    fn banks_resets(&self) -> bool {
        false
    }

    fn login_args(&self, _email: Option<&str>, _mode: Mode) -> Result<Vec<String>, String> {
        Err("Run `grok login` in your terminal.".into())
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

    fn signs_in_itself(&self, _api_key: bool, _name: &str, _plan: &str) -> Option<(String, String)> {
        Some((
            "Sign in to Grok".into(),
            "Run `grok login` in your terminal, then start a session.".into(),
        ))
    }

    fn server_setup(&self, _ssh: &str) -> Option<ServerSetup> {
        None
    }
}

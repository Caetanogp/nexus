//! The gauge's rules, with no view (design page "Who pays lives in the gauge"): which payer it shows, when Who pays is
//! a fact, and what a model that needs a payer does to the choices. `gauge.rs` and `new_code/who_pays.rs` call them.

use nexus_desktop_ui::gauge_popover::Payer as GaugePayer;
use nexus_workbench::event::SessionAgent;

use super::new_code::{LocalProviderChoice, plan_only};
use crate::code_run::Payer;

/// The one payer an agent can ever use (rule M9): Who pays is then a fact with its reason, not a select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnlyPayer {
    /// An agent with no Gateway route (Antigravity, Grok) runs on its plan only.
    Plan,
    /// Nexus's own agent has no plan: Auto and the budget are the same payer.
    Budget,
    /// An ACP profile's own sign-in pays.
    Profile,
}

/// The one payer `agent` can use, if it has only one.
pub(super) fn only_payer(agent: SessionAgent) -> Option<OnlyPayer> {
    match agent {
        SessionAgent::Acp => Some(OnlyPayer::Profile),
        SessionAgent::Nexus => Some(OnlyPayer::Budget),
        agent if plan_only(agent) => Some(OnlyPayer::Plan),
        _ => None,
    }
}

/// The gauge's payer for what pays now: `payer` as Gateway or the form resolves it, the local `provider` picked (this
/// computer), and how many of the plan's logins the person can start on.
pub(super) fn gauge_payer(
    payer: Payer,
    provider: Option<&LocalProviderChoice>,
    local: bool,
    logins: usize,
) -> GaugePayer {
    match payer {
        Payer::Plan => GaugePayer::Plan { logins },
        Payer::Key if provider.is_some_and(|provider| provider.server_models.is_some()) => GaugePayer::Server,
        Payer::Key if provider.is_some() => GaugePayer::Key,
        // Through Gateway, a key or credits count toward the organization's budget.
        Payer::Key | Payer::Credits => GaugePayer::Budget,
        // Nothing can pay yet: on this computer a provider is missing, on Gateway the budget's key.
        Payer::None if local => GaugePayer::Key,
        Payer::None => GaugePayer::Budget,
        Payer::Checking => GaugePayer::Checking,
    }
}

/// The note line after a model pick moved who pays (rule M3): it changes what the person pays, so it says so once.
pub(super) fn forced_note(payer: &str, model: &str) -> String {
    format!("Now paid by {payer}: {model} runs on it.")
}

/// The line under Who pays while the picked model needs `payer`, and in that model's detail.
pub(super) fn forced_reason(payer: &str, model: &str) -> String {
    format!("{model} runs on {payer} only.")
}

#[cfg(test)]
#[path = "gauge_look_tests.rs"]
mod tests;

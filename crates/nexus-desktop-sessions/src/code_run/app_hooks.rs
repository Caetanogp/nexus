//! What the session runner asks of the app's windows and pages, as plain functions `main.rs` sets at start: an agent's
//! window command (`windows/agent.rs`) and every login's plan limits (`pages/subscriptions.rs`). The runner calls these,
//! never the windows or the pages, so it does not depend on them.
//!
//! Unset (the unit tests), a window command answers `ui_unavailable`, as with no window open, and the plans are none.

use std::sync::OnceLock;

use nexus_workbench::app_actions::{WindowCall, window};
use nexus_workbench::linked::OrchError;
use nexus_workbench::plans::PlanUsage;
use serde_json::Value;

/// Runs an agent's window command in a window and waits for its answer. Never on the GPUI thread.
pub type RunWindow = fn(WindowCall) -> Result<Value, OrchError>;
/// Every login's plan limits, once all have answered. Blocks: call it off the GPUI thread.
pub use nexus_workbench::usage::PlanReader as ReadPlans;

struct Hooks {
    run_window: RunWindow,
    read_plans: ReadPlans,
    read_usage_report_plans: ReadPlans,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

/// Sets the hooks once at start. A later call keeps the first ones.
pub fn install(run_window: RunWindow, read_plans: ReadPlans, read_usage_report_plans: ReadPlans) {
    if HOOKS
        .set(Hooks {
            run_window,
            read_plans,
            read_usage_report_plans,
        })
        .is_err()
    {
        log::warn!("the session runner's app hooks were already set");
    }
}

/// [`RunWindow`], or `ui_unavailable` before the app set it.
pub fn run_window(call: WindowCall) -> Result<Value, OrchError> {
    match HOOKS.get() {
        Some(hooks) => (hooks.run_window)(call),
        None => Err(window::unavailable()),
    }
}

/// [`ReadPlans`], or none before the app set it.
pub fn read_plans() -> Result<Vec<PlanUsage>, String> {
    HOOKS.get().map_or_else(|| Ok(Vec::new()), |hooks| (hooks.read_plans)())
}

/// Plan readings from existing logins, or none before the app set the hooks.
pub fn read_usage_report_plans() -> Result<Vec<PlanUsage>, String> {
    HOOKS
        .get()
        .map_or_else(|| Ok(Vec::new()), |hooks| (hooks.read_usage_report_plans)())
}

#[cfg(test)]
mod tests {
    use nexus_workbench::app_actions::WindowCommand;

    use super::*;

    #[test]
    fn unset_hooks_answer_as_no_window_and_no_plans() {
        // The unit tests never run `main`, so nothing is installed here.
        let call = WindowCall {
            caller: "t-1".into(),
            command: WindowCommand::Read,
        };
        assert_eq!(run_window(call).unwrap_err().code, window::unavailable().code);
        assert_eq!(read_plans(), Ok(Vec::new()));
        assert_eq!(read_usage_report_plans(), Ok(Vec::new()));
    }
}

//! Whether each Claude plan account works on Cloud, for the plan chip's menu (`account_chip.rs`) on a new cloud
//! session. Cloud picks the account as this computer does: the menu is the same, and a pick saves the agent's account.
//! An account with no cloud approval yet shows greyed out with Set up, which asks for its approval at once
//! (`cloud_start_account::hold`). Once approved, new sessions start on it (design: page `pag_uxzlc3B1TU8C`).

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::PlanUsage;

use super::Workspace;
use crate::cloud::CloudAccount;
use crate::pages::subscriptions::cloud_step::Step;

/// Where a plan account stands on Cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnCloud {
    Ready,
    /// No cloud approval yet: the row offers Set up.
    NotSetUp,
    /// Its approval waits in the browser, or saves.
    SettingUp,
}

/// Whether plan account `local` (None: the agent's own login) works on Cloud.
pub(super) fn works_on_cloud(account: &CloudAccount, local: Option<&str>) -> bool {
    cloud_id(account, local).is_some()
}

/// The cloud account plan account `local` (None: the agent's own login) runs as on Cloud: `""` for the one every
/// machine gets, else the saved account approved for it. None with no cloud approval yet.
pub(super) fn cloud_id(account: &CloudAccount, local: Option<&str>) -> Option<String> {
    match local {
        None => account.claude.connected.then(String::new),
        Some(local) => account
            .claude_accounts
            .iter()
            .find(|extra| extra.local.as_deref() == Some(local))
            .map(|extra| extra.id.clone()),
    }
}

/// The cloud setup the plan chip reads on a new cloud session paid by the person's Claude plan. None anywhere else.
pub(super) fn cloud_setup(workspace: &Workspace) -> Option<&CloudAccount> {
    let form = &workspace.code_form;
    let claude_plan =
        form.agent == SessionAgent::Claude && form.provider.is_none() && form.effective_via() == Via::Subscription;
    if !workspace.cloud_ui.on || !claude_plan {
        return None;
    }
    workspace.cloud_ui.account.as_ref()?.as_ref().ok()
}

/// Where `plan` stands on Cloud, given the setup and the approval held now, if any (its account and whether it failed).
pub(super) fn on_cloud(setup: &CloudAccount, plan: &PlanUsage, held: Option<(Option<&str>, bool)>) -> OnCloud {
    if works_on_cloud(setup, plan.account.as_deref()) {
        return OnCloud::Ready;
    }
    match held {
        Some((account, false)) if account == plan.account.as_deref() => OnCloud::SettingUp,
        _ => OnCloud::NotSetUp,
    }
}

/// The approval held now: its plan account, and whether it failed.
pub(super) fn held(workspace: &Workspace, cx: &App) -> Option<(Option<String>, bool)> {
    let approving = &workspace.cloud_ui.approval.as_ref()?.approval.read(cx).approving;
    Some((approving.account.clone(), matches!(approving.step, Step::Failed(_))))
}

/// The approval held now, when it failed: its plan account and why.
pub(super) fn failed(workspace: &Workspace, cx: &App) -> Option<(Option<String>, String)> {
    let approving = &workspace.cloud_ui.approval.as_ref()?.approval.read(cx).approving;
    match &approving.step {
        Step::Failed(why) => Some((approving.account.clone(), why.clone())),
        _ => None,
    }
}

/// Set up: asks for `plan`'s cloud approval now. The menu stays open, and the row waits until the person approves.
pub(super) fn set_up(workspace: &mut Workspace, plan: &PlanUsage, window: &mut Window, cx: &mut Context<Workspace>) {
    use super::cloud_start_account::{Asked, hold};
    hold(
        workspace,
        plan.account.clone(),
        plan.email.clone(),
        Asked::SetUp,
        window,
        cx,
    );
}

#[cfg(test)]
#[path = "cloud_ready_tests.rs"]
pub(super) mod tests;

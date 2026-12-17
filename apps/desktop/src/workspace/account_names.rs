//! The name of the account a session moved to, for its transcript's line ("Now on ana@personal.dev · from this turn").

use gpui_kit::Context;

use super::Workspace;
use super::cloud_accounts;
use crate::pages::subscriptions;

/// Account `account` of session `id`, as this computer names it; None when it does not know it.
pub(super) fn name(workspace: &Workspace, id: &str, account: Option<&str>) -> Option<String> {
    let session = workspace.session_by_id(id)?;
    let own = |account: Option<&str>| {
        workspace
            .plan_probe
            .plans()?
            .iter()
            .find(|plan| plan.agent == session.agent && plan.signed_in && plan.account.as_deref() == account)
            .map(subscriptions::login_name)
    };
    match session.machine.as_deref() {
        None => own(account),
        Some(machine) if workspace.machine_source.is_cloud(machine) => {
            let saved = workspace.cloud_ui.account.as_ref()?.as_ref().ok()?;
            cloud_accounts::choices_for(saved, machine)
                .into_iter()
                .find(|choice| choice.id.as_deref() == account)
                .map(|choice| choice.label)
        }
        // A server runs on its own sign-ins, which this computer cannot name.
        Some(_) => None,
    }
}

/// Reads the accounts saved for cloud machines, once, for the open cloud session's lines.
pub(super) fn read(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    if workspace.cloud_ui.account.is_some() || workspace.cloud_ui.account_asked {
        return;
    }
    let Some(id) = workspace.code_session().map(|session| session.id.clone()) else {
        return;
    };
    if workspace.cloud_machine_id(&id).is_some() {
        workspace.cloud_ui.account_asked = true;
        workspace.read_cloud_accounts(&id, cx);
    }
}

#[cfg(test)]
#[path = "account_names_tests.rs"]
mod tests;

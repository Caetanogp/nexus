//! Which plan on this computer a cloud session runs on, so the limit banner, the gauge and the card read that plan
//! rather than this computer's Active account. A cloud machine runs Claude on a token approved for one plan account
//! here (`CloudClaudeAccount::local`); the token every machine gets is the agent's own login's.

use nexus_cloud::desktop::MAIN_ACCOUNT;
use nexus_workbench::allowance::Login;

use super::Workspace;
use crate::cloud::CloudAccount;

/// The plan account here that a cloud session runs on. `selected` is the account its machine reported: None for the
/// machine's own (`primary`, the account it was created on; None for the token every machine gets), `c_0`
/// ([`MAIN_ACCOUNT`]) for the token every machine gets, else an extra token's id. Some(None) is the agent's own login.
/// None when this computer does not know that token: another device approved it.
pub(super) fn local_of<'a>(
    account: &'a CloudAccount,
    primary: Option<&str>,
    selected: Option<&str>,
) -> Option<Option<&'a str>> {
    let token = match selected.filter(|id| !id.is_empty()) {
        Some(MAIN_ACCOUNT) => None,
        Some(id) => Some(id),
        None => primary.filter(|id| !id.is_empty()),
    };
    let Some(token) = token else {
        return Some(None);
    };
    account
        .claude_accounts
        .iter()
        .find(|extra| extra.id == token)
        .map(|extra| extra.local.as_deref())
}

/// The login a running cloud session on machine `machine` reads its plan for. An account this computer cannot map
/// keeps the reported id, which matches no plan here: the card shows none rather than another account's.
pub(super) fn session_login<'a>(workspace: &'a Workspace, machine: &str, selected: Option<&'a str>) -> Login<'a> {
    let Some(Ok(account)) = &workspace.cloud_ui.account else {
        return Login::Of(selected);
    };
    let primary = crate::cloud::get().and_then(|cloud| cloud.machine_account(machine));
    Login::Of(local_of(account, primary.as_deref(), selected).unwrap_or(selected))
}

#[cfg(test)]
#[path = "cloud_plan_login_tests.rs"]
mod tests;

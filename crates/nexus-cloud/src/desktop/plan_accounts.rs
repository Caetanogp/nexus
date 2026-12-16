//! More Claude accounts for cloud sessions. Settings › Cloud keeps each one's setup token in the keychain
//! (`cloud-claude:<id>`) and its label in settings.json, for the sign-in that saved it. A token goes to a machine only
//! when the person picks its account for a session there ([`Cloud::use_claude_account`]). The machine's setting keeps
//! the ids it got, so each later connect brings a removed account's removal.

use nexus_desktop_core::cloud as saved;
use nexus_workbench::provision::{CALL, PLAN_ACCOUNTS_REPORT, PlanAccount};

use super::*;

const NO_LABEL: &str = "Give this account a name, so you can tell it from the others.";
const NOT_SAVED: &str = "That Claude account is no longer saved in Settings › Cloud.";
const OWN_SERVER: &str = "This server runs on its own sign-ins, so it takes no account from this computer.";
const OLD_HOST: &str =
    "This machine's Nexus host can't take another account yet. Update the host on the machine, then try again.";
const NOT_WRITTEN: &str = "The machine could not save that account. Try again.";

/// The keychain entry of account `id`'s token.
fn entry(id: &str) -> String {
    format!("{CLAUDE_ACCOUNT}:{id}")
}

/// Deletes the tokens of every account in `account` from the keychain.
pub(super) fn forget(vault: &Vault, account: &CloudAccountSetting) -> Result<(), String> {
    account
        .claude_accounts
        .iter()
        .try_for_each(|extra| vault.delete(&entry(&extra.id)))
}

/// What a machine's answer to the setup says about account `id`.
fn taken(report: &Value, id: &str) -> Result<(), String> {
    match report[PLAN_ACCOUNTS_REPORT][id].as_str() {
        Some("written") => Ok(()),
        Some(_) => Err(NOT_WRITTEN.into()),
        None => Err(OLD_HOST.into()),
    }
}

impl Cloud {
    /// Saves one more Claude account, named `label`, for the sign-in now. No machine gets it until it is picked.
    pub fn claude_account_add(&self, label: &str, token: &str) -> Result<CloudAccount, String> {
        let (label, token) = (label.trim(), token.trim());
        if label.is_empty() {
            return Err(NO_LABEL.into());
        }
        if !looks_like_setup_token(token) {
            return Err(saved::NOT_A_SETUP_TOKEN.into());
        }
        let owner = self.inner.owner()?;
        let now = now_ms();
        let id = saved::next_claude_account(&self.inner.secrets(owner)?.account, now);
        let done = self.inner.change_secret(
            owner,
            |vault| vault.set(&entry(&id), token),
            |account| saved::claude_account_added(account, &id, label, token, now),
        );
        if let Err(error) = done {
            // No setting names it: the token must not stay behind.
            let _ = self.inner.env.vault().delete(&entry(&id));
            return Err(error);
        }
        Ok(self.account_now())
    }

    /// Forgets account `id` here. The connected machines that have it lose it now, the others on their next connect.
    pub fn claude_account_remove(&self, id: &str) -> Result<CloudAccount, String> {
        let owner = self.inner.owner()?;
        self.inner.change_secret(
            owner,
            |vault| vault.delete(&entry(id)),
            |account| saved::claude_account_removed(account, id),
        )?;
        self.inner.reconnect_connected();
        Ok(self.account_now())
    }

    /// Puts account `account` on machine `machine`, for a session there to run on, and waits until its host has it.
    /// `""` is the account every machine gets at its connect, so there is nothing to send. A sleeping machine wakes.
    pub async fn use_claude_account(&self, machine: &str, account: &str) -> Result<(), String> {
        let inner = &self.inner;
        let owner = inner.owner()?;
        if account.is_empty() {
            return Ok(());
        }
        // A person's own server is not a cloud machine: no credential of the person goes there.
        if inner.cloud_setting(machine)?.provider == "own" {
            return Err(OWN_SERVER.into());
        }
        // Kept before it is sent, so a removal reaches the machine even when this answer is lost.
        inner
            .while_owner(owner, || {
                inner.saved_token(owner, account).ok_or_else(|| NOT_SAVED.to_string())?;
                inner
                    .update_cloud(machine, |cloud| {
                        if !cloud.claude_accounts.iter().any(|id| id == account) {
                            cloud.claude_accounts.push(account.to_string());
                        }
                    })
                    .map(drop)
                    .ok_or_else(|| "Could not save the machine.".to_string())
            })
            .ok_or_else(|| CHANGED.to_string())??;
        let live = self.connected_as(owner, machine).await?;
        let setup = inner.provision_for(owner, machine).await?.host_provision();
        inner.still(owner)?;
        let remote = live
            .remote()
            .ok_or_else(|| "Not connected to this machine yet.".to_string())?;
        let args = serde_json::to_value(setup).map_err(|_| NOT_WRITTEN.to_string())?;
        let report = remote.call(CALL, args).await;
        inner.still(owner)?;
        taken(&report?, account)
    }
}

impl Inner {
    /// Account `id`'s token, when sign-in `owner` saved it here. The caller holds [`Inner::while_owner`].
    pub(super) fn saved_token(&self, owner: Owner, id: &str) -> Option<String> {
        let tag = owner_tag(&self.client_of(owner)?);
        let account = self.env.settings().cloud?;
        let known = account.owner.as_deref() == Some(tag.as_str())
            && account.claude_accounts.iter().any(|extra| extra.id == id);
        known.then(|| self.env.vault().get(&entry(id))).flatten()
    }

    /// The accounts sign-in `owner` has here whose token is in the keychain, for the screens.
    pub(super) fn claude_accounts(&self, account: &CloudAccountSetting) -> Vec<CloudClaudeAccount> {
        let vault = self.env.vault();
        let extras = account.claude_accounts.iter();
        extras
            .filter(|extra| vault.get(&entry(&extra.id)).is_some())
            .cloned()
            .collect()
    }

    /// What machine `machine`'s setup says of the accounts picked there: the token of each one still saved, and the
    /// removal of each one the person removed. One whose token the keychain does not give now is left as it is.
    pub(super) fn plan_accounts(&self, owner: Owner, machine: &str) -> Result<Vec<PlanAccount>, String> {
        self.while_owner(owner, || {
            let picked = self.cloud_setting(machine).map(|cloud| cloud.claude_accounts);
            let account = self.env.settings().cloud.unwrap_or_default();
            picked
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| {
                    let kept = account.claude_accounts.iter().any(|extra| extra.id == id);
                    let token = match kept {
                        true => Some(self.saved_token(owner, &id)?),
                        false => None,
                    };
                    Some(PlanAccount {
                        agent: SessionAgent::Claude,
                        id,
                        token,
                    })
                })
                .collect()
        })
        .ok_or_else(|| CHANGED.to_string())
    }
}

#[cfg(test)]
#[path = "plan_accounts_tests.rs"]
pub(super) mod tests;

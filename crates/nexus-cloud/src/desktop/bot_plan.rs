//! The person's bots that run on their Claude plan. Gateway holds no plan sign-in, so a run of such a bot waits in its
//! queue until this app asks for it (`POST /v1/bots/plan/claim`). Gateway then starts the run's machine, and the app
//! gives that machine the sign-in at its connect, as it does for every cloud machine.
//!
//! The app asks on each poll, and at once when a chat wants a run to start ([`Cloud::claim_bot_runs`]). It says which
//! agents it has a sign-in for, never the sign-in. A bot runs on the account every machine gets, unless the person
//! picked another one for it ([`Cloud::set_bot_account`]). That pick is kept in this computer's settings only.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nexus_desktop_core::daily_active::ensure_install_id;
use serde::Deserialize;
use serde_json::{Value, json};

use super::*;

/// `POST`: start the oldest run that waits for the caller's plan. 204 when none can start.
pub(super) const CLAIM: &str = "/v1/bots/plan/claim";
/// The agent a plan runs on a cloud machine, as Gateway's bots name it.
const CLAUDE: &str = "claude-code";
/// The most runs one ask starts.
const CLAIMS_PER_ASK: usize = 4;
/// How long a Gateway that has no such route is left alone.
const NO_ROUTE: Duration = Duration::from_secs(600);

/// A run Gateway started for this app.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Claimed {
    run: ClaimedRun,
    machine_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimedRun {
    bot_id: String,
}

/// The Claude accounts a bot can run on, for its who-pays strip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotAccounts {
    /// Whether the account every machine gets is saved (id `""`).
    pub main: bool,
    /// The other saved accounts: id and the person's label.
    pub extra: Vec<(String, String)>,
    /// The account the bot runs on from its next run: `""` is the main one.
    pub picked: String,
}

/// What the claims keep while the app is open.
#[derive(Default)]
pub(super) struct BotRuns {
    /// The account of each machine a claim or a session's start made, until the machine is saved here. A start whose
    /// machine Gateway did not name yet keeps it by the session's id.
    accounts: Mutex<HashMap<String, String>>,
    /// Until when each account has no allowance left (unix ms), as the app last read it.
    used_up: Mutex<HashMap<String, i64>>,
    /// The sign-in (its generation) whose Gateway has no claim route, and since when.
    no_route: Mutex<Option<(u64, Instant)>>,
}

impl BotRuns {
    /// Keeps the account a start picked, by the id of its machine or of its session, until the machine is saved here.
    pub(super) fn keep_account(&self, id: &str, account: &str) {
        if let Ok(mut accounts) = self.accounts.lock() {
            accounts.insert(id.to_string(), account.to_string());
        }
    }

    pub(super) fn take_account(&self, machine: &str) -> Option<String> {
        self.accounts.lock().ok()?.remove(machine)
    }

    fn lacks_route(&self, owner: Owner) -> bool {
        let seen = self.no_route.lock().ok().and_then(|seen| *seen);
        seen.is_some_and(|(generation, at)| generation == owner.generation && at.elapsed() < NO_ROUTE)
    }
}

/// When one of `accounts` has allowance again; None when one has some now. `used_up` has the time of each account
/// that has none.
fn used_up_until(accounts: &[String], used_up: &HashMap<String, i64>, now: i64) -> Option<i64> {
    let until = |account: &String| used_up.get(account).copied().filter(|until| *until > now);
    accounts
        .iter()
        .map(until)
        .collect::<Option<Vec<i64>>>()?
        .into_iter()
        .min()
}

impl Cloud {
    /// Starts the runs of the person's bots that wait for their plan here. Answers how many started.
    pub async fn claim_bot_runs(&self) -> Result<usize, String> {
        self.inner.claim_bot_runs().await
    }

    /// The Claude account bot `bot` runs on from its next run: `""` is the one every machine gets.
    pub fn bot_account(&self, bot: &str) -> String {
        let owner = self.inner.owner().ok();
        owner
            .and_then(|owner| self.inner.bot_account(owner, bot))
            .unwrap_or_default()
    }

    /// The Claude accounts bot `bot` can run on, and the one it runs on from its next run. No secret leaves.
    pub fn bot_accounts(&self, bot: &str) -> BotAccounts {
        let Some(owner) = self.inner.owner().ok() else {
            return BotAccounts::default();
        };
        let Ok(secrets) = self.inner.secrets(owner) else {
            return BotAccounts::default();
        };
        let extra = self.inner.claude_accounts(&secrets.account);
        BotAccounts {
            main: secrets.claude.is_some(),
            extra: extra.into_iter().map(|account| (account.id, account.label)).collect(),
            picked: self.inner.bot_account(owner, bot).unwrap_or_default(),
        }
    }

    /// Bot `bot` runs on account `account` from its next run.
    pub fn set_bot_account(&self, bot: &str, account: &str) -> Result<(), String> {
        let owner = self.inner.owner()?;
        self.inner.change_secret(
            owner,
            |_| Ok(()),
            |saved| {
                match account {
                    "" => saved.bot_accounts.remove(bot),
                    _ => saved.bot_accounts.insert(bot.to_string(), account.to_string()),
                };
            },
        )
    }

    /// The account machine `machine` runs on, when it is known here.
    pub fn machine_account(&self, machine: &str) -> Option<String> {
        let cloud = self.inner.cloud_setting(machine).ok()?;
        Some(cloud.claude_primary.unwrap_or_default())
    }

    /// The accounts with no allowance left, and until when (unix ms): while every account the bots use is one of
    /// them, their runs wait.
    pub fn set_used_up(&self, accounts: HashMap<String, i64>) {
        if let Ok(mut used_up) = self.inner.bot_runs.used_up.lock() {
            *used_up = accounts;
        }
    }
}

impl Inner {
    /// The account bot `bot` runs on: the one picked for it while it is saved, else the one every machine gets, else
    /// the first one saved. None with no account at all.
    fn bot_account(&self, owner: Owner, bot: &str) -> Option<String> {
        let secrets = self.secrets(owner).ok()?;
        let extras = self.claude_accounts(&secrets.account);
        let picked = secrets.account.bot_accounts.get(bot);
        picked
            .filter(|id| extras.iter().any(|extra| extra.id == **id))
            .cloned()
            .or_else(|| secrets.claude.is_some().then(String::new))
            .or_else(|| extras.first().map(|extra| extra.id.clone()))
    }

    /// What this computer says when it asks: its id, the agents it has a sign-in for, and when the accounts the bots
    /// use have allowance again.
    fn claim_body(&self, owner: Owner) -> Result<Value, String> {
        let computer =
            ensure_install_id(&self.env.data_dir()).ok_or_else(|| "Could not save this computer's id.".to_string())?;
        let default = self.bot_account(owner, "");
        let mut body = json!({
            "computerId": computer,
            "agents": default.iter().map(|_| CLAUDE).collect::<Vec<_>>(),
        });
        let picks = self.secrets(owner)?.account.bot_accounts;
        let mut accounts: Vec<String> = default.into_iter().collect();
        accounts.extend(picks.keys().filter_map(|bot| self.bot_account(owner, bot)));
        let used_up = self.bot_runs.used_up.lock().map(|map| map.clone()).unwrap_or_default();
        if !accounts.is_empty()
            && let Some(until) = used_up_until(&accounts, &used_up, now_ms())
        {
            body["usedUpUntilMs"] = json!(until);
        }
        Ok(body)
    }

    pub(super) async fn claim_bot_runs(self: &Arc<Self>) -> Result<usize, String> {
        let owner = self.owner()?;
        if self.unavailable().is_some() || self.bot_runs.lacks_route(owner) {
            return Ok(0);
        }
        let body = self.claim_body(owner)?;
        let mut started = 0;
        while started < CLAIMS_PER_ASK {
            // No sync may save the new machine before its account is known: its connect would bring another one.
            let _sync = self.sync_lock.lock().await;
            let gateway = self.provider(owner)?;
            let claimed = match gateway.claim_bot_run(&body).await {
                Ok(Some(claimed)) => claimed,
                Ok(None) => break,
                Err(CloudError::NotFound | CloudError::Api { status: 404, .. }) => {
                    if let Ok(mut seen) = self.bot_runs.no_route.lock() {
                        *seen = Some((owner.generation, Instant::now()));
                    }
                    break;
                }
                Err(error) => return Err(error.to_string()),
            };
            started += 1;
            let account = self.bot_account(owner, &claimed.run.bot_id).filter(|id| !id.is_empty());
            if let Some(account) = account
                && let Ok(mut accounts) = self.bot_runs.accounts.lock()
            {
                accounts.insert(claimed.machine_id, account);
            }
        }
        if started > 0 {
            self.sync().await?;
        }
        Ok(started)
    }

    /// The sign-in machine `machine` gets: its own account's while that is saved here, else `default`.
    pub(super) fn machine_sign_in(&self, owner: Owner, machine: &str, default: Option<String>) -> Option<String> {
        let account = self.cloud_setting(machine).ok().and_then(|cloud| cloud.claude_primary);
        account
            .and_then(|id| self.while_owner(owner, || self.saved_token(owner, &id)).flatten())
            .or(default)
    }
}

#[cfg(test)]
#[path = "bot_plan_tests.rs"]
mod tests;

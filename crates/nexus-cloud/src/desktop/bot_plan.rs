//! The person's bots that run on their Claude plan. Gateway holds no plan sign-in, so a run of such a bot waits in its
//! queue until this app asks for it (`POST /v1/bots/plan/claim`). Gateway then starts the run's machine, and the app
//! gives that machine the sign-in at its connect, as it does for every cloud machine.
//!
//! The app asks on each poll, and at once when a chat wants a run to start ([`Cloud::claim_bot_runs`]). It says which
//! agents it has a sign-in for, never the sign-in. A bot runs on one of this computer's Claude logins, as a session
//! does (issue #1816): the login the person pinned for it ([`Cloud::set_bot_login`]), else the one new sessions start
//! on. With "Switch accounts automatically" on, a run takes the ready login with the most left. A login runs here
//! through the cloud approval made from it (`CloudClaudeAccount.local`); the agent's own login through the token every
//! machine gets. The pin is kept in this computer's settings only.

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

/// The login a bot runs on, for its gauge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotAccounts {
    /// The login the person pinned for the bot: `""` is the agent's own login, else its plan account (`a_<digits>`).
    /// None: the bot follows the login new sessions start on.
    pub pinned: Option<String>,
}

/// One of this computer's Claude logins, as the app last read its plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanLogin {
    /// `""` is the agent's own login, else its plan account (`a_<digits>`).
    pub login: String,
    /// The share of its tightest limit left, 0 to 100. None while unread.
    pub left: Option<f64>,
    /// Until when it has no allowance left (unix ms). None while it has some.
    pub used_up_until: Option<i64>,
}

/// What the app knows of this computer's Claude logins: the one new sessions start on, whether sessions switch
/// accounts near a limit, and each login's plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanLogins {
    /// The login new sessions start on: `""` is the agent's own login.
    pub active: String,
    /// "Switch accounts automatically" is on for Claude.
    pub switching: bool,
    pub logins: Vec<PlanLogin>,
}

/// What the claims keep while the app is open.
#[derive(Default)]
pub(super) struct BotRuns {
    /// The account of each machine a claim or a session's start made, until the machine is saved here. A start whose
    /// machine Gateway did not name yet keeps it by the session's id.
    accounts: Mutex<HashMap<String, String>>,
    /// This computer's Claude logins, as the app last read them.
    logins: Mutex<PlanLogins>,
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

    /// The cloud account bot `bot`'s next run takes: `""` is the one every machine gets.
    pub fn bot_account(&self, bot: &str) -> String {
        let owner = self.inner.owner().ok();
        owner
            .and_then(|owner| self.inner.bot_account(owner, bot))
            .unwrap_or_default()
    }

    /// The login bot `bot` runs on, as the person pinned it. No secret leaves.
    pub fn bot_accounts(&self, bot: &str) -> BotAccounts {
        let pinned = self
            .inner
            .owner()
            .ok()
            .and_then(|owner| self.inner.secrets(owner).ok())
            .and_then(|secrets| pinned_login(&secrets.account, bot));
        BotAccounts { pinned }
    }

    /// Bot `bot` runs on login `login` from its next run: `""` is the agent's own login. None: it follows the login
    /// new sessions start on.
    pub fn set_bot_login(&self, bot: &str, login: Option<&str>) -> Result<(), String> {
        let owner = self.inner.owner()?;
        self.inner.change_secret(
            owner,
            |_| Ok(()),
            |saved| {
                match login {
                    None => saved.bot_accounts.remove(bot),
                    Some(login) => saved.bot_accounts.insert(bot.to_string(), login.to_string()),
                };
            },
        )
    }

    /// The account machine `machine` runs on, when it is known here.
    pub fn machine_account(&self, machine: &str) -> Option<String> {
        let cloud = self.inner.cloud_setting(machine).ok()?;
        Some(cloud.claude_primary.unwrap_or_default())
    }

    /// What the app read of this computer's Claude logins: the claims pick a login and say when all are used up from
    /// it. The app tells it after each read of the plans.
    pub fn set_plan_logins(&self, logins: PlanLogins) {
        if let Ok(mut known) = self.inner.bot_runs.logins.lock() {
            *known = logins;
        }
    }
}

/// The login pinned for bot `bot`. An entry saved before logins were kept is a cloud account's id (`c_<digits>`): it
/// reads as the login that account was approved from, and as none when it came from no login here.
fn pinned_login(account: &CloudAccountSetting, bot: &str) -> Option<String> {
    let saved = account.bot_accounts.get(bot)?;
    if !saved.starts_with("c_") {
        return Some(saved.clone());
    }
    let extra = account.claude_accounts.iter().find(|extra| extra.id == *saved)?;
    extra.local.clone()
}

impl Inner {
    /// The cloud account login `login` runs on here: the token every machine gets for the agent's own login, else the
    /// approval made from it. None while it has none.
    fn cloud_of(&self, secrets: &Secrets, login: &str) -> Option<String> {
        if login.is_empty() {
            return secrets.claude.is_some().then(String::new);
        }
        let extras = self.claude_accounts(&secrets.account);
        let extra = extras.iter().find(|extra| extra.local.as_deref() == Some(login))?;
        Some(extra.id.clone())
    }

    /// The logins that run here, by cloud account, with what each has left and until when it is used up.
    fn ready_logins(&self, secrets: &Secrets, known: &PlanLogins) -> Vec<(String, PlanLogin)> {
        let logins = known.logins.iter();
        logins
            .filter_map(|login| Some((self.cloud_of(secrets, &login.login)?, login.clone())))
            .collect()
    }

    /// The cloud account bot `bot`'s next run takes. Its login is the one pinned for it, else the one new sessions
    /// start on. With switching on, a bot with no pin takes the ready login with the most left, while one has some.
    /// A login with no cloud approval falls back to the token every machine gets, else the first account saved.
    /// None with no account at all.
    fn bot_account(&self, owner: Owner, bot: &str) -> Option<String> {
        let secrets = self.secrets(owner).ok()?;
        let known = self
            .bot_runs
            .logins
            .lock()
            .map(|known| known.clone())
            .unwrap_or_default();
        let pinned = pinned_login(&secrets.account, bot);
        let login = pinned.as_deref().unwrap_or(&known.active);
        let now = now_ms();
        let most_left = (pinned.is_none() && known.switching)
            .then(|| {
                let ready = self.ready_logins(&secrets, &known).into_iter();
                ready
                    .filter(|(_, login)| login.used_up_until.is_none_or(|until| until <= now))
                    .max_by(|(_, a), (_, b)| a.left.unwrap_or(0.).total_cmp(&b.left.unwrap_or(0.)))
                    .map(|(cloud, _)| cloud)
            })
            .flatten();
        let extras = self.claude_accounts(&secrets.account);
        most_left
            .or_else(|| self.cloud_of(&secrets, login))
            .or_else(|| secrets.claude.is_some().then(String::new))
            .or_else(|| extras.first().map(|extra| extra.id.clone()))
    }

    /// What this computer says when it asks: its id, the agents it has a sign-in for, and when the logins the bots use
    /// have allowance again. With switching on, a run can take any ready login, so it counts them all.
    fn claim_body(&self, owner: Owner) -> Result<Value, String> {
        let computer =
            ensure_install_id(&self.env.data_dir()).ok_or_else(|| "Could not save this computer's id.".to_string())?;
        // No bot is pinned under "": this is the account a bot with no pin takes, the login new sessions start on.
        let default = self.bot_account(owner, "");
        let mut body = json!({
            "computerId": computer,
            "agents": default.iter().map(|_| CLAUDE).collect::<Vec<_>>(),
        });
        let secrets = self.secrets(owner)?;
        let known = self
            .bot_runs
            .logins
            .lock()
            .map(|known| known.clone())
            .unwrap_or_default();
        let ready = self.ready_logins(&secrets, &known);
        let mut accounts: Vec<String> = default.into_iter().collect();
        if known.switching {
            accounts.extend(ready.iter().map(|(cloud, _)| cloud.clone()));
        } else {
            let bots = secrets.account.bot_accounts.keys();
            accounts.extend(bots.filter_map(|bot| self.bot_account(owner, bot)));
        }
        let used_up: HashMap<String, i64> = ready
            .into_iter()
            .filter_map(|(cloud, login)| Some((cloud, login.used_up_until?)))
            .collect();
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

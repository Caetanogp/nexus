//! Who pays for a bot's runs: what its gauge's Who pays offers, when a choice is locked and why, and which of this
//! computer's logins the bot runs on (design page "Bots pick a plan the desktop way", boards B3, B5 and B6). The drawing
//! is in `pay_strip.rs`.
//!
//! A personal Claude Code bot on a cloud machine can run on its owner's Claude plan or on the organization's budget.
//! A company bot, a bot of another agent and a bot on the person's own runner have no choice here.

use nexus_client::bots::{Bot, BotOwnerKind, BotPays, BotRunsOn};
use nexus_workbench::plans::PlanUsage;

use super::model_words::bot_agent;

/// The agent Gateway lets a plan pay for. A bot carries the registry's `claude-code` or the sessions' `claude`, as the
/// client that made it wrote it.
const CLAUDE: [&str; 2] = ["claude-code", "claude"];
/// A share of a limit this high or more draws the gauge in the low style.
pub(super) const LOW_AT: i64 = 80;

pub(super) const EVERY_RUN: &str = "For every run of this bot from now on, its schedules too.";

/// What the window knows that the bot page cannot read itself. The page reads it through its links (`PayLinks`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PayFacts {
    /// Whether the organization lets work run on a person's plan. None until Gateway answers.
    pub plans_allowed: Option<bool>,
    /// The organization's name, for "Acme budget". Empty while unknown.
    pub org: String,
    /// The person's own budget, as the composer's usage popover says it. None until read.
    pub budget: Option<BudgetWords>,
    /// This computer's Claude logins, as New session lists them, each with its state on Cloud. None until read.
    pub logins: Option<Vec<BotLogin>>,
}

/// One of this computer's Claude logins, as the bot's gauge lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct BotLogin {
    pub plan: PlanUsage,
    pub cloud: OnCloud,
    /// Its 5-hour limit, as the session's gauge shows it. None while unread or failed.
    pub gauge: Option<PlanWords>,
}

/// Where a login stands on Cloud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnCloud {
    /// It works there, as this cloud account (`""`: the one every machine gets).
    Ready(String),
    /// No cloud approval yet: its row offers Set up.
    NotSetUp,
    /// Its approval waits in the browser.
    SettingUp,
    /// Its approval failed, for this reason: its row says why and offers Set up again.
    Failed(String),
}

/// A plan login's usage: the session's gauge, in the same numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanWords {
    /// The 5-hour limit used, in percent.
    pub percent: i64,
    /// The tightest limit is low.
    pub low: bool,
}

/// The person's own budget in words.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetWords {
    /// "$4.10".
    pub figure: String,
    /// "used of $20.00".
    pub rest: String,
    /// The share used, 0 to 1, when the budget has a limit.
    pub used_share: Option<f32>,
    /// "Your budget · resets January 1".
    pub caption: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Payer {
    Plan,
    Budget,
}

/// Why the bot can't run on a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lock {
    /// A company bot: the budget only, as a fact.
    Company,
    /// A bot of another agent: Gateway's bots run only Claude Code on a plan.
    Agent,
    /// The organization turned personal plans off.
    PlansOff,
}

/// What the bot's gauge shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Strip {
    pub payer: Payer,
    /// Why the plan is locked. None: Who pays offers both.
    pub locked: Option<Lock>,
    /// The gauge's number. None: no gauge of the person's (a company bot).
    pub gauge: Option<Gauge>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gauge {
    /// Nothing read: an empty ring, never a made-up number.
    Empty,
    /// The share used, in percent.
    Used { percent: i64, low: bool },
}

/// The gauge for `bot`, or None where the bot runs on the person's own runner and its sign-in pays. `picked` is the
/// cloud account the bot runs on, when read: `""` is the one every machine gets.
pub(super) fn strip(bot: &Bot, facts: &PayFacts, picked: Option<&str>) -> Option<Strip> {
    if bot.runs_on != BotRunsOn::Cloud {
        return None;
    }
    let budget = || Gauge::of(facts.budget.as_ref());
    let strip = match () {
        _ if bot.owner_kind != BotOwnerKind::Person => Strip {
            payer: Payer::Budget,
            locked: Some(Lock::Company),
            gauge: None,
        },
        _ if !CLAUDE.contains(&bot.agent.as_str()) => Strip {
            payer: Payer::Budget,
            locked: Some(Lock::Agent),
            gauge: Some(budget()),
        },
        _ if facts.plans_allowed == Some(false) => Strip {
            payer: Payer::Budget,
            locked: Some(Lock::PlansOff),
            gauge: Some(budget()),
        },
        _ if bot.pays == Some(BotPays::Plan) => Strip {
            payer: Payer::Plan,
            locked: None,
            gauge: Some(plan_gauge(bot_login(facts, picked))),
        },
        _ => Strip {
            payer: Payer::Budget,
            locked: None,
            gauge: Some(budget()),
        },
    };
    Some(strip)
}

/// The login the bot runs on: the one whose cloud account is `picked` (`""`, or not read yet: the one every machine
/// gets). None while the logins are unread, or when the picked account came from no login on this computer.
pub(super) fn bot_login<'a>(facts: &'a PayFacts, picked: Option<&str>) -> Option<&'a BotLogin> {
    let picked = picked.unwrap_or_default();
    facts
        .logins
        .as_deref()?
        .iter()
        .find(|login| matches!(&login.cloud, OnCloud::Ready(id) if id == picked))
}

/// What a run note's plan button does for the login the bot's run takes (boards N2 and N3).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum PlanFix {
    /// The logins are not read yet: the note keeps its old button.
    Unread,
    /// No Claude login on this computer: Sign in, in Settings › Agents.
    SignIn,
    /// The login works on Cloud: the run can take it now.
    Ready(String),
    /// The login has no cloud approval yet: Set up asks for it in the browser.
    SetUp { login: PlanUsage, name: String },
    /// Its approval waits in the browser.
    SettingUp,
}

/// The login a run of the bot takes: the bot's own, or, while that one is not set up on Cloud, the one it stands for
/// (`""`: the agent's own login) or the one new sessions start on.
pub(super) fn run_login<'a>(facts: &'a PayFacts, picked: Option<&str>) -> Option<&'a BotLogin> {
    let logins = facts.logins.as_deref()?;
    bot_login(facts, picked)
        .or_else(|| {
            picked
                .unwrap_or_default()
                .is_empty()
                .then(|| logins.iter().find(|login| login.plan.account.is_none()))
                .flatten()
        })
        .or_else(|| logins.iter().find(|login| login.plan.active))
        .or_else(|| logins.first())
}

/// What a run note offers for the bot's plan: Set up in place, Sign in, or the plan when its login is ready.
pub(super) fn plan_fix(facts: &PayFacts, picked: Option<&str>) -> PlanFix {
    let Some(logins) = facts.logins.as_deref() else {
        return PlanFix::Unread;
    };
    if logins.is_empty() {
        return PlanFix::SignIn;
    }
    let Some(login) = run_login(facts, picked) else {
        return PlanFix::SignIn;
    };
    let name = crate::subscriptions::login_name(&login.plan);
    match login.cloud {
        OnCloud::Ready(_) => PlanFix::Ready(name),
        OnCloud::NotSetUp | OnCloud::Failed(_) => PlanFix::SetUp {
            login: login.plan.clone(),
            name,
        },
        OnCloud::SettingUp => PlanFix::SettingUp,
    }
}

/// A plan bot's gauge: the bot's own login's usage, never this computer's default login's.
pub(super) fn plan_gauge(login: Option<&BotLogin>) -> Gauge {
    match login.and_then(|login| login.gauge.as_ref()) {
        Some(plan) => Gauge::Used {
            percent: plan.percent,
            low: plan.low,
        },
        None => Gauge::Empty,
    }
}

impl Gauge {
    fn of(budget: Option<&BudgetWords>) -> Self {
        match budget.and_then(|budget| budget.used_share) {
            Some(share) => {
                let percent = (share.clamp(0., 1.) * 100.).round() as i64;
                Gauge::Used {
                    percent,
                    low: percent >= LOW_AT,
                }
            }
            None => Gauge::Empty,
        }
    }
}

/// "Claude plan", or the plan of the bot's agent ("ChatGPT plan").
pub(super) fn plan_name(bot: &Bot) -> String {
    match bot_agent(&bot.agent) {
        Some(agent) => format!("{} plan", crate::subscriptions::vendor(agent)),
        None => "Plan".into(),
    }
}

/// "Acme budget", as New session names the organization's budget.
pub(super) fn budget_name(org: &str) -> String {
    if org.trim().is_empty() {
        "Team budget".into()
    } else {
        format!("{org} budget")
    }
}

/// The line under Who pays that says why the plan is locked.
pub(super) fn lock_reason(lock: Lock, bot: &Bot, org: &str) -> String {
    let org = org.trim();
    match lock {
        Lock::Company if org.is_empty() => "A company bot runs on the team budget.".into(),
        Lock::Company => format!("A company bot runs on {org}'s budget."),
        Lock::Agent if bot_agent(&bot.agent).is_none() => "Only Claude Code bots can run on a plan.".into(),
        Lock::Agent => format!("A bot can't run on a {} yet.", plan_name(bot)),
        Lock::PlansOff if org.is_empty() => format!("{} is off for your organization.", plan_name(bot)),
        Lock::PlansOff => format!("{} is off for {org}.", plan_name(bot)),
    }
}

#[cfg(test)]
#[path = "who_pays_tests.rs"]
mod tests;

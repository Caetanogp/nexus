use std::collections::{HashMap, HashSet};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Serialize, Serializer};

use super::model_scope::{Query, Scope};
use super::stops::{self, Effect};
use crate::allowance::{LOW_ALLOWANCE, left};
use crate::event::{SessionAgent, Via};
use crate::harness::harness;
use crate::linked::{self, SubsessionAgents};
use crate::plan_book::{LimitReading, LimitSource, LoginReading};
use crate::plans::{Limit, NoReading};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installation {
    Installed,
    NotInstalled,
}

pub type Inventory = HashMap<SessionAgent, Installation>;
pub use super::stops::Stops;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsageReport {
    #[serde(serialize_with = "time")]
    pub checked_at: DateTime<Utc>,
    pub agents: Vec<AgentUsage>,
    #[serde(skip)]
    shared_notes: Vec<String>,
}

impl UsageReport {
    /// Shared notes are also included in each row's JSON note.
    pub fn shared_notes(&self) -> &[String] {
        &self.shared_notes
    }

    /// A note for this login alone, for text output.
    pub fn login_note<'a>(&self, row: &'a AgentUsage) -> Option<&'a str> {
        let mut note = row.note.as_deref()?;
        for shared in self.shared_notes.iter().rev() {
            note = note.strip_suffix(shared)?.trim_end();
        }
        (!note.is_empty()).then_some(note)
    }

    pub(super) fn add_note(&mut self, note: &str) {
        self.shared_notes.push(note.to_owned());
        for row in &mut self.agents {
            match &mut row.note {
                Some(previous) => {
                    previous.push(' ');
                    previous.push_str(note);
                }
                None => row.note = Some(note.into()),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentUsage {
    #[serde(serialize_with = "agent_id")]
    pub agent: SessionAgent,
    pub account: String,
    pub plan: Option<&'static str>,
    pub active: bool,
    pub payer: Payer,
    pub subsessions: bool,
    #[serde(flatten)]
    pub status: Status,
    pub left_percent: Option<f64>,
    #[serde(serialize_with = "optional_time")]
    pub resets_at: Option<DateTime<Utc>>,
    pub limits: Vec<UsageLimit>,
    pub resets_available: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn agent_id<S: Serializer>(agent: &SessionAgent, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(agent.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Payer {
    Plan,
    Nexus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum Status {
    Ok,
    Low,
    Exhausted,
    Unknown(Reason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    SignedOut,
    ApiKey,
    Unsupported,
    Failed,
    GoogleCloud,
    Unavailable,
    Expired,
    NoReader,
    NotInstalled,
    ModelUnmatched,
    NotRead,
}

impl From<NoReading> for Reason {
    fn from(reason: NoReading) -> Self {
        match reason {
            NoReading::SignedOut => Self::SignedOut,
            NoReading::ApiKey => Self::ApiKey,
            NoReading::Unsupported => Self::Unsupported,
            NoReading::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsageLimit {
    pub label: String,
    pub models: Vec<String>,
    pub used_percent: f64,
    pub left_percent: f64,
    #[serde(serialize_with = "optional_time")]
    pub resets_at: Option<DateTime<Utc>>,
    pub source: LimitSource,
    #[serde(serialize_with = "optional_time")]
    pub fetched_at: Option<DateTime<Utc>>,
    pub age_s: Option<i64>,
}

fn time<S: Serializer>(at: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&at.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

fn optional_time<S: Serializer>(at: &Option<DateTime<Utc>>, serializer: S) -> Result<S::Ok, S::Error> {
    match at {
        Some(at) => time(at, serializer),
        None => serializer.serialize_none(),
    }
}

/// The context for a report. Without inventory, a missing read does not tell whether an agent is installed.
pub struct ReportOptions<'a> {
    pub agent: Option<SessionAgent>,
    pub model: Option<&'a str>,
    pub via: Option<Via>,
    pub subsessions: SubsessionAgents,
    pub inventory: Option<&'a Inventory>,
    pub stops: &'a Stops,
}

/// Report the known logins and explain missing reads for agents without a login in the last host result.
pub fn report(readings: &[LoginReading<'_>], now: DateTime<Utc>, options: ReportOptions<'_>) -> UsageReport {
    report_with_scopes(readings, None, now, options)
}

pub(super) fn report_with_scopes(
    readings: &[LoginReading<'_>],
    scopes: Option<&[Vec<Scope>]>,
    now: DateTime<Utc>,
    options: ReportOptions<'_>,
) -> UsageReport {
    let mut agents = Vec::new();
    let mut seen = HashSet::new();
    let mut logins = HashSet::new();
    for (index, reading) in readings.iter().enumerate() {
        let plan = &reading.plan;
        if options.agent.is_none_or(|agent| agent == plan.agent) {
            seen.insert(plan.agent);
            let login = (plan.agent, plan.account.clone());
            agents.push(entry(
                &login,
                Some(reading),
                scopes.map(|scopes| scopes[index].as_slice()),
                now,
                &options,
            ));
            logins.insert(login);
        }
    }
    for login in options.stops.logins(now) {
        if options.agent.is_none_or(|agent| agent == login.0) && logins.insert(login.clone()) {
            let row = entry(login, None, None, now, &options);
            if row.status == Status::Exhausted {
                seen.insert(login.0);
                agents.push(row);
            }
        }
    }
    let candidates = match options.agent {
        Some(agent) => vec![agent],
        None => SessionAgent::ALL.to_vec(),
    };
    for agent in candidates {
        if !seen.contains(&agent) {
            agents.push(entry(&(agent, None), None, None, now, &options));
        }
    }
    UsageReport {
        checked_at: now,
        agents,
        shared_notes: vec![],
    }
}

fn entry(
    login: &super::PlanLogin,
    reading: Option<&LoginReading<'_>>,
    scopes: Option<&[Scope]>,
    now: DateTime<Utc>,
    options: &ReportOptions<'_>,
) -> AgentUsage {
    let plan = reading.map(|reading| reading.plan.as_ref());
    let agent = login.0;
    let raw_limits = reading.map(|reading| reading.limits.as_slice()).unwrap_or_default();
    let google_cloud = plan.is_some_and(|plan| plan.google_cloud);
    let unavailable = plan.is_some_and(|plan| plan.unavailable);
    let via = linked::child_via(agent, options.via.unwrap_or(Via::Subscription));
    let payer = if crate::allowance::source(agent, via, None) == Some(crate::allowance::Source::Nexus) {
        Payer::Nexus
    } else {
        Payer::Plan
    };
    let query = options.model.map(Query::Named);
    let has_models = |(index, read): (usize, &LimitReading<'_>)| {
        scopes.map_or(!read.limit.models.is_empty(), |scopes| {
            !scopes[index].models().is_empty()
        })
    };
    let has_groups = agent == SessionAgent::Antigravity && raw_limits.iter().enumerate().any(has_models);
    let unmatched = has_groups
        && query.is_some_and(|model| {
            !raw_limits.iter().enumerate().any(|(index, read)| match scopes {
                Some(scopes) => scopes[index].matches(model),
                None => model.named().is_some_and(|name| names_model(read.limit, name)),
            })
        });
    let best_group = has_groups && query.is_none();
    let effects = |model| {
        options
            .stops
            .for_login(login)
            .filter(|_| plan.is_none_or(|plan| plan.signed_in || plan.error.is_some()))
            .filter_map(move |stop| stops::effect(stop, agent, raw_limits, model, now))
    };
    let models: Vec<_> = if best_group {
        if let Some(scopes) = scopes {
            scopes
                .iter()
                .flat_map(Scope::models)
                .map(Query::Opaque)
                .map(Some)
                .collect()
        } else {
            let mut seen = HashSet::new();
            raw_limits
                .iter()
                .flat_map(|read| &read.limit.models)
                .map(String::as_str)
                .filter(|model| seen.insert(*model))
                .map(Query::Named)
                .map(Some)
                .collect()
        }
    } else if unmatched {
        Vec::new()
    } else {
        vec![query]
    };

    let by_model: Vec<_> = models
        .into_iter()
        .map(|model| (model, effects(model.and_then(Query::named)).collect::<Vec<_>>()))
        .collect();
    let limiting = by_model
        .iter()
        .filter_map(|(model, effects)| limiting_window(agent, raw_limits, scopes, *model, effects, now))
        .fold(None, |best, group| {
            if best.is_none_or(|best: Remaining| group.percent > best.percent) {
                Some(group)
            } else {
                best
            }
        });
    let limits: Vec<_> = raw_limits
        .iter()
        .enumerate()
        .filter(|(index, read)| !unmatched && applies_in_report(agent, read.limit, scopes.map(|s| &s[*index]), query))
        .filter_map(|(_, read)| {
            let mut limit = usage_limit(read, now)?;
            if by_model
                .iter()
                .any(|(_, effects)| refused_until(read.limit, effects).is_some())
            {
                limit.used_percent = 100.0;
                limit.left_percent = 0.0;
            }
            Some(limit)
        })
        .collect();
    let missing = || {
        if google_cloud {
            Reason::GoogleCloud
        } else if let Some(reason) = plan.and_then(|plan| plan.no_reading) {
            reason.into()
        } else if unmatched {
            Reason::ModelUnmatched
        } else if !limits.is_empty() {
            Reason::Expired
        } else if unavailable && raw_limits.is_empty() {
            Reason::Unavailable
        } else if !harness(agent).reads_plan_usage() {
            Reason::NoReader
        } else if options.inventory.and_then(|inventory| inventory.get(&agent)) == Some(&Installation::NotInstalled) {
            Reason::NotInstalled
        } else {
            Reason::NotRead
        }
    };
    let (status, left_percent, resets_at) = match (payer, limiting) {
        (Payer::Nexus, _) if options.via.is_none() && !harness(agent).reads_plan_usage() => {
            (Status::Unknown(Reason::NoReader), None, None)
        }
        (Payer::Nexus, _) => (Status::Ok, None, None),
        (
            Payer::Plan,
            Some(Remaining {
                percent: left,
                resets_at,
            }),
        ) => {
            let status = if left == 0 {
                Status::Exhausted
            } else if left <= LOW_ALLOWANCE {
                Status::Low
            } else {
                Status::Ok
            };
            (status, Some(left as f64), resets_at)
        }
        (Payer::Plan, None) => (Status::Unknown(missing()), None, None),
    };
    let note = if payer == Payer::Nexus {
        Some("This subsession runs through Nexus and does not use the plan's quota.".into())
    } else if unmatched {
        let mut groups: Vec<_> = raw_limits
            .iter()
            .enumerate()
            .filter(|(index, read)| has_models((*index, read)))
            .filter_map(|(_, read)| public_label(&read.limit.label))
            .collect();
        groups.sort_unstable();
        groups.dedup();
        Some(if groups.is_empty() {
            "No quota group matches the requested model.".into()
        } else {
            format!(
                "No quota group matches the requested model. Quota groups: {}.",
                groups.join(", ")
            )
        })
    } else if best_group {
        Some("Status uses the quota group with the most allowance left.".into())
    } else if unavailable && !limits.is_empty() {
        Some("Claude did not report current limits. These are the last known readings.".into())
    } else if reading.is_some_and(|reading| reading.cached) {
        Some("This reading came from a cache.".into())
    } else {
        None
    };
    AgentUsage {
        agent,
        account: public_account(login.1.clone()),
        plan: plan.and_then(public_tier),
        active: reading.is_some_and(|reading| reading.active),
        payer,
        subsessions: options.subsessions.allows(agent),
        status,
        left_percent,
        resets_at,
        limits,
        resets_available: plan
            .and_then(|plan| plan.resets.as_ref())
            .map(|resets| resets.available),
        note,
    }
}

#[derive(Clone, Copy)]
struct Remaining {
    percent: i64,
    resets_at: Option<DateTime<Utc>>,
}

fn limiting_window(
    agent: SessionAgent,
    readings: &[LimitReading<'_>],
    scopes: Option<&[Scope]>,
    model: Option<Query<'_>>,
    effects: &[Effect<'_>],
    now: DateTime<Utc>,
) -> Option<Remaining> {
    let login_stop = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Login(at) => Some(*at),
            Effect::Limit(..) => None,
        })
        .max();
    if let Some(resets_at) = login_stop {
        return Some(Remaining { percent: 0, resets_at });
    }

    readings
        .iter()
        .enumerate()
        .filter(|(index, read)| applies_in_report(agent, read.limit, scopes.map(|s| &s[*index]), model))
        .filter_map(|(_, read)| {
            let refusal = refused_until(read.limit, effects);
            let resets_at = refusal.or_else(|| read.limit.resets_at.and_then(DateTime::from_timestamp_millis));
            if resets_at.is_some_and(|at| at <= now) {
                return None;
            }
            let percent = if refusal.is_some() { 0 } else { left(read.limit)? };
            Some(Remaining { percent, resets_at })
        })
        .min_by_key(|window| window.percent)
}

fn applies_in_report(agent: SessionAgent, limit: &Limit, scope: Option<&Scope>, model: Option<Query<'_>>) -> bool {
    scope.map_or_else(
        || applies(agent, limit, model.and_then(Query::named)),
        |scope| scope.applies(agent, model),
    )
}

fn refused_until(limit: &Limit, effects: &[Effect<'_>]) -> Option<DateTime<Utc>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Limit(target, reset) if std::ptr::eq(*target, limit) => *reset,
            _ => None,
        })
        .max()
}

pub(super) fn public_tier(plan: &crate::plans::PlanUsage) -> Option<&'static str> {
    let raw = plan.plan.as_deref();
    if plan.google_cloud {
        Some("Google Cloud")
    } else if plan.agent == SessionAgent::Antigravity && raw == Some("Google AI") {
        Some("Google AI")
    } else {
        raw.and_then(|raw| crate::plan_tier::tier(plan.agent, raw))
    }
}

fn names_model(limit: &Limit, model: &str) -> bool {
    nexus_client::local_agents::names_model(&limit.models, model)
}

pub(super) fn applies(agent: SessionAgent, limit: &Limit, model: Option<&str>) -> bool {
    if !limit.models.is_empty() {
        return model.map_or(agent != SessionAgent::Claude, |model| {
            names_model(limit, model)
                || (agent == SessionAgent::Claude && names_model(limit, &crate::cycle::model_label(model)))
        });
    }
    if agent == SessionAgent::Claude
        && let Some(scope) = limit.label.strip_prefix("Weekly · ")
    {
        return model
            .filter(|model| !nexus_client::agents::is_auto_name(Some(model)))
            .is_some_and(|model| {
                nexus_client::local_agents::names_model(&[scope.to_owned()], &crate::cycle::model_label(model))
            });
    }
    true
}

fn usage_limit(read: &LimitReading<'_>, now: DateTime<Utc>) -> Option<UsageLimit> {
    let limit = read.limit;
    let remaining = left(limit)?;
    let used = limit.used_percent.clamp(0.0, 100.0);
    Some(UsageLimit {
        label: public_label(&limit.label).unwrap_or("Limit").into(),
        models: limit
            .models
            .iter()
            .filter_map(|model| public_label(model).map(str::to_owned))
            .collect(),
        used_percent: used,
        left_percent: remaining as f64,
        resets_at: limit.resets_at.and_then(DateTime::from_timestamp_millis),
        source: read.source,
        fetched_at: read.at,
        age_s: read.at.map(|at| (now - at).num_seconds().max(0)),
    })
}

fn public_account(account: Option<String>) -> String {
    match account {
        None => "own".into(),
        Some(id) if crate::accounts::valid_id(&id) => id,
        Some(id) => uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, id.as_bytes()).to_string(),
    }
}

/// Model and window names may contain spaces and punctuation. Exclude paths, addresses and control characters.
pub(super) fn public_label(label: &str) -> Option<&str> {
    (!label.is_empty() && label.len() <= 100 && label.chars().all(|c| c.is_alphanumeric() || " .·_-()+".contains(c)))
        .then_some(label)
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;

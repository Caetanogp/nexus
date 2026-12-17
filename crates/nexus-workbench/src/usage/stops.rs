use chrono::{DateTime, TimeDelta, Utc};

use super::PlanLogin;
use crate::allowance;
use crate::event::SessionAgent;
use crate::plan_book::PlanBook;
use crate::plan_book::{LimitReading, SAME_WINDOW_MS};
use crate::plans::{Limit, PlanUsage};

// A refusal without a reset can outlive a probe. Bound it to one session window.
const UNKNOWN_WINDOW: TimeDelta = TimeDelta::hours(5);

#[derive(Clone)]
pub(crate) struct Stop {
    pub(crate) at: Option<DateTime<Utc>>,
    pub(crate) resets_at: Option<DateTime<Utc>>,
    pub(crate) model: Option<String>,
    pub(crate) window_label: Option<String>,
    pub(crate) thread: Option<String>,
    pub(crate) cleared: bool,
}

impl Stop {
    pub(crate) fn live(&self, now: DateTime<Utc>) -> bool {
        self.resets_at
            .or_else(|| self.at.map(|at| at + UNKNOWN_WINDOW))
            .is_some_and(|until| until > now)
    }

    fn matches_window(&self, limit: &Limit) -> bool {
        self.resets_at
            .zip(limit.resets_at)
            .is_some_and(|(stop, limit)| stop.timestamp_millis().abs_diff(limit) <= SAME_WINDOW_MS as u64)
    }

    pub(crate) fn bind(&mut self, agent: SessionAgent, readings: &[LimitReading<'_>]) {
        self.window_label = self.matching(agent, readings).map(|read| read.limit.label.clone());
    }

    fn matching<'a>(&self, agent: SessionAgent, readings: &'a [LimitReading<'a>]) -> Option<&'a LimitReading<'a>> {
        readings
            .iter()
            .filter(|read| self.applies(agent, read.limit) && self.matches_window(read.limit))
            .max_by(|a, b| a.limit.used_percent.total_cmp(&b.limit.used_percent))
    }

    fn applies(&self, agent: SessionAgent, limit: &Limit) -> bool {
        super::report::applies(agent, limit, self.model.as_deref())
            && (self.model.is_some() || limit.models.is_empty())
            && limit.used_percent.is_finite()
    }

    fn has_newer_evidence(&self, candidates: &[&LimitReading<'_>], matched: Option<&LimitReading<'_>>) -> bool {
        if self.cleared {
            return true;
        }
        let Some(at) = self.at else {
            return false;
        };
        let has_room = |read: &LimitReading<'_>| {
            read.at.is_some_and(|fetched| fetched > at) && allowance::left(read.limit).is_some_and(|left| left > 0)
        };
        if let Some(matched) = matched {
            return has_room(matched);
        }
        if let Some(label) = &self.window_label {
            return candidates.iter().any(|read| {
                read.limit.label == *label
                    && (has_room(read)
                        || self.resets_at.zip(read.limit.resets_at).is_some_and(|(stop, fresh)| {
                            fresh.saturating_sub(stop.timestamp_millis()) > SAME_WINDOW_MS
                        }))
            });
        }
        !candidates.is_empty() && candidates.iter().all(|read| has_room(read))
    }

    fn evidence<'a>(
        &self,
        agent: SessionAgent,
        readings: &'a [LimitReading<'a>],
    ) -> (Vec<&'a LimitReading<'a>>, Option<&'a LimitReading<'a>>) {
        let candidates: Vec<_> = readings.iter().filter(|read| self.applies(agent, read.limit)).collect();
        let matched = if let Some(label) = &self.window_label {
            candidates
                .iter()
                .copied()
                .find(|read| read.limit.label == *label && self.matches_window(read.limit))
        } else {
            self.matching(agent, readings)
        };
        (candidates, matched)
    }
}

#[derive(Clone, Default)]
pub struct Stops(Vec<(PlanLogin, Stop)>);

impl Stops {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn record(&mut self, login: PlanLogin, stop: Stop, now: DateTime<Utc>) {
        let same_stop = |key: &PlanLogin, prior: &Stop| {
            *key == login
                && prior.model == stop.model
                && prior.resets_at == stop.resets_at
                && prior.thread == stop.thread
        };
        if self
            .0
            .iter()
            .any(|(key, prior)| same_stop(key, prior) && prior.at > stop.at)
        {
            return;
        }
        self.0.retain(|(key, prior)| prior.live(now) && !same_stop(key, prior));
        self.0.push((login, stop));
    }

    pub(super) fn prefer_recorded(&mut self, recorded: &Self, scope_threads: &std::collections::HashSet<&str>) {
        let recorded = recorded
            .0
            .iter()
            .filter(|(_, stop)| stop.thread.as_deref().is_some_and(|id| scope_threads.contains(id)));
        self.0.retain(|(_, saved)| {
            !recorded
                .clone()
                .any(|(_, live)| live.thread == saved.thread && live.resets_at == saved.resets_at)
        });
        self.0.extend(recorded.cloned());
    }

    pub(super) fn clear_fetched(&mut self, book: &PlanBook, plans: &[PlanUsage]) {
        if self.0.is_empty() {
            return;
        }
        let readings = book.readings(plans);
        for ((agent, account), stop) in &mut self.0 {
            if !stop.cleared
                && let Some(reading) = readings
                    .iter()
                    .find(|reading| reading.plan.agent == *agent && reading.plan.account == *account)
            {
                let (candidates, matched) = stop.evidence(*agent, &reading.limits);
                stop.cleared = stop.has_newer_evidence(&candidates, matched);
            }
        }
    }

    pub(super) fn for_login<'a>(&'a self, login: &PlanLogin) -> impl Iterator<Item = &'a Stop> {
        self.0.iter().filter(move |(key, _)| key == login).map(|(_, stop)| stop)
    }

    pub(super) fn logins(&self, now: DateTime<Utc>) -> impl Iterator<Item = &PlanLogin> {
        self.0
            .iter()
            .filter(move |(_, stop)| stop.live(now))
            .map(|(login, _)| login)
    }

    pub(super) fn forget_older_evidence(&mut self, book: &PlanBook) {
        self.0.retain(|((agent, account), stop)| {
            book.refusal_cutoff(*agent, account)
                .is_none_or(|cutoff| stop.at.is_some_and(|at| at.timestamp_millis() > cutoff))
        });
    }
}

#[cfg(test)]
impl<const N: usize> From<[(PlanLogin, DateTime<Utc>); N]> for Stops {
    fn from(stops: [(PlanLogin, DateTime<Utc>); N]) -> Self {
        Self(
            stops
                .into_iter()
                .map(|(login, at)| {
                    (
                        login,
                        Stop {
                            at: None,
                            resets_at: Some(at),
                            model: None,
                            window_label: None,
                            thread: None,
                            cleared: false,
                        },
                    )
                })
                .collect(),
        )
    }
}

/// A refusal either names one limit or blocks the login within its model scope.
pub(super) enum Effect<'a> {
    Limit(&'a Limit, Option<DateTime<Utc>>),
    Login(Option<DateTime<Utc>>),
}

pub(super) fn effect<'a>(
    stop: &Stop,
    agent: SessionAgent,
    readings: &'a [LimitReading<'a>],
    model: Option<&str>,
    now: DateTime<Utc>,
) -> Option<Effect<'a>> {
    if !stop.live(now) {
        return None;
    }
    let spec = stop.model.as_deref();
    let (candidates, matched) = stop.evidence(agent, readings);
    if stop.has_newer_evidence(&candidates, matched) {
        return None;
    }
    if let Some(read) = matched {
        return super::report::applies(agent, read.limit, model).then_some(Effect::Limit(read.limit, stop.resets_at));
    }
    // Without a match, a model-free refusal cannot identify a provider quota group.
    if agent == SessionAgent::Antigravity && spec.is_none() && readings.iter().any(|read| !read.limit.models.is_empty())
    {
        return None;
    }
    if let Some(spec) = spec {
        let same_scope = model.is_some_and(|model| {
            same_model(spec, model)
                || readings.iter().any(|read| {
                    (!read.limit.models.is_empty()
                        || (agent == SessionAgent::Claude && read.limit.label.starts_with("Weekly · ")))
                        && super::report::applies(agent, read.limit, Some(spec))
                        && super::report::applies(agent, read.limit, Some(model))
                })
        });
        if !same_scope {
            return None;
        }
    }
    Some(Effect::Login(stop.resets_at))
}

fn same_model(a: &str, b: &str) -> bool {
    crate::cycle::model_label(a).eq_ignore_ascii_case(&crate::cycle::model_label(b))
}

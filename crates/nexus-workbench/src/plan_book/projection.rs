use std::borrow::Cow;

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{PlanBook, PlanReport, replaces};
use crate::plans::{Limit, PlanSource, PlanUsage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitSource {
    Session,
    Probe,
    ProbeUndated,
}

/// One limit with the time and origin of the reading that supplied it.
pub struct LimitReading<'a> {
    pub limit: &'a Limit,
    pub at: Option<DateTime<Utc>>,
    pub source: LimitSource,
}

/// The current login details and the readings that supply its limits.
pub struct LoginReading<'a> {
    pub plan: Cow<'a, PlanUsage>,
    pub active: bool,
    pub limits: Vec<LimitReading<'a>>,
    pub cached: bool,
}

#[derive(Debug)]
pub(super) struct Snapshot {
    plan: PlanUsage,
    session: bool,
    observed_at: Option<i64>,
}

impl Snapshot {
    fn order(&self) -> (Option<i64>, Option<i64>) {
        Self::order_of(&self.plan, self.observed_at)
    }

    fn order_of(plan: &PlanUsage, observed_at: Option<i64>) -> (Option<i64>, Option<i64>) {
        let checked = plan.checked_at();
        (plan.fetched_at.or(checked).or(observed_at), checked)
    }
}

impl PlanBook {
    pub(super) fn read_snapshot(&mut self, plan: &PlanUsage) {
        self.keep_snapshot(plan, false, None);
    }

    pub(super) fn sign_out_snapshot(&mut self, plan: &PlanUsage, at: i64) {
        self.keep_snapshot(plan, false, Some(at));
    }

    pub(super) fn report_snapshot(&mut self, report: &PlanReport) {
        if let Some(plan) = report.snapshot.as_deref() {
            self.keep_snapshot(plan, true, Some(report.at));
        }
    }

    fn keep_snapshot(&mut self, plan: &PlanUsage, session: bool, observed_at: Option<i64>) {
        let fresh = Snapshot {
            plan: plan.clone(),
            session,
            observed_at,
        };
        match self
            .report_snapshots
            .iter_mut()
            .find(|last| last.plan.agent == plan.agent && last.plan.account == plan.account)
        {
            Some(last)
                if fresh.order() > last.order() || (fresh.order() == last.order() && (session || !last.session)) =>
            {
                *last = fresh
            }
            Some(_) => {}
            None => self.report_snapshots.push(fresh),
        }
    }

    /// Project each login's limits with their own freshness and origin.
    pub fn readings<'a>(&'a self, plans: &'a [PlanUsage]) -> Vec<LoginReading<'a>> {
        let mut readings: Vec<_> = plans
            .iter()
            .map(|plan| {
                let snapshot = self
                    .report_snapshots
                    .iter()
                    .find(|snapshot| snapshot.plan.agent == plan.agent && snapshot.plan.account == plan.account);
                if let Some(snapshot) = snapshot.filter(|snapshot| snapshot.order() >= Snapshot::order_of(plan, None)) {
                    return LoginReading::direct(&snapshot.plan, plan.active, snapshot.session);
                }
                let mut projected = LoginReading::direct(plan, plan.active, false);
                match self.known(plan.agent, &plan.account) {
                    Some(known) if plan.signed_in && plan.error.is_none() && known.is(plan) => {
                        let limits = known.projected_limits(false);
                        if !limits.is_empty() {
                            projected.limits = limits;
                        } else if known
                            .signed_out_at
                            .is_some_and(|at| plan.fetched_at.is_some_and(|fresh| fresh <= at))
                        {
                            projected.limits.clear();
                        }
                    }
                    _ => {}
                }
                projected
            })
            .collect();
        let listed =
            |agent, account: &Option<String>| plans.iter().any(|plan| plan.agent == agent && &plan.account == account);
        for snapshot in &self.report_snapshots {
            let plan = &snapshot.plan;
            if snapshot.session && plan.signed_in && !listed(plan.agent, &plan.account) {
                readings.push(LoginReading::direct(plan, plan.account.is_none(), true));
            }
        }
        for ((agent, account), known) in &self.logins {
            if listed(*agent, account) {
                continue;
            }
            let limits = known.projected_limits(true);
            if !limits.is_empty() {
                readings.push(LoginReading {
                    plan: Cow::Owned(PlanUsage {
                        plan: known.plan.clone(),
                        signed_in: true,
                        ..PlanUsage::signed_out(*agent, account.clone())
                    }),
                    limits,
                    cached: false,
                    active: account.is_none(),
                });
            }
        }
        readings
    }
}

impl super::Known {
    fn projected_limits(&self, session_only: bool) -> Vec<LimitReading<'_>> {
        let eligible = |value: &&super::Dated| {
            self.signed_out_at
                .is_none_or(|at| value.at.unwrap_or(value.received_at) > at)
                && self
                    .identity_at
                    .is_none_or(|at| value.at.unwrap_or(value.received_at) >= at)
        };
        if session_only && !self.session_limits.iter().any(|value| eligible(&value)) {
            return Vec::new();
        }
        let mut limits: Vec<_> = self.limits.iter().filter(eligible).collect();
        for omitted in self.session_limits.iter().filter(eligible) {
            match limits
                .iter_mut()
                .find(|current| current.limit.label == omitted.limit.label)
            {
                Some(current) if !replaces(omitted, current) => *current = omitted,
                Some(_) => {}
                None => limits.push(omitted),
            }
        }
        limits
            .into_iter()
            .map(|value| LimitReading::new(&value.limit, value.at, value.reported))
            .collect()
    }
}

impl<'a> LoginReading<'a> {
    pub(crate) fn direct(plan: &'a PlanUsage, active: bool, session: bool) -> Self {
        let cached = matches!(plan.source, PlanSource::Cached { .. });
        let limits = plan
            .limits
            .iter()
            .map(|limit| LimitReading::new(limit, plan.fetched_at, session && !cached))
            .collect();
        Self {
            plan: Cow::Borrowed(plan),
            active,
            limits,
            cached,
        }
    }
}

impl<'a> LimitReading<'a> {
    fn new(limit: &'a Limit, at: Option<i64>, session: bool) -> Self {
        let at = at.and_then(DateTime::from_timestamp_millis);
        let source = if session {
            LimitSource::Session
        } else if at.is_some() {
            LimitSource::Probe
        } else {
            LimitSource::ProbeUndated
        };
        Self { limit, at, source }
    }
}

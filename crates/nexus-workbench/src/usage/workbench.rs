use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::FutureExt;
use tokio::sync::watch;
use tokio::time::Instant;

use super::report::{ReportOptions, Stops, UsageReport, report};
use super::stops::Stop;
use super::{PlanLogin, REPORT_COOLDOWN};
use crate::event::{SessionAgent, ThreadSummary, Via};
use crate::linked::{OrchCode, OrchError};
use crate::plan_book::{PlanBook, PlanReport, ResetBoundary};
use crate::plans::PlanUsage;
use crate::store::ThreadRecord;
use crate::{Config, Emit, Result, Workbench};

const REPORT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
enum RefreshFailure {
    Timeout,
    Panic,
}

impl RefreshFailure {
    fn note(self) -> &'static str {
        match self {
            Self::Timeout => "A previous usage read timed out. This report uses the last known readings.",
            Self::Panic => "A previous usage read failed. This report uses the last known readings.",
        }
    }
}

#[derive(Default)]
pub(crate) struct Usage {
    state: Mutex<State>,
}

#[derive(Clone)]
struct ReportRead {
    deadline: Instant,
    finished: watch::Receiver<()>,
}

#[derive(Default)]
struct State {
    book: PlanBook,
    plans: Vec<PlanUsage>,
    last_host_read: Option<Instant>,
    refresh_failure: Option<RefreshFailure>,
    report_read: Option<ReportRead>,
    received: HashMap<PlanLogin, std::time::Instant>,
    stops: Stops,
}

impl Usage {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn accept(&self, plans: &[PlanUsage], started: std::time::Instant) {
        self.accept_at(plans, started, std::time::Instant::now());
    }

    fn accept_at(&self, plans: &[PlanUsage], started: std::time::Instant, received: std::time::Instant) {
        let mut state = self.state();
        state.last_host_read = Some(Instant::now());
        if plans.is_empty() {
            return;
        }
        let mut plans = plans.to_vec();
        let mut fresh = Vec::with_capacity(plans.len());
        let mut batch_received = HashMap::with_capacity(plans.len());
        for plan in &mut plans {
            let login = (plan.agent, plan.account.clone());
            let mut receipt = received;
            if state.book.excludes_probe(plan, started) {
                // Keep the login in the batch and leave rotation's raw result intact.
                if let Some(previous) = state
                    .plans
                    .iter()
                    .find(|previous| previous.agent == plan.agent && previous.account == plan.account)
                {
                    *plan = previous.clone();
                    receipt = state.received[&login];
                } else {
                    plan.clear_limit_reading();
                }
            } else {
                fresh.push(plan.clone());
            }
            batch_received.insert(login, receipt);
        }
        state.book.read_at(&fresh, received);
        state.plans = plans;
        state.received = batch_received;
        state.refresh_failure = None;
        let State { book, plans, stops, .. } = &mut *state;
        stops.forget_older_evidence(book);
        stops.clear_fetched(book, plans);
    }

    fn forget(&self, agent: SessionAgent, account: Option<String>, boundary: ResetBoundary) {
        let mut state = self.state();
        let login = (agent, account);
        if state
            .book
            .reset_boundary(login.0, &login.1)
            .is_some_and(|before| before.started >= boundary.started)
        {
            return;
        }
        state.book.forget_before(agent, &login.1, boundary);
        let State { stops, book, .. } = &mut *state;
        stops.forget_older_evidence(book);
        if let Some(received) = state.received.get(&login).copied() {
            for plan in &mut state.plans {
                if plan.agent == agent && plan.account == login.1 && boundary.follows(plan.fetched_at, received) {
                    plan.clear_limit_reading();
                }
            }
        }
    }
}

impl Workbench {
    /// Read usage for the proposed subsession, using the caller's route when it is known.
    pub async fn usage_report(
        &self,
        agent: Option<SessionAgent>,
        model: Option<&str>,
        via: Option<Via>,
    ) -> Result<UsageReport> {
        let timeout = self.refresh_usage().await;
        self.build_usage_report(agent, model, via, &self.config(), timeout)
    }

    pub(crate) async fn usage_report_for_caller(
        &self,
        caller: &str,
        agent: Option<SessionAgent>,
        model: Option<&str>,
    ) -> std::result::Result<UsageReport, OrchError> {
        self.orchestrating_parent(caller)?;
        let timeout = self.refresh_usage().await;
        let (parent, config) = self.orchestrating_parent_with_config(caller)?;
        let report = self
            .build_usage_report(agent, model, Some(parent.summary.via), &config, timeout)
            .map_err(|_| OrchError::new(OrchCode::Failed, "Could not read plan usage."))?;
        self.orchestrating_parent(caller)?;
        Ok(report)
    }

    pub(crate) fn account_known_signed_out(&self, agent: SessionAgent, account: &Option<String>) -> bool {
        self.inner.usage.state().plans.iter().any(|plan| {
            plan.agent == agent
                && plan.account == *account
                && plan.no_reading == Some(crate::plans::NoReading::SignedOut)
        })
    }

    fn build_usage_report(
        &self,
        agent: Option<SessionAgent>,
        model: Option<&str>,
        via: Option<Via>,
        config: &Config,
        timeout: Option<RefreshFailure>,
    ) -> Result<UsageReport> {
        let now = Utc::now();
        let threads = self.reader().threads(&config.scope)?;
        let scope_threads: HashSet<_> = threads.iter().map(|thread| thread.summary.id.as_str()).collect();
        let mut stops = self.plan_stops(&threads, now)?;
        let active: Vec<_> = SessionAgent::ALL
            .into_iter()
            .filter(|agent| crate::harness::harness(*agent).accounts().is_some())
            .filter_map(|agent| {
                let rotation = self.rotation_of(agent)?;
                Some((agent, rotation.choose_for(&rotation.active, false, model)))
            })
            .collect();
        let state = self.inner.usage.state();
        stops.forget_older_evidence(&state.book);
        stops.prefer_recorded(&state.stops, &scope_threads);
        let mut readings = state.book.readings(&state.plans);
        for reading in &mut readings {
            if let Some((_, account)) = active.iter().find(|(agent, _)| *agent == reading.plan.agent) {
                reading.active = *account == reading.plan.account;
            }
        }
        let mut report = report(
            &readings,
            now,
            ReportOptions {
                agent,
                model,
                via,
                subsessions: config.subsession_agents,
                inventory: None,
                stops: &stops,
            },
        );
        if let Some(failure) = timeout.or(state.refresh_failure) {
            report.add_note(failure.note());
        }
        Ok(report)
    }

    fn plan_stops(&self, threads: &[ThreadRecord], now: DateTime<Utc>) -> Result<Stops> {
        let mut stops = Stops::new();
        for thread in threads {
            let summary = &thread.summary;
            if summary.via != Via::Subscription || summary.provider.is_some() {
                continue;
            }
            let Some(saved) = crate::limit_stop::shown(summary.limited, summary.status) else {
                continue;
            };
            let Some(resets_at) = saved.resets_at.and_then(DateTime::from_timestamp_millis) else {
                continue;
            };
            let login = (summary.agent, summary.account.clone());
            let ended = self.reader().last_turn_ends(&summary.id)?;
            let at = ended.first().map(|turn| turn.at);
            let stop = Stop {
                at: at.and_then(DateTime::from_timestamp_millis),
                resets_at: Some(resets_at),
                model: specific_model(summary.model.clone()),
                window_label: None,
                thread: Some(summary.id.clone()),
                cleared: false,
            };
            if stop.live(now) {
                stops.record(login, stop, now);
            }
        }
        Ok(stops)
    }

    pub(crate) fn record_plan_refusal(
        &self,
        summary: &ThreadSummary,
        model: Option<String>,
        at: i64,
        resets_at: Option<i64>,
    ) {
        let mut state = self.inner.usage.state();
        let agent = summary.agent;
        let login = (agent, summary.account.clone());
        let Some(time) = DateTime::from_timestamp_millis(at) else {
            return;
        };
        if state
            .book
            .refusal_cutoff(login.0, &login.1)
            .is_none_or(|cutoff| at > cutoff)
        {
            let mut stop = Stop {
                at: Some(time),
                resets_at: resets_at.and_then(DateTime::from_timestamp_millis),
                model: specific_model(model),
                window_label: None,
                thread: Some(summary.id.clone()),
                cleared: false,
            };
            let readings = state.book.readings(&state.plans);
            if let Some(reading) = readings
                .iter()
                .find(|reading| reading.plan.agent == agent && reading.plan.account == login.1)
            {
                stop.bind(agent, &reading.limits);
            }
            state.stops.record(login, stop, time);
        }
    }

    /// Forget a login after its banked reset cleared the current usage window.
    pub fn forget_plan_usage(&self, agent: SessionAgent, account: Option<String>) {
        self.forget_plan_usage_before(agent, account, ResetBoundary::capture());
    }

    /// Mark the reset boundary before this login's next reading can arrive.
    pub fn begin_plan_usage_reset(&self, agent: SessionAgent, account: &Option<String>) -> ResetBoundary {
        let mut state = self.inner.usage.state();
        let boundary = ResetBoundary::capture();
        state.book.begin_reset(agent, account, boundary);
        boundary
    }

    pub fn cancel_plan_usage_reset(&self, agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
        self.inner.usage.state().book.cancel_reset(agent, account, boundary);
    }

    /// Forget evidence older than the start of a successful reset request.
    pub fn forget_plan_usage_before(&self, agent: SessionAgent, account: Option<String>, boundary: ResetBoundary) {
        self.inner.usage.forget(agent, account, boundary);
    }

    pub(crate) fn report_plan(&self, report: PlanReport) {
        {
            let mut state = self.inner.usage.state();
            let State { book, plans, stops, .. } = &mut *state;
            book.reported(&report);
            stops.clear_fetched(book, plans);
        }
        self.inner.host.emit(Emit::Plan(report));
    }

    /// Rotation still receives each host read at its existing call sites.
    pub(crate) async fn read_plans_for_rotation(&self) -> Vec<PlanUsage> {
        let started = std::time::Instant::now();
        let plans = self.inner.host.plans().await;
        self.inner.usage.accept(&plans, started);
        plans
    }

    async fn refresh_usage(&self) -> Option<RefreshFailure> {
        let mut read = self.report_read()?;
        tokio::time::timeout_at(read.deadline, read.finished.changed())
            .await
            .is_err()
            .then_some(RefreshFailure::Timeout)
    }

    fn report_read(&self) -> Option<ReportRead> {
        let mut state = self.inner.usage.state();
        if let Some(read) = &state.report_read {
            return Some(read.clone());
        }
        if state.last_host_read.is_some_and(|at| at.elapsed() < REPORT_COOLDOWN) {
            return None;
        }
        let deadline = Instant::now() + REPORT_TIMEOUT;
        let (finished, wait) = watch::channel(());
        let read = ReportRead {
            deadline,
            finished: wait,
        };
        state.report_read = Some(read.clone());
        let workbench = self.clone();
        nexus_task::spawn(async move {
            workbench.complete_report_read(deadline).await;
            finished.send_replace(());
        });
        Some(read)
    }

    async fn complete_report_read(&self, deadline: Instant) {
        // The host can start blocking work. Keep polling it after callers run out of time.
        let refresh = async {
            let started = std::time::Instant::now();
            let plans = super::host_reader::read_usage_plans(|| self.inner.host.plans_for_usage_report()).await;
            self.inner.usage.accept(&plans, started);
        };
        let mut read = std::pin::pin!(AssertUnwindSafe(refresh).catch_unwind());
        let result = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => {
                // Record the missed deadline even if an empty reply is ready at the same time.
                {
                    let mut state = self.inner.usage.state();
                    state.last_host_read = state.last_host_read.max(Some(deadline));
                    state.refresh_failure = Some(RefreshFailure::Timeout);
                }
                read.await
            },
            result = &mut read => result,
        };
        let mut state = self.inner.usage.state();
        if result.is_err() {
            state.last_host_read = Some(Instant::now());
            state.refresh_failure = Some(RefreshFailure::Panic);
        }
        state.report_read = None;
    }
}

fn specific_model(model: Option<String>) -> Option<String> {
    model.filter(|model| !nexus_client::agents::is_auto_name(Some(model)))
}

#[cfg(test)]
#[path = "workbench_tests.rs"]
mod tests;

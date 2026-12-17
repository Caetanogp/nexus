//! Forwarding (README, Forwarding). It keeps its own queue and lock, so a slow Gateway call here never holds the upload
//! pass ([`super::Coordinator`]).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use super::{Identity, MAX_RETRY, MAX_THREADS};
use crate::Workbench;

/// How often the forwarding loop looks for work. A pass with nothing planned or due sends nothing.
pub(super) const TICK: Duration = Duration::from_secs(1);
/// A plan or a batch may take this long.
const TIMEOUT: Duration = Duration::from_secs(30);
/// The first wait after a failure. Each failure doubles it, up to [`MAX_RETRY`].
const FIRST_RETRY: Duration = Duration::from_secs(2);

/// Whether this process forwards other devices' keys: `NEXUS_FORWARD_SESSION_KEYS` is `on`, `1` or `true`. Off by
/// default (README, Forwarding, When it is safe).
pub fn forwarding_by_env() -> bool {
    std::env::var("NEXUS_FORWARD_SESSION_KEYS")
        .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true"))
}

#[derive(Default)]
pub(crate) struct Forwarding {
    /// The backend's [`super::Backend::holders_gained`] the last plan was made for: one plan per gain.
    planned: Option<(Identity, u64)>,
    /// Failures of the plan in a row, and when it may be tried again.
    plan_retry: Option<(u32, Instant)>,
    /// The planned threads not tried yet, the newest first.
    queue: VecDeque<String>,
    /// Threads whose forwarding failed: failures in a row, and when they go again.
    pub(super) retry: HashMap<String, (u32, Instant)>,
}

fn backoff(failures: u32) -> Duration {
    FIRST_RETRY.saturating_mul(1 << failures.min(20)).min(MAX_RETRY)
}

impl Workbench {
    /// One forwarding pass: a plan when a trusted device joined since the last one ([`super::Backend::forwardable`]),
    /// then up to [`MAX_THREADS`] planned or failed threads that are due ([`super::Backend::forward_keys`]). A failed
    /// thread waits, then goes again.
    pub(crate) async fn forward_keys_once(&self) {
        let Some(backend) = self.inner.host.session_sync() else {
            return;
        };
        if !self.persistent() || !self.sync_current(backend.as_ref()) {
            return;
        }
        let mut forwarding = self.inner.session_forwarding.lock().await;
        let gained = Some((backend.identity().clone(), backend.holders_gained()));
        if gained != forwarding.planned && forwarding.plan_retry.is_none_or(|(_, due)| due <= Instant::now()) {
            match tokio::time::timeout(TIMEOUT, backend.forwardable()).await {
                Ok(Ok(threads)) => {
                    forwarding.planned = gained;
                    forwarding.plan_retry = None;
                    forwarding.retry.clear();
                    forwarding.queue = threads.into();
                }
                _ => {
                    let failures = forwarding.plan_retry.map_or(0, |(failures, _)| failures);
                    forwarding.plan_retry = Some((failures.saturating_add(1), Instant::now() + backoff(failures)));
                }
            }
        }
        let now = Instant::now();
        let mut batch: Vec<String> = forwarding
            .retry
            .iter()
            .filter(|(_, (_, due))| *due <= now)
            .map(|(thread, _)| thread.clone())
            .take(MAX_THREADS)
            .collect();
        while batch.len() < MAX_THREADS
            && let Some(thread) = forwarding.queue.pop_front()
        {
            if !batch.contains(&thread) {
                batch.push(thread);
            }
        }
        if batch.is_empty() {
            return;
        }
        let failed = match tokio::time::timeout(TIMEOUT, backend.forward_keys(&batch)).await {
            Ok(Ok(failed)) => failed,
            _ => batch.clone(),
        };
        for thread in batch {
            if failed.contains(&thread) {
                let failures = forwarding.retry.get(&thread).map_or(0, |(failures, _)| *failures);
                let due = Instant::now() + backoff(failures);
                forwarding.retry.insert(thread, (failures.saturating_add(1), due));
            } else {
                forwarding.retry.remove(&thread);
            }
        }
    }
}

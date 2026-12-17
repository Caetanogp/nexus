use std::time::Instant;

use super::{Known, PlanBook};
use crate::event::SessionAgent;
use crate::plans::PlanUsage;

/// The start of a reset request. Agent timestamps use epoch milliseconds.
/// Local ordering also needs a monotonic clock for undated reads.
#[derive(Clone, Copy, Debug)]
pub struct ResetBoundary {
    pub(crate) at: i64,
    pub(crate) started: Instant,
}

impl ResetBoundary {
    pub fn capture() -> Self {
        Self {
            at: crate::now_ms(),
            started: Instant::now(),
        }
    }

    pub fn follows(self, fetched_at: Option<i64>, received: Instant) -> bool {
        fetched_at.map_or(received < self.started, |at| at <= self.at)
    }
}

impl PlanBook {
    /// Keep the evidence that can survive a reset while the request runs.
    ///
    /// An undated probe can lose to a high reading from before the reset.
    /// Apply the same merge rules to the surviving limits as each reading arrives.
    /// Receipt time cannot tell when the provider fetched an undated result.
    /// Keep those arrivals while the reset request is in progress.
    pub fn begin_reset(&mut self, agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
        let mut after = self.known(agent, account).cloned().unwrap_or_default();
        after.discard_before(boundary);
        if let Some(pending) = self.pending_reset_mut(agent, account) {
            *pending = after;
        } else {
            self.pending_resets.push(((agent, account.clone()), after));
        }
    }

    /// Discard the evidence set prepared for a failed reset request.
    pub fn cancel_reset(&mut self, agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
        self.take_pending_reset(agent, account, boundary);
    }

    /// Adopt the evidence received after the successful reset request began.
    pub fn forget_before(&mut self, agent: SessionAgent, account: &Option<String>, boundary: ResetBoundary) {
        let pending = self.take_pending_reset(agent, account, boundary);
        let known = self.known_mut(agent, account);
        if known.reset.is_some_and(|reset| reset.started >= boundary.started) {
            return;
        }
        if let Some(pending) = pending {
            *known = pending;
        } else {
            known.discard_before(boundary);
        }
        self.changes += 1;
    }

    fn take_pending_reset(
        &mut self,
        agent: SessionAgent,
        account: &Option<String>,
        boundary: ResetBoundary,
    ) -> Option<Known> {
        let index = self.pending_resets.iter().position(|((each, its), known)| {
            *each == agent && its == account && known.reset.is_some_and(|reset| reset.started == boundary.started)
        })?;
        Some(self.pending_resets.swap_remove(index).1)
    }

    pub(super) fn pending_reset_mut(&mut self, agent: SessionAgent, account: &Option<String>) -> Option<&mut Known> {
        self.pending_resets
            .iter_mut()
            .find_map(|((each, its), known)| (*each == agent && its == account).then_some(known))
    }

    pub(crate) fn reset_boundary(&self, agent: SessionAgent, account: &Option<String>) -> Option<ResetBoundary> {
        self.known(agent, account)?.reset
    }

    /// A pending probe can finish after the reset with evidence from before it.
    pub fn excludes_probe(&self, plan: &PlanUsage, started: Instant) -> bool {
        self.reset_boundary(plan.agent, &plan.account)
            .is_some_and(|reset| reset.follows(plan.fetched_at, started))
    }
}

impl Known {
    fn discard_before(&mut self, boundary: ResetBoundary) {
        self.reset = Some(boundary);
        self.limits.retain(|value| !boundary.follows(value.at, value.received));
        self.session_limits
            .retain(|value| !boundary.follows(value.at, value.received));
    }
}

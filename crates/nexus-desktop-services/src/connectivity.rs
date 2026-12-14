//! Whether Gateway can be reached at all (for the Shell's one offline strip). The app has no network monitor and
//! asks nothing extra: every Gateway client already carries the revoked-build observer (`services/revoked.rs`), which also
//! reports here. A call that ends before Gateway answers (connection refused, no route, reset) is a failure; any answer
//! at all, whatever its status, is proof Gateway is reachable and clears it. A timeout is not a failure: a slow Gateway
//! causes those too.
//!
//! One failed call must not flash the strip (a request cancelled by a network change, a server restarting), so the
//! app is offline only once [`MIN_FAILURES`] calls in a row failed and the first of them is [`DEBOUNCE`] old. The
//! rule is [`Tracker`], a pure value; the process keeps one, and `workspace/offline_strip.rs` shows it.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Whether the offline strip and its signal are on in this process: the switch says `on`. Unset or anything else: off,
/// and the app behaves as it did before this file.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::config::offline_strip_is_on())
}

/// How long calls must have kept failing before the app says it is offline.
pub const DEBOUNCE: Duration = Duration::from_secs(4);

/// How many calls in a row must fail first.
pub const MIN_FAILURES: u32 = 2;

/// Calls failing since the last answer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tracker {
    failures: u32,
    since: Option<Instant>,
}

impl Tracker {
    /// A call failed to reach Gateway at `now`.
    pub fn failed(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        self.since.get_or_insert(now);
    }

    /// Gateway answered. True when that ended a run of failures.
    pub fn answered(&mut self) -> bool {
        let ended = self.failures > 0;
        *self = Tracker::default();
        ended
    }

    /// Whether the app is offline at `now`.
    pub fn offline(&self, now: Instant) -> bool {
        self.failures >= MIN_FAILURES && self.since.is_some_and(|since| now.duration_since(since) >= DEBOUNCE)
    }

    /// When to look again with no new call: the wait until failures that are enough in number become old enough.
    /// `None` when nothing changes by itself (no failures, too few, or already offline).
    pub fn next_check(&self, now: Instant) -> Option<Duration> {
        let since = self.since?;
        if self.failures < MIN_FAILURES {
            return None;
        }
        DEBOUNCE
            .checked_sub(now.duration_since(since))
            .filter(|wait| !wait.is_zero())
    }
}

struct Shared {
    tracker: Mutex<Tracker>,
    /// Counts every change worth a second look, for a window to wait on.
    changes: tokio::sync::watch::Sender<u64>,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| Shared {
        tracker: Mutex::new(Tracker::default()),
        changes: tokio::sync::watch::Sender::new(0),
    })
}

fn bump() {
    shared().changes.send_modify(|count| *count = count.wrapping_add(1));
}

/// A Gateway call failed before Gateway answered.
pub fn failed() {
    if !enabled() {
        return;
    }
    if let Ok(mut tracker) = shared().tracker.lock() {
        tracker.failed(Instant::now());
    }
    bump();
}

/// Gateway answered a call.
pub fn answered() {
    if !enabled() {
        return;
    }
    let ended = shared().tracker.lock().is_ok_and(|mut tracker| tracker.answered());
    if ended {
        bump();
    }
}

/// The state now, and how long until it could change on its own.
pub fn now() -> (bool, Option<Duration>) {
    let at = Instant::now();
    shared()
        .tracker
        .lock()
        .map(|tracker| (tracker.offline(at), tracker.next_check(at)))
        .unwrap_or((false, None))
}

/// Changes as they land.
pub fn subscribe() -> tokio::sync::watch::Receiver<u64> {
    shared().changes.subscribe()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(base: Instant, s: u64) -> Instant {
        base + Duration::from_secs(s)
    }

    #[test]
    fn one_failure_never_shows_offline() {
        let t0 = Instant::now();
        let mut tracker = Tracker::default();
        tracker.failed(t0);
        assert!(!tracker.offline(secs(t0, 0)));
        assert!(!tracker.offline(secs(t0, 600)));
        assert_eq!(tracker.next_check(t0), None);
    }

    #[test]
    fn failures_must_last_the_debounce() {
        let t0 = Instant::now();
        let mut tracker = Tracker::default();
        tracker.failed(t0);
        tracker.failed(secs(t0, 1));
        assert!(!tracker.offline(secs(t0, 3)));
        assert_eq!(tracker.next_check(secs(t0, 3)), Some(Duration::from_secs(1)));
        assert!(tracker.offline(secs(t0, 4)));
        assert_eq!(tracker.next_check(secs(t0, 4)), None);
    }

    #[test]
    fn an_answer_clears_at_once_and_restarts_the_count() {
        let t0 = Instant::now();
        let mut tracker = Tracker::default();
        tracker.failed(t0);
        tracker.failed(secs(t0, 1));
        assert!(tracker.offline(secs(t0, 10)));
        assert!(tracker.answered());
        assert!(!tracker.offline(secs(t0, 10)));
        assert!(!tracker.answered());
        // A failure after the answer starts a new run: it is not old enough on its own.
        tracker.failed(secs(t0, 11));
        assert!(!tracker.offline(secs(t0, 20)));
    }
}

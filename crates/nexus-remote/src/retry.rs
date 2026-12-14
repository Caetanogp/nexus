//! When the app tries again by itself, and how long it waits: the same policy as the web change.
//!
//! - **An unreachable machine** tries again with no cap while the app runs. [`crate::machine::Backoff`] ramps 1, 2,
//!   4 … seconds up to [`MACHINE_RETRY_SECONDS`], then stays there. The view says "Can't reach the machine. Retrying
//!   in N s" and offers "Try now" ([`crate::machine::Remote::reconnect`]).
//! - **A busy model** (HTTP 429 or 529, or the code `overloaded`) is sent [`BUSY_MODEL_TRIES`] times in all. Between
//!   tries it waits [`BUSY_MODEL_BACKOFF_SECONDS`], or the answer's `Retry-After` when it has one (at most
//!   [`BUSY_MODEL_MAX_WAIT_SECONDS`]). Then it gives up, and the view shows its error with "Try again". Only a read, a
//!   stream resume or a send that carries an `Idempotency-Key` retries: Gateway releases a key on any 429 or 5xx, so
//!   the same key is safe to send again. An unkeyed send is never sent again by itself.
//!
//! Both follow one state machine, [`Retry`]:
//!
//! ```text
//! Idle ──send──▶ Retrying ──answered──▶ Connected
//!                 │    ▲
//!         failed  │    │ timer, or Try now
//!                 ▼    │
//!               Waiting(n)
//! Retrying ──fifth busy try, or an error waiting cannot fix──▶ GaveUp ──Try again──▶ Retrying
//! ```
//!
//! A machine never gives up on a failure that heals; it gives up only on one that does not
//! ([`crate::machine::heals`]). [`crate::machine::Remote::retry_state`] reads its status this way.

use std::time::Duration;

/// The longest wait between two tries to reach a machine, in seconds: its steady retry interval.
pub const MACHINE_RETRY_SECONDS: u64 = 30;

/// How many times a send to a busy model goes out, the first one included.
pub const BUSY_MODEL_TRIES: u32 = 5;

/// The waits after the first, second, third and fourth busy answers, in seconds.
pub const BUSY_MODEL_BACKOFF_SECONDS: [u64; 4] = [2, 4, 8, 16];

/// The longest `Retry-After` a busy model's retry honours, in seconds.
pub const BUSY_MODEL_MAX_WAIT_SECONDS: u64 = 60;

/// Where a retried call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Retry {
    /// Nothing sent yet.
    #[default]
    Idle,
    /// Failed; the next try goes in this many seconds, or at once on "Try now".
    Waiting(u64),
    /// A try is on its way.
    Retrying,
    /// The try was answered.
    Connected,
    /// No more tries until "Try again".
    GaveUp,
}

/// Whether an answer says the model is busy: HTTP 429 or 529, or the code `overloaded`.
pub fn busy_model(status: u16, code: Option<&str>) -> bool {
    matches!(status, 429 | 529) || code == Some("overloaded")
}

/// One send's tries at a busy model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BusyModel {
    state: Retry,
    /// Tries sent since the last [`Retry::Idle`], [`Retry::Connected`] or [`Retry::GaveUp`].
    tries: u32,
}

impl BusyModel {
    pub fn state(&self) -> Retry {
        self.state
    }

    /// A try goes out: Idle → Retrying (the first), Waiting → Retrying (its timer, or Try now), GaveUp → Retrying (Try
    /// again, which starts the count over). Connected → Retrying is the next send, counted afresh too.
    pub fn send(&mut self) {
        match self.state {
            Retry::Idle | Retry::Connected | Retry::GaveUp => self.tries = 1,
            Retry::Waiting(_) | Retry::Retrying => self.tries += 1,
        }
        self.state = Retry::Retrying;
    }

    /// The model was busy: Retrying → Waiting(n), with the wait to sleep; or → GaveUp after the last try (None).
    /// `retry_after` is the answer's `Retry-After`, in seconds.
    pub fn busy(&mut self, retry_after: Option<u64>) -> Option<Duration> {
        let next = (self.tries as usize)
            .checked_sub(1)
            .and_then(|i| BUSY_MODEL_BACKOFF_SECONDS.get(i));
        match (self.tries < BUSY_MODEL_TRIES, next) {
            (true, Some(&backoff)) => {
                let wait = retry_after.map_or(backoff, |seconds| seconds.min(BUSY_MODEL_MAX_WAIT_SECONDS));
                self.state = Retry::Waiting(wait);
                Some(Duration::from_secs(wait))
            }
            _ => {
                self.state = Retry::GaveUp;
                None
            }
        }
    }

    /// Any other failure: Retrying → GaveUp. Waiting will not fix it.
    pub fn failed(&mut self) {
        self.state = Retry::GaveUp;
    }

    /// Retrying → Connected.
    pub fn answered(&mut self) {
        self.state = Retry::Connected;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_to_retrying_on_the_first_send() {
        let mut busy = BusyModel::default();
        assert_eq!(busy.state(), Retry::Idle);
        busy.send();
        assert_eq!(busy.state(), Retry::Retrying);
    }

    #[test]
    fn retrying_to_waiting_on_a_busy_answer() {
        let mut busy = BusyModel::default();
        busy.send();
        assert_eq!(busy.busy(None), Some(Duration::from_secs(2)));
        assert_eq!(busy.state(), Retry::Waiting(2));
    }

    #[test]
    fn waiting_to_retrying_on_the_timer_or_try_now() {
        let mut busy = BusyModel::default();
        busy.send();
        busy.busy(None);
        busy.send();
        assert_eq!(busy.state(), Retry::Retrying);
    }

    #[test]
    fn retrying_to_connected_on_an_answer() {
        let mut busy = BusyModel::default();
        busy.send();
        busy.answered();
        assert_eq!(busy.state(), Retry::Connected);
    }

    #[test]
    fn gives_up_after_the_fifth_busy_try_waiting_2_4_8_16() {
        let mut busy = BusyModel::default();
        let mut waits = Vec::new();
        for _ in 0..BUSY_MODEL_TRIES {
            busy.send();
            if let Some(wait) = busy.busy(None) {
                waits.push(wait.as_secs());
            }
        }
        assert_eq!(waits, BUSY_MODEL_BACKOFF_SECONDS);
        assert_eq!(busy.state(), Retry::GaveUp);
    }

    #[test]
    fn retrying_to_gave_up_on_an_error_waiting_cannot_fix() {
        let mut busy = BusyModel::default();
        busy.send();
        busy.failed();
        assert_eq!(busy.state(), Retry::GaveUp);
    }

    #[test]
    fn gave_up_to_retrying_on_try_again_with_a_fresh_count() {
        let mut busy = BusyModel::default();
        for _ in 0..BUSY_MODEL_TRIES {
            busy.send();
            busy.busy(None);
        }
        busy.send();
        assert_eq!(busy.state(), Retry::Retrying);
        assert_eq!(busy.busy(None), Some(Duration::from_secs(2)), "the count starts over");
    }

    #[test]
    fn honours_retry_after_up_to_a_minute() {
        let mut busy = BusyModel::default();
        busy.send();
        assert_eq!(busy.busy(Some(7)), Some(Duration::from_secs(7)));
        busy.send();
        assert_eq!(
            busy.busy(Some(600)),
            Some(Duration::from_secs(BUSY_MODEL_MAX_WAIT_SECONDS))
        );
    }

    #[test]
    fn says_which_answers_are_a_busy_model() {
        assert!(busy_model(429, None));
        assert!(busy_model(529, None));
        assert!(busy_model(503, Some("overloaded")));
        assert!(!busy_model(503, None));
        assert!(!busy_model(500, Some("internal")));
        assert!(!busy_model(402, Some("budget_exceeded")));
    }
}

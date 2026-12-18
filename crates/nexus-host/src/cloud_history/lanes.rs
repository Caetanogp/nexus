//! Each thread's own wait after a call about it failed, so one thread that keeps failing holds no other thread back.
//! The wait doubles from [`FIRST_BACKOFF`] to [`MOST_BACKOFF`] on each failure in a row, and a success clears it.

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;

use super::{FIRST_BACKOFF, MOST_BACKOFF};

#[derive(Default)]
pub(super) struct Lanes(HashMap<String, Lane>);

struct Lane {
    /// The thread is not tried again before this time.
    until: Instant,
    /// The wait after the next failure.
    next: Duration,
}

impl Lanes {
    /// Whether the thread may be tried now.
    pub(super) fn due(&self, id: &str, now: Instant) -> bool {
        self.0.get(id).is_none_or(|lane| lane.until <= now)
    }

    /// Makes the thread wait. True for the first failure in a row, so the log says it once.
    pub(super) fn failed(&mut self, id: &str, now: Instant) -> bool {
        match self.0.get_mut(id) {
            Some(lane) => {
                lane.until = now + lane.next;
                lane.next = (lane.next * 2).min(MOST_BACKOFF);
                false
            }
            None => {
                self.0.insert(
                    id.to_string(),
                    Lane {
                        until: now + FIRST_BACKOFF,
                        next: (FIRST_BACKOFF * 2).min(MOST_BACKOFF),
                    },
                );
                true
            }
        }
    }

    pub(super) fn succeeded(&mut self, id: &str) {
        self.0.remove(id);
    }
}

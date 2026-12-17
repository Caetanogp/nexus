//! Preserve draft boundaries skipped by the durable transcript cursor.

use std::collections::HashMap;
use std::ops::RangeInclusive;

#[derive(Default)]
pub(super) struct ReplayDrafts(HashMap<String, RangeInclusive<i64>>);

impl ReplayDrafts {
    pub(super) fn read_through(&mut self, thread: &str, previous: i64, through: i64) {
        if through <= previous {
            return;
        }
        let from = self.0.get(thread).map_or(previous + 1, |pending| *pending.start());
        self.0.insert(thread.to_owned(), from..=through);
    }

    pub(super) fn original_position(&mut self, thread: &str, seq: i64) -> bool {
        let Some(pending) = self.0.get_mut(thread) else {
            return false;
        };
        if seq < *pending.start() {
            return false;
        }
        let replayed = pending.contains(&seq);
        // Live rows arrive in sequence order. Consume each skipped position at most once.
        if seq >= *pending.end() {
            self.0.remove(thread);
        } else {
            *pending = seq + 1..=*pending.end();
        }
        replayed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_read_extends_the_range_without_reviving_consumed_positions() {
        let mut replay = ReplayDrafts::default();
        replay.read_through("thread", 8, 12);
        assert!(replay.original_position("thread", 10));
        replay.read_through("thread", 12, 16);
        assert!(!replay.original_position("thread", 10));
        assert!(replay.original_position("thread", 15));
        assert!(!replay.original_position("thread", 17));
        assert!(!replay.original_position("thread", 16));
        assert!(replay.0.is_empty());
    }
}

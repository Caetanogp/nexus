//! Durable transcript progress and the position reached by live pushes.

use std::{collections::HashMap, ops::RangeInclusive};

#[derive(Default)]
pub(super) struct Transcript(HashMap<String, Cursor>);

#[derive(Default)]
struct Cursor {
    /// Start of the initial history window. Rows before it can be read separately.
    history_start: i64,
    /// Last consecutive row reached from the initial history window.
    durable_through: i64,
    /// The last original row processed on this connection.
    wire_through: i64,
    /// Applied ranges outside the durable prefix that a push can still encounter.
    applied: Vec<RangeInclusive<i64>>,
}

impl Cursor {
    fn apply(&mut self, first: i64, last: i64) {
        let older_first = first.max(self.wire_through.saturating_add(1));
        let older_last = last.min(self.history_start.saturating_sub(1));
        if older_first <= older_last {
            let older = self.merge_applied(older_first, older_last);
            self.applied.push(older);
        }

        let next = self.durable_through.saturating_add(1);
        let first = first.max(next);
        if first > last {
            return;
        }
        let rows = self.merge_applied(first, last);
        if *rows.start() == next {
            self.durable_through = *rows.end();
        } else {
            self.applied.push(rows);
        }
    }

    fn merge_applied(&mut self, mut first: i64, mut last: i64) -> RangeInclusive<i64> {
        self.applied.retain(|rows| {
            if *rows.end() < first.saturating_sub(1) || *rows.start() > last.saturating_add(1) {
                return true;
            }
            first = first.min(*rows.start());
            last = last.max(*rows.end());
            false
        });
        first..=last
    }

    fn has_applied(&self, seq: i64) -> bool {
        (self.history_start <= seq && seq <= self.durable_through)
            || self.applied.iter().any(|rows| rows.contains(&seq))
    }
}

pub(super) enum Source {
    CatchUp,
    Wire,
}

pub(super) enum Delivery {
    Push,
    Retire,
    Skip,
}

impl Transcript {
    pub(super) fn holds(&self, thread: &str) -> bool {
        self.0.contains_key(thread)
    }

    pub(super) fn cursors(&self) -> Vec<(String, i64)> {
        self.0
            .iter()
            .map(|(thread, cursor)| (thread.clone(), cursor.durable_through))
            .collect()
    }

    pub(super) fn forget(&mut self, thread: &str) {
        self.0.remove(thread);
    }

    pub(super) fn begin_connection(&mut self) {
        for cursor in self.0.values_mut() {
            // The old queue is gone. Sparse applied rows still sit beyond the next catch-up cursor.
            cursor.wire_through = cursor.durable_through;
            cursor.applied.retain(|rows| *rows.end() > cursor.durable_through);
        }
    }

    pub(super) fn read_page(&mut self, thread: &str, rows: Option<(i64, i64)>) {
        let cursor = self.0.entry(thread.to_owned()).or_default();
        if let Some((first, last)) = rows {
            if cursor.durable_through == 0 {
                cursor.history_start = first;
                cursor.durable_through = first.saturating_sub(1);
                cursor.applied.retain(|rows| *rows.end() >= first);
            }
            cursor.apply(first, last);
        }
    }

    pub(super) fn observe(&mut self, thread: &str, seq: i64, source: Source) -> Delivery {
        let cursor = self.0.entry(thread.to_owned()).or_default();
        if seq <= cursor.wire_through {
            return Delivery::Skip;
        }
        let applied = cursor.has_applied(seq);
        match source {
            Source::CatchUp if applied => Delivery::Skip,
            Source::CatchUp => {
                cursor.apply(seq, seq);
                Delivery::Push
            }
            Source::Wire => {
                cursor.wire_through = seq;
                cursor
                    .applied
                    .retain(|rows| *rows.end() >= cursor.history_start || *rows.end() > seq);
                if applied {
                    return Delivery::Retire;
                }
                cursor.apply(seq, seq);
                Delivery::Push
            }
        }
    }
}

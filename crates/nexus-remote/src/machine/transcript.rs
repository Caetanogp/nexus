//! Durable transcript progress and the position reached by live pushes.

use std::{collections::HashMap, ops::RangeInclusive};

#[derive(Default)]
pub(super) struct Transcript(HashMap<String, Cursor>);

#[derive(Default)]
struct Cursor {
    /// The last row already delivered or held by a read.
    durable_through: i64,
    /// The last original row processed on this connection.
    wire_through: i64,
    /// Applied rows the live queue has not reached yet.
    applied: Vec<RangeInclusive<i64>>,
}

impl Cursor {
    fn apply(&mut self, mut first: i64, mut last: i64) {
        self.durable_through = self.durable_through.max(last);
        first = first.max(self.wire_through.saturating_add(1));
        if first > last {
            return;
        }
        self.applied.retain(|rows| {
            if *rows.end() < first.saturating_sub(1) || *rows.start() > last.saturating_add(1) {
                return true;
            }
            first = first.min(*rows.start());
            last = last.max(*rows.end());
            false
        });
        self.applied.push(first..=last);
    }

    fn has_applied(&self, seq: i64) -> bool {
        self.applied.iter().any(|rows| rows.contains(&seq))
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
            // The old connection's queue is gone. Only new reads can overtake this connection.
            cursor.wire_through = cursor.durable_through;
            cursor.applied.clear();
        }
    }

    pub(super) fn read_page(&mut self, thread: &str, rows: Option<(i64, i64)>) {
        let cursor = self.0.entry(thread.to_owned()).or_default();
        if let Some((first, last)) = rows {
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
                cursor.applied.retain(|rows| *rows.end() > seq);
                if applied {
                    return Delivery::Retire;
                }
                cursor.durable_through = cursor.durable_through.max(seq);
                Delivery::Push
            }
        }
    }
}

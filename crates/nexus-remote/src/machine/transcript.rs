//! Durable transcript progress and the position reached by live pushes.

use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Transcript(HashMap<String, Cursor>);

#[derive(Default)]
struct Cursor {
    /// The last row already delivered or held by a read.
    durable_through: i64,
    /// The last original row processed on this connection.
    wire_through: i64,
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
        }
    }

    pub(super) fn read_through(&mut self, thread: &str, seq: i64) -> bool {
        let cursor = self.0.entry(thread.to_owned()).or_default();
        let advanced = seq > cursor.durable_through;
        cursor.durable_through = cursor.durable_through.max(seq);
        advanced
    }

    pub(super) fn observe(&mut self, thread: &str, seq: i64, source: Source) -> Delivery {
        match source {
            Source::CatchUp => {
                if self.read_through(thread, seq) {
                    Delivery::Push
                } else {
                    Delivery::Skip
                }
            }
            Source::Wire => {
                let cursor = self.0.entry(thread.to_owned()).or_default();
                if seq <= cursor.wire_through {
                    return Delivery::Skip;
                }
                cursor.wire_through = seq;
                if seq <= cursor.durable_through {
                    return Delivery::Retire;
                }
                cursor.durable_through = seq;
                Delivery::Push
            }
        }
    }
}

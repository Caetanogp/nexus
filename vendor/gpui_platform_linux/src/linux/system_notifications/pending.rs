//! Nexus: Keep late Notify replies and signals that precede their ids.

use std::{collections::VecDeque, num::NonZeroU32};

use ashpd::zbus::names::OwnedUniqueName;

use super::live::Entry;

/// Keep a few timed-out requests so a slow notification server cannot grow the queue.
const MAX_LATE_REPLIES: usize = 8;

/// Signals received before a Notify reply have no known id. Bound each request's buffer.
const MAX_EARLY_SIGNALS: usize = 32;

#[derive(Clone)]
pub(super) struct Signal {
    pub sender: OwnedUniqueName,
    pub id: u32,
    pub kind: SignalKind,
}

#[derive(Clone)]
pub(super) enum SignalKind {
    Action(String),
    Closed,
}

struct Request {
    serial: NonZeroU32,
    entry: Entry,
    signals: VecDeque<Signal>,
}

#[derive(Default)]
pub(super) struct Pending(VecDeque<Request>);

impl Pending {
    pub fn push(&mut self, serial: NonZeroU32, entry: Entry) {
        self.0.push_back(Request {
            serial,
            entry,
            signals: VecDeque::new(),
        });
    }

    pub fn keep_late(&mut self) {
        if self.0.len() > MAX_LATE_REPLIES {
            self.0.pop_front();
        }
    }

    pub fn take(&mut self, serial: NonZeroU32) -> Option<(usize, Entry, VecDeque<Signal>)> {
        let index = self.0.iter().position(|request| request.serial == serial)?;
        let request = self.0.remove(index)?;
        Some((index, request.entry, request.signals))
    }

    pub fn discard_older(&mut self, index: usize, entry: &Entry) {
        let mut position = 0;
        self.0.retain(|request| {
            let keep = position >= index || request.entry.tag != entry.tag;
            position += 1;
            keep
        });
    }

    pub fn buffer(&mut self, signal: &Signal) -> bool {
        for request in &mut self.0 {
            if request.signals.len() == MAX_EARLY_SIGNALS {
                request.signals.pop_front();
            }
            request.signals.push_back(signal.clone());
        }
        !self.0.is_empty()
    }
}

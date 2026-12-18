//! The redaction each event went with on its first try, until Gateway acknowledges it. Gateway never changes a stored
//! event, and it refuses a different copy (`event_conflict`). A lost answer may hide that the first try was stored. So a
//! retry builds each event with the redaction of its first try, and the same number always sends the same bytes.
//!
//! The host learns secrets as it runs. Only events after the first try's last number use the redaction of the moment.

use std::collections::HashMap;

use crate::secrets::Redactor;

#[derive(Default)]
pub(super) struct Pins(HashMap<String, Vec<Pin>>);

/// The redaction of the events after the previous pin's number, through `through`.
#[derive(Clone)]
pub(super) struct Pin {
    through: i64,
    redactor: Redactor,
}

impl Pins {
    /// A thread's pins, in number order, for the next batch.
    pub(super) fn of(&self, id: &str) -> Vec<Pin> {
        self.0.get(id).cloned().unwrap_or_default()
    }

    /// The thread's events through `through` went out. Those after the last pin went with `redactor`.
    pub(super) fn sent(&mut self, id: &str, through: i64, redactor: Redactor) {
        let pins = self.0.entry(id.to_string()).or_default();
        if pins.last().is_none_or(|pin| pin.through < through) {
            pins.push(Pin { through, redactor });
        }
    }

    /// Gateway keeps the thread's events through `mark`: their pins go.
    pub(super) fn acknowledged(&mut self, id: &str, mark: i64) {
        if let Some(pins) = self.0.get_mut(id) {
            pins.retain(|pin| pin.through > mark);
            if pins.is_empty() {
                self.0.remove(id);
            }
        }
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.0.remove(id);
    }
}

/// The redaction for event `seq`: its first try's, else `current`.
pub(super) fn choose<'a>(pins: &'a [Pin], current: &'a Redactor, seq: i64) -> &'a Redactor {
    pins.iter()
        .find(|pin| seq <= pin.through)
        .map_or(current, |pin| &pin.redactor)
}

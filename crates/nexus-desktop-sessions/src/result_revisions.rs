//! Keep retrieved results current with the owning host's transcript cuts.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use nexus_workbench::event::{StoredEvent, WbEvent};

use crate::services::browser_calls::Guard;

#[derive(Default)]
pub(crate) struct Revisions(Mutex<HashMap<String, Vec<Watch>>>);

struct Watch {
    thread: String,
    seq: i64,
    valid: Weak<AtomicBool>,
}

impl Revisions {
    pub(crate) fn watch(&self, host: &str, thread: &str, seq: i64) -> Guard {
        let valid = Arc::new(AtomicBool::new(true));
        let mut by_host = self.0.lock().unwrap_or_else(|err| err.into_inner());
        by_host.retain(|_, watches| {
            watches.retain(|watch| watch.valid.strong_count() > 0);
            !watches.is_empty()
        });
        by_host.entry(host.to_owned()).or_default().push(Watch {
            thread: thread.to_owned(),
            seq,
            valid: Arc::downgrade(&valid),
        });
        Arc::new(move || valid.load(Ordering::Acquire))
    }

    pub(crate) fn event(&self, host: &str, event: &StoredEvent) -> bool {
        let first_removed = match event.event {
            WbEvent::Revert { turn, .. } => turn.saturating_add(1),
            WbEvent::Rewind { before, .. } => before,
            _ => return false,
        };
        let mut by_host = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let mut invalidated = false;
        if let Some(watches) = by_host.get_mut(host) {
            watches.retain(|watch| {
                let Some(valid) = watch.valid.upgrade() else {
                    return false;
                };
                if watch.thread == event.thread_id && (first_removed..event.seq).contains(&watch.seq) {
                    valid.store(false, Ordering::Release);
                    invalidated = true;
                    return false;
                }
                true
            });
        }
        invalidated
    }

    pub(crate) fn disconnected(&self, host: &str) {
        let mut by_host = self.0.lock().unwrap_or_else(|err| err.into_inner());
        for watch in by_host.remove(host).into_iter().flatten() {
            if let Some(valid) = watch.valid.upgrade() {
                valid.store(false, Ordering::Release);
            }
        }
    }
}

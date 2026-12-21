use std::{collections::HashMap, sync::Mutex};

use tokio::sync::mpsc;

use super::{Decision, queue_error};
use crate::Result;

#[derive(Default)]
pub(super) struct Approvals(Mutex<Admission>);

#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
#[derive(Default)]
enum Admission {
    #[default]
    Paused,
    Open(HashMap<String, Reservation>),
    Closed,
}

#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
#[derive(PartialEq, Eq)]
enum Reservation {
    Available,
    Queued,
}

impl Approvals {
    fn admission(&self) -> std::sync::MutexGuard<'_, Admission> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn begin_turn(&self) {
        let mut state = self.admission();
        if matches!(*state, Admission::Paused) {
            *state = Admission::Open(HashMap::new());
        }
    }

    pub(super) fn pause(&self) {
        let mut state = self.admission();
        if matches!(*state, Admission::Open(_)) {
            *state = Admission::Paused;
        }
    }

    pub(super) fn close(&self) {
        *self.admission() = Admission::Closed;
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn publish(&self, id: String, emit: impl FnOnce() -> bool) {
        if let Admission::Open(live) = &mut *self.admission()
            && emit()
        {
            // A recipient cannot reserve until publication and insertion both complete.
            live.insert(id, Reservation::Available);
        }
    }

    pub(super) fn available(&self) -> Vec<String> {
        match &*self.admission() {
            Admission::Open(live) => live
                .iter()
                .filter(|(_, state)| **state == Reservation::Available)
                .map(|(id, _)| id.clone())
                .collect(),
            Admission::Paused | Admission::Closed => Vec::new(),
        }
    }

    pub(super) fn reserve(&self, queue: &mpsc::Sender<Decision>, request_id: String, allow: bool) -> Result<()> {
        let mut state = self.admission();
        let Admission::Open(live) = &mut *state else {
            return Err("There is no pending local ACP approval.".into());
        };
        let reservation = live
            .get_mut(&request_id)
            .ok_or("This local ACP approval is no longer pending.")?;
        if *reservation == Reservation::Queued {
            return Err("A decision for this local ACP approval is already queued.".into());
        }
        queue
            .try_send(Decision {
                request_id: request_id.clone(),
                allow,
            })
            .map_err(queue_error)?;
        *reservation = Reservation::Queued;
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn while_reserved<T>(&self, id: &str, dispatch: impl FnOnce() -> T) -> Option<T> {
        let state = self.admission();
        match &*state {
            Admission::Open(live) if live.get(id) == Some(&Reservation::Queued) => Some(dispatch()),
            _ => None,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn expire(&self, id: &str) {
        if let Admission::Open(live) = &mut *self.admission() {
            live.remove(id);
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn stale_reservation_cannot_resolve_a_replacement() {
        let approvals = Approvals::default();
        let (send, mut receive) = mpsc::channel(2);
        approvals.begin_turn();
        approvals.publish("undelivered".into(), || false);
        assert!(approvals.reserve(&send, "undelivered".into(), true).is_err());
        approvals.publish("old".into(), || true);
        approvals
            .reserve(&send, "old".into(), true)
            .expect("reserve old approval");
        approvals.expire("old");
        approvals.publish("replacement".into(), || true);
        let queued = receive.try_recv().expect("old vote remains queued");
        assert!(approvals.while_reserved(&queued.request_id, || ()).is_none());
        assert!(approvals.while_reserved("replacement", || ()).is_none());
        approvals
            .reserve(&send, "replacement".into(), true)
            .expect("reserve replacement");
        let replacement = receive.try_recv().expect("replacement vote");
        assert!(approvals.while_reserved(&replacement.request_id, || ()).is_some());
        approvals.expire(&replacement.request_id);
        assert!(approvals.while_reserved("replacement", || ()).is_none());
    }
}

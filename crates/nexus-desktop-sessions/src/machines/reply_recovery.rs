//! Restores reply drafts withdrawn when a machine's relay disconnects.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

use nexus_remote::machine::Remote;
use nexus_workbench::draft_boundary::{DraftBoundary, DraftTarget};
use nexus_workbench::event::{Delta, DeltaUpdate, ThreadSummary, WbEvent};

use crate::stream::{self, DraftIdentity, DraftSource};

pub(super) struct ReplyRecovery {
    source: DraftSource,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    generation: Option<Arc<Generation>>,
    pending: BTreeMap<String, BTreeSet<DraftIdentity>>,
}

struct Generation;

pub(super) struct ConnectedReplies {
    recovery: Arc<ReplyRecovery>,
    generation: Arc<Generation>,
}

impl ConnectedReplies {
    /// The current host's overview is also authoritative for deleted or finished sessions.
    pub(super) fn settle(&self, threads: &[ThreadSummary]) {
        let Ok(mut state) = self.recovery.state.lock() else {
            return;
        };
        if state.pending.is_empty() || !state.is_current(&self.generation) {
            return;
        }
        let live: HashSet<&str> = threads
            .iter()
            .filter(|thread| thread.status.busy() || thread.in_background)
            .map(|thread| thread.id.as_str())
            .collect();
        state.pending.retain(|thread, _| live.contains(thread.as_str()));
    }
}

impl State {
    fn is_current(&self, generation: &Arc<Generation>) -> bool {
        self.generation
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, generation))
    }

    fn settle(&mut self, thread: &str, target: DraftTarget<'_>) {
        if let Some(pending) = self.pending.get_mut(thread) {
            pending.retain(|draft| !draft.matches(target));
            if pending.is_empty() {
                self.pending.remove(thread);
            }
        }
    }
}

impl ReplyRecovery {
    pub(super) fn new(machine: &str) -> Self {
        Self {
            source: DraftSource::Machine(machine.into()),
            state: Mutex::default(),
        }
    }

    pub(super) fn connected(self: &Arc<Self>) -> Option<ConnectedReplies> {
        let mut state = self.state.lock().ok()?;
        let generation = Arc::new(Generation);
        state.generation = Some(generation.clone());
        Some(ConnectedReplies {
            recovery: self.clone(),
            generation,
        })
    }

    pub(super) fn disconnected(&self) {
        if let Ok(mut state) = self.state.lock()
            && state.generation.take().is_some()
        {
            for (thread, drafts) in stream::clear_source_drafts(&self.source) {
                state.pending.entry(thread).or_default().extend(drafts);
            }
        }
    }

    pub(super) fn delta(&self, delta: &Delta) -> bool {
        // A push queued just before disconnect must not bring a withdrawn draft back.
        let Ok(mut state) = self.state.lock() else { return false };
        if state.generation.is_none() {
            return false;
        }
        let changed = stream::delta_from(&self.source, delta);
        let settled = match delta.update() {
            DeltaUpdate::Full | DeltaUpdate::Suffix(0) => changed,
            DeltaUpdate::Withdraw => true,
            DeltaUpdate::Suffix(_) | DeltaUpdate::Unchanged => false,
        };
        if settled {
            state.settle(
                &delta.thread_id,
                DraftTarget::Item {
                    id: &delta.id,
                    parent: delta.parent.as_deref(),
                },
            );
        }
        changed
    }

    pub(super) fn event(&self, thread: &str, event: &WbEvent) -> bool {
        DraftBoundary::of(event).is_some_and(|boundary| self.retire_draft(thread, boundary.target))
    }

    pub(super) fn retire_draft(&self, thread: &str, target: DraftTarget<'_>) -> bool {
        self.state.lock().is_ok_and(|mut state| {
            if state.generation.is_none() {
                return false;
            }
            state.settle(thread, target);
            stream::retire_from(&self.source, thread, target)
        })
    }

    pub(super) fn refresh(self: &Arc<Self>, remote: Remote, runtime: &tokio::runtime::Handle) {
        let (generation, pending) = {
            let Ok(state) = self.state.lock() else { return };
            let Some(generation) = &state.generation else { return };
            if state.pending.is_empty() {
                return;
            }
            (generation.clone(), state.pending.keys().cloned().collect::<Vec<_>>())
        };
        let recovery = self.clone();
        runtime.spawn(async move {
            for thread in pending {
                let current = || {
                    recovery
                        .state
                        .lock()
                        .is_ok_and(|state| state.is_current(&generation) && state.pending.contains_key(&thread))
                };
                if !current() {
                    continue;
                }
                // The host can answer before its reply timer publishes the full drafts.
                if let Err(error) = remote.refresh_reply_if_current(&thread, current).await {
                    log::debug!("could not refresh a machine reply: {error}");
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_inventory_cannot_retire_pending_drafts() {
        let recovery = Arc::new(ReplyRecovery::new("late-reply-refresh-machine"));
        let old = recovery
            .connected()
            .expect("start the initial reply recovery generation");
        let delta = Delta {
            thread_id: "thread".into(),
            id: "reply".into(),
            text: "Draft".into(),
            parent: None,
            offset: None,
        };
        assert!(recovery.delta(&delta));
        recovery.disconnected();
        assert!(!recovery.delta(&delta));
        let current = recovery.connected().expect("start a new reply recovery generation");

        old.settle(&[]);
        assert!(
            recovery
                .state
                .lock()
                .expect("read pending reply drafts")
                .pending
                .contains_key("thread")
        );
        let mut summary: ThreadSummary = serde_json::from_value(crate::machines::tests::thread("thread", "idle"))
            .expect("decode the idle thread summary fixture");
        summary.in_background = true;
        current.settle(std::slice::from_ref(&summary));
        assert!(
            recovery
                .state
                .lock()
                .expect("read pending reply drafts")
                .pending
                .contains_key("thread")
        );
        summary.in_background = false;
        current.settle(&[summary]);
        assert!(
            recovery
                .state
                .lock()
                .expect("read pending reply drafts")
                .pending
                .is_empty()
        );
    }

    #[test]
    fn restoring_or_retiring_the_lead_keeps_a_child_with_the_same_message_id_pending() {
        let recovery = Arc::new(ReplyRecovery::new("lead-child-reply-recovery"));
        assert!(recovery.connected().is_some());
        let lead = Delta {
            thread_id: "thread".into(),
            id: "same-id".into(),
            text: "Lead".into(),
            parent: None,
            offset: None,
        };
        let mut child = lead.clone();
        child.parent = Some("call".into());
        child.text = "Child".into();
        assert!(recovery.delta(&lead));
        assert!(recovery.delta(&child));
        recovery.disconnected();
        assert!(recovery.connected().is_some());
        assert!(recovery.delta(&lead));
        assert!(recovery.retire_draft("thread", DraftTarget::Lead));
        assert_eq!(
            recovery.state.lock().expect("read pending reply drafts").pending["thread"].len(),
            1
        );

        child.offset = Some(5);
        assert!(!recovery.delta(&child));
        assert_eq!(
            recovery.state.lock().expect("read pending reply drafts").pending["thread"].len(),
            1
        );
        child.offset = None;
        child.text.clear();
        assert!(!recovery.delta(&child));
        assert!(
            recovery
                .state
                .lock()
                .expect("read pending reply drafts")
                .pending
                .is_empty()
        );
    }
}

//! Restores reply drafts withdrawn when a machine's relay disconnects.

use nexus_task::SpawnBoxed;
use std::collections::{BTreeMap, BTreeSet};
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
    active: BTreeSet<String>,
    requested: BTreeSet<String>,
    recovering: bool,
    caught_up: bool,
}

struct Generation;

pub(super) struct ConnectedReplies {
    recovery: Arc<ReplyRecovery>,
    generation: Arc<Generation>,
}

impl ConnectedReplies {
    pub(super) fn settle(&self, threads: &[ThreadSummary], complete: bool) {
        let Ok(mut state) = self.recovery.state.lock() else {
            return;
        };
        if !state.is_current(&self.generation) {
            return;
        }
        state.active = threads
            .iter()
            .filter(|thread| thread.status.busy() || thread.in_background)
            .map(|thread| thread.id.clone())
            .collect();
        if complete {
            let State { active, pending, .. } = &mut *state;
            pending.retain(|thread, _| active.contains(thread));
        }
    }

    pub(super) fn refresh(&self, remote: Remote, runtime: &tokio::runtime::Handle) {
        let threads = match self.recovery.state.lock() {
            Ok(mut state) if state.is_current(&self.generation) => state.take_refreshes(),
            _ => return,
        };
        self.recovery
            .refresh_threads(remote, runtime, self.generation.clone(), threads);
    }
}

impl State {
    fn take_refreshes(&mut self) -> Vec<String> {
        if !self.recovering || !self.caught_up {
            return vec![];
        }
        let mut candidates = self.active.clone();
        candidates.extend(self.pending.keys().cloned());
        candidates
            .into_iter()
            .filter(|thread| self.requested.insert(thread.clone()))
            .collect()
    }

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
        state.active.clear();
        state.requested.clear();
        state.caught_up = false;
        Some(ConnectedReplies {
            recovery: self.clone(),
            generation,
        })
    }

    pub(super) fn disconnected(&self) {
        if let Ok(mut state) = self.state.lock()
            && state.generation.take().is_some()
        {
            state.recovering = true;
            state.caught_up = false;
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
        let (generation, threads) = {
            let Ok(mut state) = self.state.lock() else { return };
            let Some(generation) = state.generation.clone() else {
                return;
            };
            state.caught_up = true;
            (generation, state.take_refreshes())
        };
        self.refresh_threads(remote, runtime, generation, threads);
    }

    fn refresh_threads(
        self: &Arc<Self>,
        remote: Remote,
        runtime: &tokio::runtime::Handle,
        generation: Arc<Generation>,
        threads: Vec<String>,
    ) {
        if threads.is_empty() {
            return;
        }
        let recovery = self.clone();
        runtime.spawn_boxed(async move {
            for thread in threads {
                let current = || {
                    recovery.state.lock().is_ok_and(|state| {
                        state.is_current(&generation)
                            && (state.active.contains(&thread) || state.pending.contains_key(&thread))
                    })
                };
                let pending = recovery
                    .state
                    .lock()
                    .is_ok_and(|state| state.pending.contains_key(&thread));
                let result = if pending {
                    remote.refresh_and_read_drafts_if_current(&thread, current).await
                } else {
                    remote.refresh_reply_if_current(&thread, current).await.map(|()| None)
                };
                match result {
                    Ok(Some(messages)) => {
                        if let Ok(mut state) = recovery.state.lock()
                            && state.is_current(&generation)
                            && let Some(pending) = state.pending.get_mut(&thread)
                        {
                            pending.retain(|draft| {
                                messages.iter().any(|message| {
                                    draft.matches(DraftTarget::Item {
                                        id: &message.id,
                                        parent: message.parent.as_deref(),
                                    })
                                })
                            });
                            if pending.is_empty() {
                                state.pending.remove(&thread);
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(error) if current() => log::debug!("could not refresh a machine reply: {error}"),
                    Err(_) => {}
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_empty_refresh_retires_the_pending_identity_once() {
        use crate::machines::tests::{Fake, FakeLink, until};
        use nexus_remote::client::Pushed;
        use nexus_remote::machine::{Backoff, Sink, Status};

        struct Silent;
        impl Sink for Silent {
            fn push(&self, _: &Pushed) {}
            fn status(&self, _: &Status) {}
            fn retire_draft(&self, _: &str, _: DraftTarget<'_>) {}
        }

        let recovery = Arc::new(ReplyRecovery::new("reply-recovery-empty"));
        recovery.connected().expect("initial recovery generation");
        assert!(recovery.delta(&Delta {
            thread_id: "thread".into(),
            id: "stopped-reply".into(),
            text: "Before stopping".into(),
            parent: None,
            offset: None,
        }));
        recovery.disconnected();
        let fake = Fake::new(nexus_workbench::api::PROTOCOL);
        let remote = Remote::start(Arc::new(FakeLink(fake.clone())), Arc::new(Silent), Backoff::default());
        until("connected", || matches!(remote.status(), Status::Connected { .. })).await;
        recovery.connected().expect("reconnect generation");
        recovery.refresh(remote.clone(), &tokio::runtime::Handle::current());
        until("the reply page was requested", || {
            fake.host.lock().expect("fake host").reply_refreshes == ["thread"]
        })
        .await;
        until("the empty answer retired the pending identity", || {
            recovery.state.lock().expect("recovery").pending.is_empty()
        })
        .await;
        recovery.disconnected();
        recovery.connected().expect("next reconnect generation");
        recovery.refresh(remote.clone(), &tokio::runtime::Handle::current());
        assert!(recovery.state.lock().expect("recovery").pending.is_empty());
        remote.close();
    }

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

        old.settle(&[], true);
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
        current.settle(std::slice::from_ref(&summary), true);
        assert!(
            recovery
                .state
                .lock()
                .expect("read pending reply drafts")
                .pending
                .contains_key("thread")
        );
        summary.in_background = false;
        current.settle(&[summary], true);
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

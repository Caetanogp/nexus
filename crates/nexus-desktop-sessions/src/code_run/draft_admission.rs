//! Stage local drafts while a background reader verifies their thread's scope.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, Weak, atomic::Ordering};

use nexus_workbench::event::{Delta, StoredEvent};
use nexus_workbench::session_scope::SessionScope;
use tokio::sync::Notify;

use super::GpuiHost;
use crate::stream::{DraftPrefixRevision, DraftSource, DraftStore, Streams};

pub(super) struct Admission {
    state: Mutex<AdmissionState>,
    wake: Arc<Notify>,
}

enum AdmissionState {
    Open(OpenAdmission),
    Stopped,
}

#[derive(Default)]
struct OpenAdmission {
    scopes: HashMap<String, SessionScope>,
    staged: Streams,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            state: Mutex::new(AdmissionState::Open(OpenAdmission::default())),
            wake: Arc::default(),
        }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        self.wake.notify_one();
    }
}

struct Lookup {
    source: DraftSource,
    scope_generation: u64,
    thread: String,
    prefix_revision: DraftPrefixRevision,
}

impl GpuiHost {
    pub(super) fn start_draft_admission(self: &Arc<Self>, runtime: &tokio::runtime::Handle) {
        runtime.spawn(read_draft_scopes(
            Arc::downgrade(self),
            self.draft_admission.wake.clone(),
        ));
    }

    fn next_draft_scope(&self) -> Option<Lookup> {
        let _active = self.scope.read().ok()?;
        let state = self.draft_admission.state.lock().ok()?;
        let AdmissionState::Open(admission) = &*state else {
            return None;
        };
        let (thread, source) = admission
            .staged
            .thread_sources(&DraftStore::Local)
            .find(|(thread, _)| !admission.scopes.contains_key(*thread))?;
        Some(Lookup {
            source: source.clone(),
            scope_generation: self.draft_scope_generation(),
            thread: thread.to_owned(),
            prefix_revision: admission.staged.thread_prefix_revision(&DraftStore::Local, thread)?,
        })
    }

    fn finish_draft_scope(&self, lookup: Lookup, scope: Option<SessionScope>) {
        let Ok(active) = self.scope.read() else { return };
        if lookup.scope_generation != self.draft_scope_generation() {
            return;
        }
        let Ok(mut state) = self.draft_admission.state.lock() else {
            return;
        };
        let AdmissionState::Open(admission) = &mut *state else {
            return;
        };
        if admission.staged.thread_source(&DraftStore::Local, &lookup.thread) != Some(&lookup.source) {
            return;
        }
        // A newer prefix still needs a lookup. A suffix alone cannot schedule a retry.
        let Some(scope) = scope else {
            admission
                .staged
                .discard_thread(&DraftStore::Local, &lookup.thread, lookup.prefix_revision);
            return;
        };
        if self.draft_scope_visible(&active, &scope) && admission.staged.publish_thread(&lookup.source, &lookup.thread)
        {
            self.stream_changed();
        }
        admission.scopes.insert(lookup.thread, scope);
    }

    pub(super) fn admit_draft(&self, source: &DraftSource, delta: &Delta) -> bool {
        let Ok(active) = self.scope.read() else { return false };
        let Ok(mut state) = self.draft_admission.state.lock() else {
            return false;
        };
        let AdmissionState::Open(admission) = &mut *state else {
            return false;
        };
        if let Some(scope) = admission.scopes.get(&delta.thread_id)
            && self.draft_scope_visible(&active, scope)
        {
            return crate::stream::delta_from(source, delta);
        }
        if admission.staged.delta_from(source, delta) && !admission.scopes.contains_key(&delta.thread_id) {
            self.draft_admission.wake.notify_one();
        }
        false
    }

    pub(super) fn settle_draft(&self, source: &DraftSource, stored: &StoredEvent) {
        let Ok(_active) = self.scope.read() else { return };
        let Ok(mut state) = self.draft_admission.state.lock() else {
            return;
        };
        let AdmissionState::Open(admission) = &mut *state else {
            return;
        };
        admission.staged.event_from(source, &stored.thread_id, &stored.event);
        crate::stream::event_from(source, &stored.thread_id, &stored.event);
    }

    pub(super) fn draft_scope_generation(&self) -> u64 {
        self.source_generation.load(Ordering::SeqCst)
    }

    pub(super) fn swap_draft_scope(&self, scope: &str) -> bool {
        let Ok(mut active) = self.scope.write() else {
            return false;
        };
        if active.as_str() == scope {
            return false;
        }
        self.source_generation.fetch_add(1, Ordering::SeqCst);
        self.clear_acp_proposal_account();
        let hidden = if let Ok(mut state) = self.draft_admission.state.lock()
            && let AdmissionState::Open(admission) = &mut *state
        {
            // Keep the prefixes and check scope again before publishing them.
            let hidden = admission.staged.stage_store(&DraftStore::Local);
            admission.scopes.clear();
            self.draft_admission.wake.notify_one();
            hidden
        } else {
            crate::stream::clear_store(&DraftStore::Local)
        };
        *active = SessionScope::from(scope);
        hidden
    }

    pub(super) fn stop_draft_admission(&self) {
        // Revoke continuations and queued lookups before shutdown can wait on the runner.
        let _active = self.scope.write().unwrap_or_else(|error| error.into_inner());
        self.source_generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut state) = self.draft_admission.state.lock() {
            *state = AdmissionState::Stopped;
        }
        if crate::stream::clear_store(&DraftStore::Local) {
            self.stream_changed();
        }
    }

    pub(super) fn resume_draft_admission(&self) {
        let Ok(_active) = self.scope.write() else { return };
        if let Ok(mut state) = self.draft_admission.state.lock()
            && matches!(*state, AdmissionState::Stopped)
        {
            *state = AdmissionState::Open(OpenAdmission::default());
        }
    }

    pub(super) fn draft_scope_visible(&self, active: &SessionScope, scope: &SessionScope) -> bool {
        active == scope || (scope.is_local() && self.local_providers_opt_in.enabled())
    }
}

async fn read_draft_scopes(host: Weak<GpuiHost>, wake: Arc<Notify>) {
    loop {
        let lookup = {
            let Some(host) = host.upgrade() else { return };
            host.next_draft_scope().map(|lookup| (lookup, host.data.clone()))
        };
        let Some((lookup, data)) = lookup else {
            wake.notified().await;
            continue;
        };
        let thread = lookup.thread.clone();
        let scope = match tokio::task::spawn_blocking(move || read_thread_scope(&data, &thread)).await {
            Ok(Ok(scope)) => scope,
            Ok(Err(error)) => {
                log::debug!("could not read the draft's session scope: {error}");
                None
            }
            Err(error) => {
                log::debug!("the draft scope reader stopped: {error}");
                None
            }
        };
        let Some(host) = host.upgrade() else { return };
        host.finish_draft_scope(lookup, scope);
    }
}

pub(super) fn read_thread_scope(data: &Path, thread: &str) -> Result<Option<SessionScope>, String> {
    let Some(store) = crate::local_store::open_in(data)? else {
        return Ok(None);
    };
    store.scope_of(thread).map(|scope| scope.map(SessionScope::from))
}

#[cfg(test)]
mod tests;

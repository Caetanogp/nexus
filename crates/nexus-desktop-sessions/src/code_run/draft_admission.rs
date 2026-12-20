//! Stage local drafts while a background reader verifies their thread's scope.

use nexus_task::SpawnBoxed;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};

use nexus_workbench::draft_boundary::{DraftBoundary, DraftTarget};
use nexus_workbench::event::{Delta, StoredEvent};
use nexus_workbench::session_scope::SessionScope;
use tokio::sync::Notify;

use super::GpuiHost;
use crate::stream::{DraftPrefixRevision, DraftSource, DraftStore, Streams};

pub(super) struct Admission {
    state: Mutex<AdmissionState>,
    wake: Arc<Notify>,
    service_generation: AtomicU64,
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
            service_generation: AtomicU64::new(0),
        }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        self.wake.notify_one();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ServiceDraftGeneration(u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalDraftSource {
    InProcess,
    Service(ServiceDraftGeneration),
}

impl LocalDraftSource {
    fn draft_source(self) -> DraftSource {
        match self {
            Self::InProcess => DraftSource::InProcess,
            Self::Service(_) => DraftSource::BackgroundService,
        }
    }

    pub(super) fn current(self, host: &GpuiHost) -> bool {
        match self {
            Self::InProcess => true,
            Self::Service(generation) => generation == host.service_draft_generation(),
        }
    }
}

struct Lookup {
    source: LocalDraftSource,
    scope_generation: u64,
    thread: String,
    prefix_revision: DraftPrefixRevision,
}

impl GpuiHost {
    pub(super) fn start_draft_admission(self: &Arc<Self>, runtime: &tokio::runtime::Handle) {
        runtime.spawn_boxed(read_draft_scopes(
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
            source: match source {
                DraftSource::InProcess => LocalDraftSource::InProcess,
                DraftSource::BackgroundService => LocalDraftSource::Service(self.service_draft_generation()),
                DraftSource::Machine(_) => return None,
            },
            scope_generation: self.draft_scope_generation(),
            thread: thread.to_owned(),
            prefix_revision: admission.staged.thread_prefix_revision(&DraftStore::Local, thread)?,
        })
    }

    fn finish_draft_scope(&self, lookup: Lookup, scope: Option<SessionScope>) {
        let Ok(active) = self.scope.read() else { return };
        if lookup.scope_generation != self.draft_scope_generation() || !lookup.source.current(self) {
            return;
        }
        let Ok(mut state) = self.draft_admission.state.lock() else {
            return;
        };
        let AdmissionState::Open(admission) = &mut *state else {
            return;
        };
        let producer = lookup.source.draft_source();
        if admission.staged.thread_source(&DraftStore::Local, &lookup.thread) != Some(&producer) {
            return;
        }
        // A newer prefix still needs a lookup. A suffix alone cannot schedule a retry.
        let Some(scope) = scope else {
            admission
                .staged
                .discard_thread(&DraftStore::Local, &lookup.thread, lookup.prefix_revision);
            return;
        };
        if self.draft_scope_visible(&active, &scope) && admission.staged.publish_thread(&producer, &lookup.thread) {
            self.stream_changed();
        }
        admission.scopes.insert(lookup.thread, scope);
    }

    pub(super) fn admit_draft(&self, source: LocalDraftSource, delta: &Delta) -> bool {
        let Ok(active) = self.scope.read() else { return false };
        if !source.current(self) {
            return false;
        }
        let source = &source.draft_source();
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

    pub(super) fn settle_draft(&self, source: LocalDraftSource, stored: &StoredEvent) {
        if let Some(boundary) = DraftBoundary::of(&stored.event) {
            self.retire_draft_from(source, &stored.thread_id, boundary.target);
        }
    }

    pub(super) fn retire_draft_from(&self, source: LocalDraftSource, thread: &str, target: DraftTarget<'_>) -> bool {
        let Ok(_active) = self.scope.read() else { return false };
        if !source.current(self) {
            return false;
        }
        let producer = &source.draft_source();
        let Ok(mut state) = self.draft_admission.state.lock() else {
            return false;
        };
        let AdmissionState::Open(admission) = &mut *state else {
            return false;
        };
        // Keep settlement ordered with a lookup publishing its staged drafts.
        admission.staged.retire_from(producer, thread, target);
        crate::stream::retire_from(producer, thread, target)
    }

    pub(super) fn draft_scope_generation(&self) -> u64 {
        self.source_generation.load(Ordering::SeqCst)
    }

    pub(super) fn service_draft_generation(&self) -> ServiceDraftGeneration {
        ServiceDraftGeneration(self.draft_admission.service_generation.load(Ordering::SeqCst))
    }

    pub(super) fn disconnect_service_drafts(&self) {
        let Ok(_active) = self.scope.write() else { return };
        self.draft_admission.service_generation.fetch_add(1, Ordering::SeqCst);
        let source = DraftSource::BackgroundService;
        if let Ok(mut state) = self.draft_admission.state.lock()
            && let AdmissionState::Open(admission) = &mut *state
        {
            admission.staged.clear_source(&source);
        }
        if crate::stream::clear_source(&source) {
            self.stream_changed();
        }
    }

    pub(super) fn swap_draft_scope(&self, scope: &str, clear_acp_account: impl FnOnce()) -> Option<bool> {
        let mut active = self.scope.write().unwrap_or_else(|poisoned| {
            self.scope.clear_poison();
            poisoned.into_inner()
        });
        if active.as_str() == scope {
            return None;
        }
        self.source_generation.fetch_add(1, Ordering::SeqCst);
        clear_acp_account();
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
        Some(hidden)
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
        let scope = match nexus_task::spawn_blocking(move || read_thread_scope(&data, &thread)).await {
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

/// Serializes tests that clear the process-wide local draft store.
#[cfg(test)]
pub(super) static LOCAL_DRAFT_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests;

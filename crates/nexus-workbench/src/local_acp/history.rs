use super::{LaunchRequest, SELECTION_OWNER_CHANGED, SessionIdentity, Start, approved};
use crate::acp_profile::{LocalScope, ProfileId, Profiles};
use crate::event::{ThreadStatus, WbEvent};
use crate::store::custom::{CustomEvent, CustomThread, HistoryScope, RunEnd};
use crate::{Inner, Result, Store, Workbench};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Recovery {
    lock: Option<crate::owner::StoreOwner>,
    scopes: HashSet<HistoryScope>,
    retired: HashMap<HistoryScope, Vec<(String, Uuid)>>,
}

impl Recovery {
    fn recover(&mut self, store: &Store, scope: &HistoryScope) -> Result<()> {
        if self.lock.is_none() {
            self.lock = store.lock_custom_history()?;
        }
        if !self.scopes.contains(scope) {
            // A newly owned ledger may contain claims abandoned by its previous process.
            store.recover_custom(scope)?;
            self.scopes.insert(scope.clone());
        }
        Ok(())
    }

    fn recover_for_move(&mut self, store: &Store, scope: &HistoryScope) -> Result<()> {
        self.recover(store, scope)?;
        if let Some(claims) = self.retired.get(scope) {
            for (id, token) in claims {
                store.end_custom_run(scope, id, *token, RunEnd::Abandoned)?;
            }
            self.retired.remove(scope);
        }
        Ok(())
    }
}

/// Access to custom sessions through the active Desktop account.
pub struct History<'a>(&'a Workbench);

/// A handle for a saved run. Event delivery checks its owner against the current account.
pub struct Run {
    id: String,
    scope: HistoryScope,
    token: Uuid,
    workbench: Weak<Inner>,
}

impl Run {
    fn new(workbench: &Workbench, id: String, scope: HistoryScope, token: Uuid) -> Self {
        Self {
            id,
            scope,
            token,
            workbench: Arc::downgrade(&workbench.inner),
        }
    }

    fn check_workbench(&self, workbench: &Workbench) -> Result<()> {
        if self.workbench.ptr_eq(&Arc::downgrade(&workbench.inner)) {
            Ok(())
        } else {
            Err("This custom run belongs to a different workbench.".into())
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn project_id(&self, store: &Store) -> Result<String> {
        Ok(self.current_thread(store)?.project_id)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn current_thread(&self, store: &Store) -> Result<CustomThread> {
        store.custom_thread_matching_run(&self.scope, self.id(), self.token)
    }
}

impl Workbench {
    pub fn custom_acp_history(&self) -> History<'_> {
        History(self)
    }

    pub fn local_acp_history_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.custom_history_revision.subscribe()
    }

    fn local_acp_history_changed(&self) {
        self.inner
            .custom_history_revision
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    /// Check caller identity across accounts without exposing a session's history.
    pub fn has_local_acp_thread(&self, id: &str) -> Result<bool> {
        self.inner
            .store
            .lock()
            .map_err(|_| "Could not read custom session IDs.")?
            .has_custom_thread(id)
    }

    /// Recover interrupted moves before admitting the verified current Desktop account.
    /// Call after withdrawing the previous owner and draining its processes.
    pub fn restore_local_acp_scope(
        &self,
        profiles: &std::path::Path,
        scope: &str,
        owner: LocalScope,
        organization: &str,
    ) -> Result<()> {
        for (from, to) in Profiles::pending_desktop_moves(profiles, scope, owner, organization)? {
            if !self.move_local_acp_scope(profiles, &from, &to, owner, organization)? {
                return Err("The source of the pending local ACP rename could not be verified.".into());
            }
        }
        for from in Profiles::previous_desktop_scopes(profiles, scope, owner, organization)? {
            self.move_local_acp_scope(profiles, &from, scope, owner, organization)?;
        }
        self.bind_local_acp_scope(profiles, scope, owner, organization)
    }

    pub(crate) fn bind_local_acp_scope(
        &self,
        profiles: &std::path::Path,
        scope: &str,
        owner: LocalScope,
        organization: &str,
    ) -> Result<()> {
        let history = HistoryScope::new(scope, owner.installation, owner.user)?;
        let has_history = self.store().has_custom_history(&history)?;
        Profiles::bind_desktop_scope(profiles, scope, owner, organization, has_history)?;
        Ok(())
    }

    /// Move drained ACP history and approvals for a verified Desktop organization rename.
    pub(crate) fn move_local_acp_scope(
        &self,
        profiles: &std::path::Path,
        from: &str,
        to: &str,
        owner: LocalScope,
        organization: &str,
    ) -> Result<bool> {
        if !Profiles::verified_desktop_source(profiles, from, to, owner, organization)? {
            return Ok(false);
        }
        let recovery = self.inner.custom_recovery.as_ref().ok_or(super::LOCAL_ONLY)?;
        let store = self.store();
        let scope = HistoryScope::new(from, owner.installation, owner.user)?;
        recovery
            .lock()
            .map_err(|_| super::LOCAL_ONLY)?
            .recover_for_move(&store, &scope)?;
        store.check_custom_scope_move(&scope, to)?;
        let destination = HistoryScope::new(to, owner.installation, owner.user)?;
        let has_history = store.has_custom_history(&destination)?;
        Ok(
            Profiles::move_desktop_scope(profiles, from, to, owner, organization, has_history, || {
                store.move_custom_scope(&scope, to)
            })?
            .is_some(),
        )
    }
}

pub(super) enum AccessError {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    PeerInputClosed,
    Owner(String),
    Operation(String),
}

impl AccessError {
    fn message(self) -> String {
        match self {
            Self::Owner(message) | Self::Operation(message) => message,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::PeerInputClosed => "The local ACP agent closed its input.".into(),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn process_result(error: Self) -> Result<()> {
        match error {
            Self::Owner(_) => Ok(()),
            error => Err(error.message()),
        }
    }
}

impl From<String> for AccessError {
    fn from(message: String) -> Self {
        Self::Operation(message)
    }
}

impl From<&str> for AccessError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl From<std::io::Error> for AccessError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            Self::PeerInputClosed
        } else {
            error.to_string().into()
        }
    }
}

impl History<'_> {
    fn with_owner<T>(&self, operation: impl FnOnce(&Store, LocalScope, HistoryScope) -> Result<T>) -> Result<T> {
        self.with_owner_matching(None, operation)
    }

    fn with_owner_matching<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(&Store, LocalScope, HistoryScope) -> Result<T>,
    ) -> Result<T> {
        self.access(expected, operation).map_err(AccessError::message)
    }

    fn access<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(&Store, LocalScope, HistoryScope) -> Result<T>,
    ) -> std::result::Result<T, AccessError> {
        let recovery = self.0.inner.custom_recovery.as_ref().ok_or(super::LOCAL_ONLY)?;
        self.with_trusted_owner(expected, |owner, scope| {
            let store = self.0.store();
            recovery
                .lock()
                .map_err(|_| super::LOCAL_ONLY)?
                .recover(&store, &scope)?;
            Ok(operation(&store, owner, scope)?)
        })
    }

    fn with_trusted_owner<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(LocalScope, HistoryScope) -> std::result::Result<T, AccessError>,
    ) -> std::result::Result<T, AccessError> {
        let wb = self.0;
        let mut operation = Some(operation);
        let mut result = Err(AccessError::Owner(super::LOCAL_ONLY.into()));
        wb.inner
            .host
            .with_local_acp_owner(&mut |scope, owner| {
                if let Some(operation) = operation.take() {
                    result = (|| {
                        if scope != wb.config().scope {
                            return Err(AccessError::Owner(
                                "The active account changed before accessing custom history.".into(),
                            ));
                        }
                        let scope =
                            HistoryScope::new(scope, owner.installation, owner.user).map_err(AccessError::Owner)?;
                        if let Some((expected, error)) = expected
                            && expected != &scope
                        {
                            return Err(AccessError::Owner(error.into()));
                        }
                        operation(owner, scope)
                    })();
                }
            })
            .map_err(AccessError::Owner)?;
        result
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn with_dispatch_owner<T>(
        &self,
        run: &Run,
        dispatch: impl FnOnce() -> T,
    ) -> std::result::Result<T, AccessError> {
        run.check_workbench(self.0)?;
        self.with_trusted_owner(
            Some((&run.scope, "The active account does not own this custom session.")),
            |_, _| Ok(dispatch()),
        )
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) async fn append_dispatched_approval(
        &self,
        run: &Run,
        dispatched: &super::DispatchedApproval,
        status: ThreadStatus,
    ) -> Result<(i64, WbEvent)> {
        run.check_workbench(self.0)?;
        let event = dispatched.event();
        let wb = self.0.clone();
        let (scope, id, token) = (run.scope.clone(), run.id.clone(), run.token);
        // The reply reached the peer. Commit it against that claim even if the owner withdrew.
        // SQLite can wait for another writer. Keep that wait off the actor's async worker.
        nexus_task::spawn_blocking(move || {
            let seq = wb
                .store()
                .append_custom(&scope, &id, token, crate::now_ms(), &event, status)?;
            wb.local_acp_history_changed();
            Ok((seq, event))
        })
        .await
        .map_err(|error| format!("Could not record the local ACP approval: {error}"))?
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn publish_scoped(&self, run: &Run, publish: impl FnOnce()) {
        if self.0.config().scope != run.scope.workbench() {
            return;
        }
        let mut publish = Some(publish);
        self.0
            .inner
            .host
            .with_local_acp_publication(&mut |scope, owner| {
                if HistoryScope::new(scope, owner.installation, owner.user).as_ref() == Ok(&run.scope)
                    && let Some(publish) = publish.take()
                {
                    publish();
                }
            })
            .ok();
    }

    /// Capture the scoped approval while the person selects a local profile.
    pub fn select(&self, identity: SessionIdentity, profiles: &mut Profiles) -> Result<LaunchRequest> {
        let SessionIdentity::Acp(profile) = identity else {
            return Err("Choose a local ACP profile.".into());
        };
        self.with_owner(|_, owner, scope| {
            let revision = approved(profiles, profile, owner)?.revision();
            Ok(LaunchRequest {
                profile,
                revision,
                scope,
            })
        })
    }

    /// Verify the selected approval and owner immediately before preparing a start.
    pub fn prepare<'a>(&self, request: LaunchRequest, profiles: &'a mut Profiles) -> Result<Start<'a>> {
        let expected = request.scope.clone();
        self.with_owner_matching(Some((&expected, SELECTION_OWNER_CHANGED)), |_, owner, scope| {
            request.resolve(scope, owner, profiles, None)
        })
    }

    /// Record a fresh start before the agent supplies a native ID.
    pub fn record_start(&self, start: &Start<'_>, project_id: &str, title: &str) -> Result<Run> {
        self.with_owner(|store, _, scope| {
            if scope != start.scope || start.native_id().is_some() {
                return Err("Prepare a fresh start for the active account.".into());
            }
            let token = Uuid::new_v4();
            let id = store.insert_custom(start, project_id, title, token)?;
            self.0.local_acp_history_changed();
            Ok(Run::new(self.0, id, scope, token))
        })
    }

    /// Bind or confirm the native ID and mark this process ready for prompts.
    pub fn bind_native(&self, run: &Run, native_id: &str) -> Result<()> {
        self.bind_live(run, native_id).map_err(AccessError::message)
    }

    pub(super) fn bind_live(&self, run: &Run, native_id: &str) -> std::result::Result<(), AccessError> {
        self.with_run(run, |store, scope| {
            store.bind_custom_native(scope, run.id(), run.token, native_id)?;
            self.0.local_acp_history_changed();
            Ok(())
        })
    }

    pub fn append(&self, run: &Run, at: i64, event: &WbEvent, status: ThreadStatus) -> Result<i64> {
        self.append_live(run, at, event, status).map_err(AccessError::message)
    }

    pub(super) fn append_live(
        &self,
        run: &Run,
        at: i64,
        event: &WbEvent,
        status: ThreadStatus,
    ) -> std::result::Result<i64, AccessError> {
        self.with_run(run, |store, scope| {
            let seq = store.append_custom(scope, run.id(), run.token, at, event, status)?;
            self.0.local_acp_history_changed();
            Ok(seq)
        })
    }

    fn with_run<T>(
        &self,
        run: &Run,
        operation: impl FnOnce(&Store, &HistoryScope) -> Result<T>,
    ) -> std::result::Result<T, AccessError> {
        run.check_workbench(self.0)?;
        self.access(
            Some((&run.scope, "The active account does not own this custom session.")),
            |store, _, scope| operation(store, &scope),
        )
    }

    pub fn threads(&self) -> Result<Vec<CustomThread>> {
        self.with_owner(|store, _, scope| store.custom_threads(&scope))
    }

    pub fn thread(&self, id: &str) -> Result<CustomThread> {
        self.with_owner(|store, _, scope| store.custom_thread(&scope, id))
    }

    pub fn update_details(
        &self,
        id: &str,
        archived: Option<bool>,
        pinned: Option<bool>,
        name: Option<Option<&str>>,
        title: Option<&str>,
    ) -> Result<CustomThread> {
        self.with_owner(|store, _, scope| {
            let thread = store.update_custom_details(&scope, id, archived, pinned, name, title)?;
            self.0.local_acp_history_changed();
            Ok(thread)
        })
    }

    pub fn latest_events(&self, id: &str, limit: usize) -> Result<Vec<CustomEvent>> {
        self.with_owner(|store, _, scope| store.latest_custom_events(&scope, id, limit))
    }

    pub fn events(&self, id: &str) -> Result<Vec<CustomEvent>> {
        self.with_owner(|store, _, scope| store.custom_events(&scope, id))
    }

    pub fn has_events_after(&self, id: &str, after: i64) -> Result<bool> {
        self.with_owner(|store, _, scope| store.custom_has_events_after(&scope, id, after))
    }

    pub fn record_send(&self, id: &str, at: i64) -> Result<()> {
        self.with_owner(|store, _, scope| {
            store.custom_send_recorded(&scope, id, at)?;
            self.0.local_acp_history_changed();
            Ok(())
        })
    }

    pub fn set_archived(&self, id: &str, archived: bool) -> Result<()> {
        self.update_details(id, Some(archived), None, None, None).map(drop)
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        self.update_details(id, None, Some(pinned), None, None).map(drop)
    }

    pub fn set_name(&self, id: &str, name: Option<&str>) -> Result<()> {
        self.update_details(id, None, None, Some(name), None).map(drop)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.with_owner(|store, _, scope| {
            store.delete_custom(&scope, id)?;
            self.0.local_acp_history_changed();
            Ok(())
        })
    }

    /// Claim a saved session after the protocol has negotiated load support.
    /// Commit the new run before the caller launches it.
    pub fn claim_resume<'a>(
        &self,
        id: &str,
        profiles: &'a mut Profiles,
        supports_load: bool,
    ) -> Result<(Start<'a>, Run)> {
        if !supports_load {
            return Err("This agent does not offer session resume.".into());
        }
        self.with_owner(|store, owner, scope| Self::resume_claim(self.0, store, owner, scope, id, profiles))
    }

    // A process claims before spawn. The driver must still negotiate load before issuing it.
    fn resume_claim<'a>(
        wb: &Workbench,
        store: &Store,
        owner: LocalScope,
        scope: HistoryScope,
        id: &str,
        profiles: &'a mut Profiles,
    ) -> Result<(Start<'a>, Run)> {
        let token = Uuid::new_v4();
        let start = store.claim_custom_resume(&scope, id, token, |thread| {
            let profile = ProfileId::parse(&thread.profile).ok_or("Unknown custom session profile.")?;
            let revision = Uuid::parse_str(&thread.revision).map_err(|_| "Unknown profile approval revision.")?;
            let native_id = thread
                .native_id
                .ok_or("This session stopped before the agent supplied its session ID.")?;
            LaunchRequest {
                profile,
                revision,
                scope: scope.clone(),
            }
            .resolve(scope.clone(), owner, profiles, Some(native_id))
        })?;
        wb.local_acp_history_changed();
        Ok((start, Run::new(wb, id.into(), scope, token)))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn launch(
        &self,
        request: super::StartLocal<'_>,
        profiles: &mut Profiles,
        start_process: impl FnOnce(&Start<'_>, Run, &Store) -> Result<super::LocalProcess>,
    ) -> Result<super::LocalProcess> {
        let expected = match &request {
            super::StartLocal::Fresh { selection, .. } => Some(selection.scope.clone()),
            super::StartLocal::Resume { .. } => None,
        };
        self.with_owner_matching(
            expected.as_ref().map(|scope| (scope, SELECTION_OWNER_CHANGED)),
            |store, owner, scope| {
                profiles.check_persisted_scope(scope.workbench(), owner)?;
                let (start, run) = match request {
                    super::StartLocal::Fresh {
                        selection,
                        project_id,
                        title,
                    } => {
                        let start = selection.resolve(scope.clone(), owner, profiles, None)?;
                        let token = Uuid::new_v4();
                        let id = store.insert_custom(&start, project_id, title, token)?;
                        self.0.local_acp_history_changed();
                        (start, Run::new(self.0, id, scope, token))
                    }
                    super::StartLocal::Resume { id } => Self::resume_claim(self.0, store, owner, scope, id, profiles)?,
                };
                let (id, scope, token) = (run.id.clone(), run.scope.clone(), run.token);
                match start_process(&start, run, store) {
                    Ok(process) => Ok(process),
                    Err(error) => {
                        store.end_custom_run(&scope, &id, token, RunEnd::FailedStart)?;
                        Err(error)
                    }
                }
            },
        )
    }

    /// Release a pending claim after startup fails. Keep the native ID for a later retry.
    pub fn fail_start(&self, run: &Run) -> Result<()> {
        self.end_run(run, RunEnd::FailedStart)
    }

    /// Release the claim after the process exits, including when another account is active.
    pub fn finish(&self, run: &Run) -> Result<()> {
        self.end_run(run, RunEnd::ProcessExited)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn finish_with_events(
        &self,
        run: &Run,
        bound: bool,
        reaped: bool,
        exit: crate::store::custom::CustomExitEvents<'_>,
    ) -> Result<Vec<i64>> {
        run.check_workbench(self.0)?;
        let end = if bound {
            RunEnd::ProcessExited
        } else {
            RunEnd::FailedStart
        };
        let result =
            self.0
                .store()
                .finish_custom_with_events(&run.scope, run.id(), run.token, end, crate::now_ms(), exit);
        // A failed transaction cannot reconstruct its missing events. Retire the exact claim
        // only after the peer has exited, and keep the original storage error visible.
        if result.is_err()
            && reaped
            && let Some(recovery) = &self.0.inner.custom_recovery
            && let Ok(mut recovery) = recovery.lock()
        {
            recovery
                .retired
                .entry(run.scope.clone())
                .or_default()
                .push((run.id.clone(), run.token));
        }
        if result.is_ok() {
            self.0.local_acp_history_changed();
        }
        result
    }

    fn end_run(&self, run: &Run, end: RunEnd) -> Result<()> {
        // An exit callback holds the original claim. It can only release that run's token.
        run.check_workbench(self.0)?;
        self.0.store().end_custom_run(&run.scope, run.id(), run.token, end)?;
        self.0.local_acp_history_changed();
        Ok(())
    }
}

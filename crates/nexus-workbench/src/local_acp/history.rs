use super::{LaunchRequest, SELECTION_OWNER_CHANGED, SessionIdentity, Start, approved};
use crate::acp_profile::{LocalScope, ProfileId, Profiles};
use crate::event::{ThreadStatus, WbEvent};
use crate::store::custom::{CustomEvent, CustomThread, HistoryScope, RunEnd};
use crate::{Inner, Result, Store, Workbench};
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Recovery {
    lock: Option<crate::owner::StoreOwner>,
    scopes: HashSet<HistoryScope>,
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
}

impl Workbench {
    pub fn custom_acp_history(&self) -> History<'_> {
        History(self)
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
            .recover(&store, &scope)?;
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
    Owner(String),
    Operation(String),
}

impl AccessError {
    fn message(self) -> String {
        match self {
            Self::Owner(message) | Self::Operation(message) => message,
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
            Ok(Run::new(self.0, id, scope, token))
        })
    }

    /// Bind or confirm the native ID and mark this process ready for prompts.
    pub fn bind_native(&self, run: &Run, native_id: &str) -> Result<()> {
        self.bind_live(run, native_id).map_err(AccessError::message)
    }

    pub(super) fn bind_live(&self, run: &Run, native_id: &str) -> std::result::Result<(), AccessError> {
        self.with_run(run, |store, scope| {
            store.bind_custom_native(scope, run.id(), run.token, native_id)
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
            store.append_custom(scope, run.id(), run.token, at, event, status)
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

    pub fn events(&self, id: &str) -> Result<Vec<CustomEvent>> {
        self.with_owner(|store, _, scope| store.custom_events(&scope, id))
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.with_owner(|store, _, scope| store.delete_custom(&scope, id))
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
        Ok((start, Run::new(wb, id.into(), scope, token)))
    }

    /// Release a pending claim after startup fails. Keep the native ID for a later retry.
    pub fn fail_start(&self, run: &Run) -> Result<()> {
        self.end_run(run, RunEnd::FailedStart)
    }

    /// Release the claim after the process exits, including when another account is active.
    pub fn finish(&self, run: &Run) -> Result<()> {
        self.end_run(run, RunEnd::ProcessExited)
    }

    fn end_run(&self, run: &Run, end: RunEnd) -> Result<()> {
        // An exit callback holds the original claim. It can only release that run's token.
        run.check_workbench(self.0)?;
        self.0.store().end_custom_run(&run.scope, run.id(), run.token, end)
    }
}

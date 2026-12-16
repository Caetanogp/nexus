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

#[cfg(target_os = "linux")]
pub(super) struct LaunchTarget<'a> {
    pub(super) project_id: String,
    kind: LaunchKind<'a>,
}

#[cfg(target_os = "linux")]
enum LaunchKind<'a> {
    Fresh { title: &'a str },
    Resume { id: &'a str },
}

/// A handle for a saved run. Event delivery checks its owner against the current account.
pub struct Run {
    id: String,
    scope: HistoryScope,
    token: Uuid,
    owner_epoch: u64,
    workbench: Weak<Inner>,
}

impl Run {
    fn new(workbench: &Workbench, id: String, scope: HistoryScope, token: Uuid, owner_epoch: u64) -> Self {
        Self {
            id,
            scope,
            token,
            owner_epoch,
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

    #[cfg(target_os = "linux")]
    fn belongs_to(&self, scope: &str, owner: LocalScope, epoch: u64) -> bool {
        epoch == self.owner_epoch
            && HistoryScope::new(scope, owner.installation, owner.user).as_ref() == Ok(&self.scope)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn scoped_title(&self, store: &Store, project: &str) -> Result<Option<String>> {
        store.custom_claim_title(&self.scope, &self.id, self.token, project)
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
    #[cfg(target_os = "linux")]
    PeerInputClosed,
    Owner(String),
    Operation(String),
}

impl AccessError {
    pub(super) fn message(self) -> String {
        match self {
            Self::Owner(message) | Self::Operation(message) => message,
            #[cfg(target_os = "linux")]
            Self::PeerInputClosed => "The local ACP agent closed its input.".into(),
        }
    }

    #[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
    fn with_owner<T>(&self, operation: impl FnOnce(&Store, LocalScope, HistoryScope, u64) -> Result<T>) -> Result<T> {
        self.with_owner_matching(None, operation)
    }

    fn with_owner_matching<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(&Store, LocalScope, HistoryScope, u64) -> Result<T>,
    ) -> Result<T> {
        self.access(expected, |store, owner, scope, epoch| {
            Ok(operation(store, owner, scope, epoch)?)
        })
        .map_err(AccessError::message)
    }

    fn access<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(&Store, LocalScope, HistoryScope, u64) -> std::result::Result<T, AccessError>,
    ) -> std::result::Result<T, AccessError> {
        let recovery = self.0.inner.custom_recovery.as_ref().ok_or(super::LOCAL_ONLY)?;
        self.with_trusted_owner(expected, |owner, scope, epoch| {
            let store = self.0.store();
            recovery
                .lock()
                .map_err(|_| super::LOCAL_ONLY)?
                .recover(&store, &scope)?;
            operation(&store, owner, scope, epoch)
        })
    }

    fn with_trusted_owner<T>(
        &self,
        expected: Option<(&HistoryScope, &'static str)>,
        operation: impl FnOnce(LocalScope, HistoryScope, u64) -> std::result::Result<T, AccessError>,
    ) -> std::result::Result<T, AccessError> {
        let wb = self.0;
        let mut operation = Some(operation);
        let mut result = Err(AccessError::Owner(super::LOCAL_ONLY.into()));
        wb.inner
            .host
            .with_local_acp_owner(&mut |scope, owner, epoch| {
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
                        operation(owner, scope, epoch)
                    })();
                }
            })
            .map_err(AccessError::Owner)?;
        result
    }

    #[cfg(target_os = "linux")]
    pub(super) fn with_dispatch_owner<T>(
        &self,
        run: &Run,
        dispatch: impl FnOnce() -> T,
    ) -> std::result::Result<T, AccessError> {
        run.check_workbench(self.0)?;
        self.with_run_owner(run, dispatch)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn with_run_owner<T>(
        &self,
        run: &Run,
        effect: impl FnOnce() -> T,
    ) -> std::result::Result<T, AccessError> {
        if self.0.config().scope != run.scope.workbench() {
            return Err(AccessError::Owner(super::LOCAL_ONLY.into()));
        }
        let mut effect = Some(effect);
        let mut result = None;
        self.0
            .inner
            .host
            .with_local_acp_effect(&mut |scope, owner, epoch| {
                if run.belongs_to(scope, owner, epoch)
                    && let Some(effect) = effect.take()
                {
                    result = Some(effect());
                }
            })
            .map_err(AccessError::Owner)?;
        result.ok_or_else(|| AccessError::Owner("The active account does not own this custom session.".into()))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn append_dispatched_approval(
        &self,
        run: &Run,
        dispatched: &super::DispatchedApproval,
        status: ThreadStatus,
    ) -> Result<(i64, WbEvent)> {
        run.check_workbench(self.0)?;
        let event = dispatched.event();
        // The complete reply is already in the pipe. Record it against that exact claim
        // even if the owner withdrew.
        let seq = self
            .0
            .store()
            .append_custom(&run.scope, run.id(), run.token, crate::now_ms(), &event, status)?;
        Ok((seq, event))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn publish_scoped(&self, run: &Run, publish: impl FnOnce()) {
        if self.0.config().scope != run.scope.workbench() {
            return;
        }
        let mut publish = Some(publish);
        self.0
            .inner
            .host
            .with_local_acp_publication(&mut |scope, owner, epoch| {
                if run.belongs_to(scope, owner, epoch)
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
        self.with_owner(|_, owner, scope, epoch| {
            let revision = approved(profiles, profile, owner)?.revision();
            Ok(LaunchRequest {
                profile,
                revision,
                scope,
                owner_epoch: epoch,
            })
        })
    }

    /// Verify the selected approval and owner immediately before preparing a start.
    pub fn prepare<'a>(&self, request: LaunchRequest, profiles: &'a mut Profiles) -> Result<Start<'a>> {
        let expected = request.scope.clone();
        self.with_owner_matching(Some((&expected, SELECTION_OWNER_CHANGED)), |_, owner, scope, epoch| {
            request.resolve(scope, owner, epoch, profiles, None)
        })
    }

    /// Record a fresh start before the agent supplies a native ID.
    pub fn record_start(&self, start: &Start<'_>, project_id: &str, title: &str) -> Result<Run> {
        self.with_owner(|store, _, scope, epoch| {
            if scope != start.scope || epoch != start.owner_epoch || start.native_id().is_some() {
                return Err("Prepare a fresh start for the active account.".into());
            }
            let token = Uuid::new_v4();
            let id = store.insert_custom(start, project_id, title, token)?;
            Ok(Run::new(self.0, id, scope, token, epoch))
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
        let changed = "The active account does not own this custom session.";
        self.access(Some((&run.scope, changed)), |store, _, scope, epoch| {
            if run.owner_epoch != epoch {
                return Err(AccessError::Owner(changed.into()));
            }
            Ok(operation(store, &scope)?)
        })
    }

    pub fn threads(&self) -> Result<Vec<CustomThread>> {
        self.with_owner(|store, _, scope, _| store.custom_threads(&scope))
    }

    pub fn events(&self, id: &str) -> Result<Vec<CustomEvent>> {
        self.with_owner(|store, _, scope, _| store.custom_events(&scope, id))
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.with_owner(|store, _, scope, _| store.delete_custom(&scope, id))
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
        self.with_owner(|store, owner, scope, epoch| {
            Self::resume_claim(self.0, store, (owner, epoch), scope, id, profiles)
        })
    }

    fn resume_selection(scope: &HistoryScope, epoch: u64, thread: &CustomThread) -> Result<(LaunchRequest, String)> {
        let profile = ProfileId::parse(&thread.profile).ok_or("Unknown custom session profile.")?;
        let revision = Uuid::parse_str(&thread.revision).map_err(|_| "Unknown profile approval revision.")?;
        let native_id = thread
            .native_id
            .clone()
            .ok_or("This session stopped before the agent supplied its session ID.")?;
        Ok((
            LaunchRequest {
                profile,
                revision,
                scope: scope.clone(),
                owner_epoch: epoch,
            },
            native_id,
        ))
    }

    fn resume_claim<'a>(
        wb: &Workbench,
        store: &Store,
        (owner, epoch): (LocalScope, u64),
        scope: HistoryScope,
        id: &str,
        profiles: &'a mut Profiles,
    ) -> Result<(Start<'a>, Run)> {
        let token = Uuid::new_v4();
        let start = store.claim_custom_resume(&scope, id, token, |thread| {
            let (selection, native_id) = Self::resume_selection(&scope, epoch, &thread)?;
            selection.resolve(scope.clone(), owner, epoch, profiles, Some(native_id))
        })?;
        Ok((start, Run::new(wb, id.into(), scope, token, epoch)))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn plan_launch<'a, 'b>(
        &self,
        request: super::StartLocal<'b>,
        profiles: &'a mut Profiles,
    ) -> Result<(Start<'a>, LaunchTarget<'b>)> {
        let expected = match &request {
            super::StartLocal::Fresh { selection, .. } => Some(selection.scope.clone()),
            super::StartLocal::Resume { .. } => None,
        };
        let (selection, scope, owner, epoch, native_id, target) = self.with_owner_matching(
            expected.as_ref().map(|scope| (scope, SELECTION_OWNER_CHANGED)),
            |store, owner, scope, epoch| {
                profiles.check_persisted_scope(scope.workbench(), owner)?;
                let (selection, native_id, target) = match request {
                    super::StartLocal::Fresh {
                        selection,
                        project_id,
                        title,
                    } => (
                        selection,
                        None,
                        LaunchTarget {
                            project_id: project_id.into(),
                            kind: LaunchKind::Fresh { title },
                        },
                    ),
                    super::StartLocal::Resume { id } => {
                        let thread = store.custom_thread(&scope, id)?;
                        let (selection, native_id) = Self::resume_selection(&scope, epoch, &thread)?;
                        (
                            selection,
                            Some(native_id),
                            LaunchTarget {
                                project_id: thread.project_id,
                                kind: LaunchKind::Resume { id },
                            },
                        )
                    }
                };
                Ok((selection, scope, owner, epoch, native_id, target))
            },
        )?;
        Ok((selection.resolve(scope, owner, epoch, profiles, native_id)?, target))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn launch(
        &self,
        start: &Start<'_>,
        target: LaunchTarget<'_>,
        start_process: impl FnOnce(&Store, Run) -> Result<super::LocalProcess>,
    ) -> Result<super::LocalProcess> {
        self.with_owner_matching(
            Some((&start.scope, SELECTION_OWNER_CHANGED)),
            |store, _, scope, epoch| {
                if start.owner_epoch != epoch {
                    return Err(SELECTION_OWNER_CHANGED.into());
                }
                let token = Uuid::new_v4();
                let id = match target.kind {
                    LaunchKind::Fresh { title } => store.insert_custom(start, &target.project_id, title, token)?,
                    LaunchKind::Resume { id } => {
                        store.claim_custom_resume(&scope, id, token, |thread| {
                            if ProfileId::parse(&thread.profile) != Some(start.profile.id())
                                || Uuid::parse_str(&thread.revision).ok() != Some(start.profile.revision())
                                || thread.native_id.as_deref() != start.native_id()
                                || thread.project_id != target.project_id
                            {
                                return Err("This custom session changed before resume.".into());
                            }
                            Ok(())
                        })?;
                        id.into()
                    }
                };
                let run = Run::new(self.0, id.clone(), scope.clone(), token, epoch);
                match start_process(store, run) {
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

    #[cfg(target_os = "linux")]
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
        result
    }

    fn end_run(&self, run: &Run, end: RunEnd) -> Result<()> {
        // An exit callback holds the original claim. It can only release that run's token.
        run.check_workbench(self.0)?;
        self.0.store().end_custom_run(&run.scope, run.id(), run.token, end)
    }
}

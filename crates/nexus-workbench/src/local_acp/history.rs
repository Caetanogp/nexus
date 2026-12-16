use super::{LaunchRequest, SessionIdentity, Start, approved};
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
}

impl History<'_> {
    fn with_owner<T>(&self, operation: impl FnOnce(&Store, LocalScope, HistoryScope) -> Result<T>) -> Result<T> {
        let wb = self.0;
        let recovery = wb.inner.custom_recovery.as_ref().ok_or(super::LOCAL_ONLY)?;
        let mut operation = Some(operation);
        let mut result = Err(super::LOCAL_ONLY.into());
        wb.inner.host.with_local_acp_owner(&mut |scope, owner| {
            if let Some(operation) = operation.take() {
                result = if scope == wb.config().scope {
                    HistoryScope::new(scope, owner.installation, owner.user).and_then(|scope| {
                        let store = wb.store();
                        {
                            let mut recovered = recovery.lock().unwrap_or_else(|err| err.into_inner());
                            if recovered.lock.is_none() {
                                recovered.lock = store.lock_custom_history()?;
                            }
                            if !recovered.scopes.contains(&scope) {
                                // The process owns the store. Recover only this account, even if sign-in happened
                                // after startup. Remote cleanup stays pending in its separate ledger.
                                store.recover_custom(&scope)?;
                                recovered.scopes.insert(scope.clone());
                            }
                        }
                        operation(&store, owner, scope)
                    })
                } else {
                    Err("The active account changed before accessing custom history.".into())
                };
            }
        })?;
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
        self.with_owner(|_, owner, scope| request.resolve(scope, owner, profiles, None))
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
        self.with_run(run, |store, scope| {
            store.bind_custom_native(scope, run.id(), run.token, native_id)
        })
    }

    pub fn append(&self, run: &Run, at: i64, event: &WbEvent, status: ThreadStatus) -> Result<i64> {
        self.with_run(run, |store, scope| {
            store.append_custom(scope, run.id(), run.token, at, event, status)
        })
    }

    fn with_run<T>(&self, run: &Run, operation: impl FnOnce(&Store, &HistoryScope) -> Result<T>) -> Result<T> {
        run.check_workbench(self.0)?;
        self.with_owner(|store, _, scope| {
            if scope != run.scope {
                return Err("The active account does not own this custom session.".into());
            }
            operation(store, &scope)
        })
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
        self.with_owner(|store, owner, scope| {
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
            Ok((start, Run::new(self.0, id.into(), scope, token)))
        })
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

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use nexus_desktop_gateway::{Account, backend::ExecutionAuthority};
use nexus_workbench::{
    Workbench,
    acp_profile::{LocalScope, Profile, ProfileId, Profiles},
    local_acp::{GrantOwnerError, LOCAL_ONLY, UNAVAILABLE},
};

use super::{CodeRunner, GpuiHost};

pub(super) struct Owner {
    dir: PathBuf,
    active: Mutex<Active>,
    in_flight: Mutex<()>,
    profile_work: Mutex<()>,
    drain: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Active {
    epoch: u64,
    ready: Option<Ready>,
}

impl Active {
    fn withdraw(&mut self, wb: &Workbench) -> u64 {
        wb.request_stop_local_acp();
        self.ready = None;
        self.epoch += 1;
        self.epoch
    }
}

#[derive(Clone)]
struct Ready {
    account: Candidate,
    owner: LocalScope,
}

#[derive(Clone)]
struct Candidate {
    scope: String,
    person: String,
    organization: String,
    authority: ExecutionAuthority,
}

fn unit_gate(gate: &Mutex<()>) -> MutexGuard<'_, ()> {
    // The gate carries no state that a panicking callback could leave inconsistent.
    gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Owner {
    pub(super) fn enabled(data: &std::path::Path, disk: bool) -> Option<Self> {
        if !disk || !crate::services::config::local_acp_enabled() || !crate::services::local_acp::allowed_policy() {
            return None;
        }
        Some(Self::new(data.join("local-acp")))
    }

    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            active: Mutex::default(),
            in_flight: Mutex::default(),
            profile_work: Mutex::default(),
            drain: tokio::sync::Mutex::default(),
        }
    }

    fn withdraw(&self, wb: &Workbench) -> u64 {
        let mut active = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        active.withdraw(wb)
    }

    fn wait_for_admissions(&self) {
        // Profile callbacks can enter Workbench launch and history. Acquire their gate first.
        let _profiles = unit_gate(&self.profile_work);
        let _launch = unit_gate(&self.in_flight);
    }
}

impl CodeRunner {
    /// Trust only a current account read accepted by Desktop. Organization policy for custom ACP is unavailable.
    pub fn set_local_acp_account(&self, account: &Account, gateway: &str, authority: Option<ExecutionAuthority>) {
        let Some(owner) = &self.host.local_acp else { return };
        let candidate = self.host.local_acp_candidate(account, gateway, authority);
        if let Ok(active) = owner.active.lock()
            && let Some((ready, candidate)) = active.ready.as_ref().zip(candidate.as_ref())
            && ready.account.authority.current()
            && ready.account.scope == candidate.scope
            && ready.account.person == candidate.person
            && ready.account.organization == candidate.organization
        {
            return;
        }
        self.replace_local_acp_account(candidate);
    }

    pub fn clear_local_acp_account(&self) {
        self.replace_local_acp_account(None);
    }

    fn replace_local_acp_account(&self, candidate: Option<Candidate>) {
        let Some(owner) = &self.host.local_acp else { return };
        let (wb, host) = (self.api.workbench().clone(), self.host.clone());
        let epoch = owner.withdraw(&wb);
        self.runtime.spawn(async move {
            if let Err(error) = host.transition_local_acp(wb, epoch, candidate).await {
                log::debug!("local ACP account transition: {error}");
            }
        });
    }

    pub(super) fn drain_local_acp_at_shutdown(&self) {
        if let Some(owner) = &self.host.local_acp {
            let wb = self.api.workbench();
            owner.withdraw(wb);
            owner.wait_for_admissions();
            self.runtime.block_on(wb.drain_local_acp());
        }
    }

    /// Use the account's own registry off the UI thread. Values come from local configuration.
    /// Refresh profile data when the account becomes active again.
    pub async fn with_local_acp_profiles<T: Send + 'static>(
        &self,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String> + Send + 'static,
        operation: impl FnOnce(&Workbench, LocalScope, &mut Profiles) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let wb = self.api.workbench().clone();
        self.host
            .use_local_acp_profiles(&self.runtime, values, move |owner, profiles| {
                operation(&wb, owner, profiles)
            })
            .await
    }
}

impl GpuiHost {
    fn local_acp_candidate(
        &self,
        account: &Account,
        gateway: &str,
        authority: Option<ExecutionAuthority>,
    ) -> Option<Candidate> {
        let scope = format!("{gateway}|{}", account.org);
        let authority =
            authority.filter(|authority| authority.current() && account.personal && self.scope() == scope)?;
        let person = account.person_id.clone().filter(|id| !id.is_empty())?;
        let organization = account.org_id.clone().filter(|id| !id.is_empty())?;
        Some(Candidate {
            scope,
            person,
            organization,
            authority,
        })
    }

    async fn transition_local_acp(
        self: std::sync::Arc<Self>,
        wb: Workbench,
        epoch: u64,
        candidate: Option<Candidate>,
    ) -> Result<(), String> {
        let owner = self.local_acp.as_ref().ok_or(UNAVAILABLE)?;
        let _transition = owner.drain.lock().await;
        if !owner.active.lock().is_ok_and(|active| active.epoch == epoch) {
            return Err(LOCAL_ONLY.into());
        }
        // Wait off the UI thread before admitting the next account.
        let admission = self.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(owner) = &admission.local_acp {
                owner.wait_for_admissions();
            }
        })
        .await
        .map_err(|_| UNAVAILABLE)?;
        wb.drain_local_acp().await;
        let Some(account) = candidate else { return Ok(()) };
        let host = self.clone();
        tokio::task::spawn_blocking(move || host.activate_local_acp(&wb, epoch, account))
            .await
            .map_err(|_| UNAVAILABLE)?
    }

    fn activate_local_acp(&self, wb: &Workbench, epoch: u64, account: Candidate) -> Result<(), String> {
        let owner = self.local_acp.as_ref().ok_or(UNAVAILABLE)?;
        let installation = crate::services::local_acp::installation(&owner.dir)?;
        let _authority = crate::backend::SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
        let mut active = owner.active.lock().map_err(|_| LOCAL_ONLY)?;
        if active.epoch != epoch || !account.authority.current() || account.scope != self.scope() {
            return Err(LOCAL_ONLY.into());
        }
        let local = LocalScope {
            installation,
            user: crate::services::local_acp::person_id(&account.person),
        };
        let path = owner.dir.join("profiles.sqlite3");
        wb.restore_local_acp_scope(&path, &account.scope, local, &account.organization)?;
        active.ready = Some(Ready { account, owner: local });
        Ok(())
    }

    async fn use_local_acp_profiles<T: Send + 'static>(
        self: &std::sync::Arc<Self>,
        runtime: &tokio::runtime::Handle,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String> + Send + 'static,
        operation: impl FnOnce(LocalScope, &mut Profiles) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let epoch = self.local_acp_admission()?.0;
        let host = self.clone();
        let result = runtime
            .spawn_blocking(move || {
                let owner = host.local_acp.as_ref().ok_or(UNAVAILABLE)?;
                let _profiles = unit_gate(&owner.profile_work);
                let ready = host.require_local_acp_epoch(epoch)?;
                let mut profiles = Profiles::open(
                    &owner.dir.join("profiles.sqlite3"),
                    &ready.account.scope,
                    ready.owner,
                    values,
                )?;
                host.require_local_acp_epoch(epoch)?;
                operation(ready.owner, &mut profiles)
            })
            .await
            .map_err(|_| "Could not open local ACP profiles.")?;
        // A finished worker may have been waiting for the caller while Desktop switched owners.
        self.require_local_acp_epoch(epoch)?;
        result
    }

    fn require_local_acp_epoch(&self, epoch: u64) -> Result<Ready, String> {
        let (current, ready) = self.local_acp_admission()?;
        (current == epoch).then_some(ready).ok_or_else(|| LOCAL_ONLY.into())
    }

    fn local_acp_admission(&self) -> Result<(u64, Ready), String> {
        let owner = self.local_acp.as_ref().ok_or(UNAVAILABLE)?;
        let active = owner.active.lock().map_err(|_| LOCAL_ONLY)?;
        Ok((active.epoch, self.ready_local_acp(&active)?.clone()))
    }

    fn ready_local_acp<'a>(&self, active: &'a Active) -> Result<&'a Ready, String> {
        current_owner(active.ready.as_ref(), &self.scope()).map_err(|_| LOCAL_ONLY.into())
    }

    pub(super) fn local_acp_publication(&self, publish: impl FnOnce(&str, LocalScope, u64)) -> Result<(), String> {
        self.local_acp_effect(publish)
    }

    pub(super) fn local_acp_effect(&self, effect: impl FnOnce(&str, LocalScope, u64)) -> Result<(), String> {
        let owner = self.local_acp.as_ref().ok_or(UNAVAILABLE)?;
        let _authority = crate::backend::SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
        // Keep the owner stable across the effect. The callback must avoid store access.
        let active = owner.active.lock().map_err(|_| LOCAL_ONLY)?;
        let ready = self.ready_local_acp(&active)?;
        effect(&ready.account.scope, ready.owner, active.epoch);
        Ok(())
    }

    pub(super) fn local_acp_owner<T>(&self, action: impl FnOnce(&str, LocalScope, u64) -> T) -> Result<T, String> {
        let owner = self.local_acp.as_ref().ok_or(UNAVAILABLE)?;
        if !crate::services::local_acp::allowed_policy() {
            return Err(LOCAL_ONLY.into());
        }
        let _in_flight = unit_gate(&owner.in_flight);
        let (epoch, ready) = {
            let _authority = crate::backend::SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
            self.local_acp_admission()?
        };
        Ok(action(&ready.account.scope, ready.owner, epoch))
    }

    pub(super) fn try_local_acp_owner(
        &self,
        action: impl FnOnce(&str, LocalScope, u64),
    ) -> Result<(), GrantOwnerError> {
        let owner = self.local_acp.as_ref().ok_or(GrantOwnerError::Withdrawn)?;
        if !crate::services::local_acp::allowed_policy() {
            return Err(GrantOwnerError::Withdrawn);
        }
        let _authority = crate::backend::SESSION_AUTH_TRANSITION
            .try_read()
            .map_err(admission_error)?;
        let _in_flight = match owner.in_flight.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err(GrantOwnerError::Busy),
        };
        let active = owner.active.try_lock().map_err(admission_error)?;
        let scope = self.scope.try_read().map_err(admission_error)?.clone().into_text();
        let ready = current_owner(active.ready.as_ref(), &scope)?;
        action(&ready.account.scope, ready.owner, active.epoch);
        Ok(())
    }
}

fn current_owner<'a>(ready: Option<&'a Ready>, scope: &str) -> Result<&'a Ready, GrantOwnerError> {
    ready
        .filter(|ready| ready.account.authority.current() && scope == ready.account.scope)
        .ok_or(GrantOwnerError::Withdrawn)
}

fn admission_error<T>(error: std::sync::TryLockError<T>) -> GrantOwnerError {
    match error {
        std::sync::TryLockError::WouldBlock => GrantOwnerError::Busy,
        std::sync::TryLockError::Poisoned(_) => GrantOwnerError::Withdrawn,
    }
}

#[cfg(all(test, unix))]
mod tests;

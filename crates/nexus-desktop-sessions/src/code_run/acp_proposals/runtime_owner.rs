#[cfg(all(test, target_os = "linux"))]
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use nexus_task::SpawnBoxed;
#[cfg(all(test, target_os = "linux"))]
use nexus_workbench::acp_profile::{Profile, ProfileId, Profiles};
use nexus_workbench::{
    Workbench,
    acp_profile::LocalScope,
    local_acp::{LOCAL_ONLY, UNAVAILABLE},
};
use uuid::Uuid;

use super::{AccountBinding, Adapter, Control, SESSION_AUTH_TRANSITION, local_acp};
use crate::code_run::{CodeRunner, GpuiHost};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Admission {
    Pending,
    Ready,
    Updating,
    Closed,
}

#[derive(Default)]
pub(super) struct Owner {
    in_flight: RwLock<()>,
    profile_work: RwLock<()>,
    #[cfg(all(test, target_os = "linux"))]
    draining: tokio::sync::Notify,
    #[cfg(all(test, target_os = "linux"))]
    activated: tokio::sync::Notify,
    drain: tokio::sync::Mutex<()>,
    #[cfg(test)]
    test_policy: Option<std::sync::atomic::AtomicBool>,
}

struct Admitted {
    #[cfg(all(test, target_os = "linux"))]
    epoch: Uuid,
    scope: String,
    owner: LocalScope,
}

impl Owner {
    pub(super) fn allowed_policy(&self) -> bool {
        #[cfg(test)]
        if let Some(policy) = &self.test_policy {
            return policy.load(std::sync::atomic::Ordering::SeqCst);
        }
        local_acp::allowed_policy()
    }

    fn wait_for_admissions(&self) {
        // Profile callbacks can enter Workbench launch and history.
        let _profiles = self
            .profile_work
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _launch = self.in_flight.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

impl Control {
    fn account_at(&self, epoch: Uuid) -> Result<&AccountBinding, String> {
        self.account
            .as_ref()
            .filter(|account| self.epoch == epoch && account.current())
            .ok_or_else(|| LOCAL_ONLY.into())
    }

    fn ready(&self) -> Result<(&str, LocalScope), String> {
        if self.runtime != Admission::Ready {
            return Err(LOCAL_ONLY.into());
        }
        let account = self.account_at(self.epoch)?;
        Ok((&account.scope, account.local_scope().ok_or(LOCAL_ONLY)?))
    }
}

impl Adapter {
    async fn drain_runs(self: &Arc<Self>, wb: &Workbench) -> Result<(), String> {
        #[cfg(all(test, target_os = "linux"))]
        self.runtime_owner.draining.notify_one();
        let adapter = self.clone();
        nexus_task::spawn_blocking(move || adapter.runtime_owner.wait_for_admissions())
            .await
            .map_err(|_| UNAVAILABLE)?;
        wb.drain_local_acp().await;
        Ok(())
    }

    async fn transition(self: Arc<Self>, wb: Workbench, epoch: Uuid) -> Result<(), String> {
        let _transition = self.runtime_owner.drain.lock().await;
        {
            let control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
            if control.epoch != epoch {
                return Err(LOCAL_ONLY.into());
            }
            if control.runtime == Admission::Ready {
                return Ok(());
            }
        }
        self.drain_runs(&wb).await?;
        if self
            .control
            .lock()
            .is_ok_and(|control| control.account_at(epoch).is_ok())
        {
            let adapter = self.clone();
            nexus_task::spawn_blocking(move || {
                let result = adapter.activate(&wb, epoch);
                if let Err(error) = &result
                    && adapter
                        .control
                        .lock()
                        .is_ok_and(|control| control.account_at(epoch).is_ok())
                {
                    log::warn!("local ACP activation: {error}");
                }
                result
            })
            .await
            .map_err(|_| UNAVAILABLE)??;
        }
        Ok(())
    }

    fn activate(&self, wb: &Workbench, epoch: Uuid) -> Result<(), String> {
        let needs_installation = self
            .control
            .lock()
            .map_err(|_| LOCAL_ONLY)?
            .account_at(epoch)?
            .installation
            .is_none();
        if needs_installation {
            self.prepare_installation(epoch)?;
        }
        let (scope, organization, owner) = {
            let _authority = SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
            let control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
            let account = control.account_at(epoch)?;
            (
                account.scope.clone(),
                account.organization.clone(),
                account.local_scope().ok_or(LOCAL_ONLY)?,
            )
        };
        if self.checked_installation()? != owner.installation {
            return Err(LOCAL_ONLY.into());
        }
        let path = local_acp::profile_database()?;
        wb.restore_local_acp_scope(&path, &scope, owner, &organization)?;
        let installation = self.checked_installation()?;
        let _authority = SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
        let mut control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
        let account = control.account_at(epoch)?;
        if account.local_scope() != Some(owner) || installation != owner.installation {
            return Err(LOCAL_ONLY.into());
        }
        control.runtime = Admission::Ready;
        #[cfg(all(test, target_os = "linux"))]
        self.runtime_owner.activated.notify_one();
        Ok(())
    }

    pub(super) fn checked_installation(&self) -> Result<Uuid, String> {
        if !self.runtime_owner.allowed_policy() {
            return Err(LOCAL_ONLY.into());
        }
        local_acp::current_installation(&self.dir)
    }

    fn admission(&self, installation: Uuid) -> Result<Admitted, String> {
        let control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
        let (scope, owner) = control.ready()?;
        if owner.installation != installation {
            return Err(LOCAL_ONLY.into());
        }
        Ok(Admitted {
            #[cfg(all(test, target_os = "linux"))]
            epoch: control.epoch,
            scope: scope.to_owned(),
            owner,
        })
    }

    #[cfg(all(test, target_os = "linux"))]
    fn require_epoch(&self, epoch: Uuid, installation: Uuid) -> Result<Admitted, String> {
        let admitted = self.admission(installation)?;
        (admitted.epoch == epoch)
            .then_some(admitted)
            .ok_or_else(|| LOCAL_ONLY.into())
    }

    #[cfg(all(test, target_os = "linux"))]
    async fn use_profiles<T: Send + 'static>(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String> + Send + 'static,
        operation: impl FnOnce(LocalScope, &mut Profiles) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let installation = self.checked_installation()?;
        let epoch = self.admission(installation)?.epoch;
        let adapter = self.clone();
        let result = runtime
            .spawn_blocking_boxed(move || {
                let installation = adapter.checked_installation()?;
                let _profiles = adapter.runtime_owner.profile_work.read().map_err(|_| LOCAL_ONLY)?;
                let ready = adapter.require_epoch(epoch, installation)?;
                let path = local_acp::profile_database()?;
                let mut profiles = Profiles::open(&path, &ready.scope, ready.owner, values)?;
                adapter.require_epoch(epoch, installation)?;
                operation(ready.owner, &mut profiles)
            })
            .await
            .map_err(|_| "Could not open local ACP profiles.")?;
        self.require_epoch(epoch, self.checked_installation()?)?;
        result
    }

    fn with_owner<T>(&self, action: impl FnOnce(&str, LocalScope) -> T) -> Result<T, String> {
        let installation = self.checked_installation()?;
        let _in_flight = self.runtime_owner.in_flight.try_read().map_err(|_| LOCAL_ONLY)?;
        let _authority = SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
        let admitted = self.admission(installation)?;
        Ok(action(&admitted.scope, admitted.owner))
    }

    fn with_publication(&self, publish: impl FnOnce(&str, LocalScope)) -> Result<(), String> {
        let _authority = SESSION_AUTH_TRANSITION.read().map_err(|_| LOCAL_ONLY)?;
        // Keep the final account check and broadcast in the same epoch.
        let control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
        let (scope, owner) = control.ready()?;
        publish(scope, owner);
        Ok(())
    }

    fn close(&self, wb: &Workbench, update: bool) {
        let mut control = self.control.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let resume_on_cancel = update && control.runtime != Admission::Closed;
        control.reset_account(None);
        control.runtime = if resume_on_cancel {
            Admission::Updating
        } else {
            Admission::Closed
        };
        self.proposals.set_owner(None);
        control.receipts = Default::default();
        self.control.clear_poison();
        wb.request_stop_local_acp();
    }
}

impl CodeRunner {
    pub(super) fn update_acp_account(&self, adapter: &Arc<Adapter>, account: Option<AccountBinding>) {
        let wb = self.api.workbench();
        let Some(epoch) = adapter.set_account(account, || wb.request_stop_local_acp()) else {
            return;
        };
        let (wb, adapter) = (wb.clone(), adapter.clone());
        self.runtime.spawn_boxed(async move {
            if let Err(error) = adapter.transition(wb, epoch).await {
                log::debug!("local ACP account transition: {error}");
            }
        });
    }

    pub(in crate::code_run) fn reopen_local_acp_after_cancelled_update(&self) {
        if let Some(adapter) = &self.host.acp_proposals
            && let Ok(mut control) = adapter.control.lock()
            && control.runtime == Admission::Updating
        {
            control.runtime = Admission::Pending;
        }
    }

    pub(in crate::code_run) async fn drain_local_acp_at_shutdown(&self, wb: &Workbench, update: bool) {
        if let Some(adapter) = &self.host.acp_proposals {
            adapter.close(wb, update);
            let _transition = adapter.runtime_owner.drain.lock().await;
            if let Err(error) = adapter.drain_runs(wb).await {
                log::warn!("local ACP shutdown: {error}");
            }
        }
    }
}

impl GpuiHost {
    pub(in crate::code_run) fn local_acp_owner<T>(
        &self,
        action: impl FnOnce(&str, LocalScope) -> T,
    ) -> Result<T, String> {
        self.acp_proposals.as_ref().ok_or(UNAVAILABLE)?.with_owner(action)
    }

    pub(in crate::code_run) fn local_acp_publication(
        &self,
        publish: impl FnOnce(&str, LocalScope),
    ) -> Result<(), String> {
        self.acp_proposals
            .as_ref()
            .ok_or(UNAVAILABLE)?
            .with_publication(publish)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;

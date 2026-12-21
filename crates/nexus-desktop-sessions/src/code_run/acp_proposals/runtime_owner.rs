use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use nexus_task::SpawnBoxed;
use nexus_workbench::acp_profile::{Profile, ProfileId, Profiles};
use nexus_workbench::{
    Workbench,
    acp_profile::LocalScope,
    local_acp::{LOCAL_ONLY, UNAVAILABLE},
};
use uuid::Uuid;

use super::{AccountBinding, Adapter, Control, SESSION_AUTH_TRANSITION, local_acp};
use crate::code_run::{CodeEvent, CodeRunner, GpuiHost};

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
    sidebar: std::sync::Mutex<SidebarAdmission>,
    sidebar_check: std::sync::Mutex<()>,
    #[cfg(test)]
    test_policy: Option<std::sync::atomic::AtomicBool>,
}

#[derive(Default)]
struct SidebarAdmission {
    watching: bool,
    epoch: Option<Uuid>,
    rows: Option<SidebarRows>,
}

struct SidebarRows {
    epoch: Uuid,
    revision: u64,
    rows: Vec<crate::code_run::LocalSession>,
}

struct Admitted {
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
        self.control
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .runs
            .clear();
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
            epoch: control.epoch,
            scope: scope.to_owned(),
            owner,
        })
    }

    fn require_epoch(&self, epoch: Uuid, installation: Uuid) -> Result<Admitted, String> {
        let admitted = self.admission(installation)?;
        (admitted.epoch == epoch)
            .then_some(admitted)
            .ok_or_else(|| LOCAL_ONLY.into())
    }

    pub(in crate::code_run) async fn use_profiles<T: Send + 'static>(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String> + Send + 'static,
        operation: impl FnOnce(&Self, Uuid, LocalScope, &mut Profiles) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        self.run_operation(runtime, |adapter, epoch, installation| {
            let (owner, mut profiles) = adapter.open_profiles(epoch, installation, values)?;
            operation(adapter, epoch, owner, &mut profiles)
        })
        .await
    }

    pub(in crate::code_run) fn open_profiles(
        &self,
        epoch: Uuid,
        installation: Uuid,
        values: impl FnMut(ProfileId, &Profile) -> BTreeMap<String, String>,
    ) -> Result<(LocalScope, Profiles), String> {
        let ready = self.require_epoch(epoch, installation)?;
        let path = local_acp::profile_database()?;
        let profiles = Profiles::open(&path, &ready.scope, ready.owner, values)?;
        self.require_epoch(epoch, installation)?;
        Ok((ready.owner, profiles))
    }

    pub(in crate::code_run) fn sidebar_rows(
        &self,
        epoch: Uuid,
        revision: u64,
    ) -> Option<Vec<crate::code_run::LocalSession>> {
        let sidebar = self.runtime_owner.sidebar.lock().ok()?;
        let cached = sidebar.rows.as_ref()?;
        (cached.epoch == epoch && cached.revision == revision).then(|| cached.rows.clone())
    }

    pub(in crate::code_run) fn remember_sidebar_rows(
        &self,
        epoch: Uuid,
        revision: u64,
        rows: &[crate::code_run::LocalSession],
    ) {
        if let Ok(mut sidebar) = self.runtime_owner.sidebar.lock()
            && sidebar.epoch == Some(epoch)
        {
            sidebar.rows = Some(SidebarRows {
                epoch,
                revision,
                rows: rows.to_vec(),
            });
        }
    }

    pub(in crate::code_run) fn sidebar_epoch(&self, scope: &str) -> Option<Uuid> {
        let control = self.control.lock().ok()?;
        let (active, _) = control.ready().ok()?;
        let checked = self.runtime_owner.sidebar.lock().ok()?.epoch;
        checked.filter(|epoch| active == scope && *epoch == control.epoch)
    }

    pub(in crate::code_run) fn check_sidebar_admission(&self, keep_running: &dyn Fn() -> bool) -> bool {
        let _check = self
            .runtime_owner
            .sidebar_check
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let epoch = self.ready_epoch().ok().filter(|epoch| {
            !keep_running()
                && self
                    .checked_installation()
                    .is_ok_and(|installation| self.require_epoch(*epoch, installation).is_ok())
        });
        let mut sidebar = self.runtime_owner.sidebar.lock().unwrap_or_else(|err| err.into_inner());
        let changed = std::mem::replace(&mut sidebar.epoch, epoch) != epoch;
        if changed {
            sidebar.rows = None;
        }
        changed
    }

    fn ready_epoch(&self) -> Result<Uuid, String> {
        let control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
        control.ready()?;
        Ok(control.epoch)
    }

    pub(in crate::code_run) async fn run_operation<T: Send + 'static>(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        operation: impl FnOnce(&Self, Uuid, Uuid) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let epoch = self.ready_epoch()?;
        let adapter = self.clone();
        let result = runtime
            .spawn_blocking_boxed(move || adapter.with_operation(epoch, operation))
            .await
            .map_err(|_| UNAVAILABLE)?;
        if self.ready_epoch()? != epoch {
            return Err(LOCAL_ONLY.into());
        }
        result
    }

    pub(in crate::code_run) fn with_profile_read<T>(
        &self,
        read: impl FnOnce(LocalScope, &Profiles) -> T,
    ) -> Result<T, String> {
        self.with_operation(self.ready_epoch()?, |adapter, epoch, installation| {
            let ready = adapter.require_epoch(epoch, installation)?;
            let path = local_acp::existing_profile_database()?;
            let profiles = Profiles::open_read_only(&path, &ready.scope, ready.owner)?;
            Ok(read(ready.owner, &profiles))
        })
    }

    fn with_operation<T>(
        &self,
        epoch: Uuid,
        operation: impl FnOnce(&Self, Uuid, Uuid) -> Result<T, String>,
    ) -> Result<T, String> {
        let installation = self.checked_installation()?;
        let _profiles = self.runtime_owner.profile_work.read().map_err(|_| LOCAL_ONLY)?;
        self.require_epoch(epoch, installation)?;
        let result = operation(self, epoch, installation);
        self.require_epoch(epoch, self.checked_installation()?)?;
        result
    }

    pub(in crate::code_run) fn with_runs<T>(
        &self,
        epoch: Uuid,
        action: impl FnOnce(&mut crate::code_run::acp_runs::Runs) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_owner(|_, _| {
            let mut control = self.control.lock().map_err(|_| LOCAL_ONLY)?;
            control.ready()?;
            if control.epoch != epoch {
                return Err(LOCAL_ONLY.into());
            }
            control.runs.retain(|_, process| !process.is_finished());
            action(&mut control.runs)
        })?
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
    fn watch_acp_sidebar(&self, adapter: &Arc<Adapter>) {
        {
            let mut sidebar = adapter
                .runtime_owner
                .sidebar
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if std::mem::replace(&mut sidebar.watching, true) {
                return;
            }
        }
        let adapter = Arc::downgrade(adapter);
        let keep_running = self.keep_running.clone();
        let events = self.host.events();
        let mut history = self.api.workbench().local_acp_history_changes();
        self.runtime.spawn_boxed(async move {
            use futures::StreamExt as _;

            let watch = nexus_task::spawn_blocking(crate::services::wakeups::local_acp_admission_changes)
                .await
                .ok()
                .flatten();
            let (_watcher, mut settings) = watch.unzip();
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
            loop {
                tokio::select! {
                    changed = history.changed() => {
                        if changed.is_err() || events.unbounded_send(CodeEvent::LocalAcpHistoryChanged).is_err() {
                            break;
                        }
                        continue;
                    }
                    _ = interval.tick() => {}
                    change = async {
                        match settings.as_mut() {
                            Some(settings) => settings.next().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        if change.is_none() {
                            settings = None;
                        }
                    }
                }
                let Some(adapter) = adapter.upgrade() else { break };
                let keep_running = keep_running.clone();
                if nexus_task::spawn_blocking(move || adapter.check_sidebar_admission(keep_running.as_ref()))
                    .await
                    .is_ok_and(|changed| changed)
                    && events.unbounded_send(CodeEvent::LocalAcpAdmissionChanged).is_err()
                {
                    break;
                }
            }
        });
    }

    pub fn refresh_acp_sidebar_admission(&self) {
        let Some(adapter) = self.host.acp_proposals.clone() else {
            return;
        };
        let keep_running = self.keep_running.clone();
        let events = self.host.events();
        self.runtime.spawn_blocking_boxed(move || {
            if adapter.check_sidebar_admission(keep_running.as_ref()) {
                let _ = events.unbounded_send(CodeEvent::LocalAcpAdmissionChanged);
            }
        });
    }

    pub(super) fn update_acp_account(&self, adapter: &Arc<Adapter>, account: Option<AccountBinding>) {
        let wb = self.api.workbench();
        let Some(epoch) = adapter.set_account(account, || wb.request_stop_local_acp()) else {
            return;
        };
        self.watch_acp_sidebar(adapter);
        let (wb, adapter, events) = (wb.clone(), adapter.clone(), self.host.events());
        let keep_running = self.keep_running.clone();
        let _ = events.unbounded_send(CodeEvent::LocalAcpAdmissionChanged);
        self.runtime.spawn_boxed(async move {
            if let Err(error) = adapter.clone().transition(wb, epoch).await {
                log::debug!("local ACP account transition: {error}");
            }
            if nexus_task::spawn_blocking(move || adapter.check_sidebar_admission(keep_running.as_ref()))
                .await
                .is_ok_and(|changed| changed)
            {
                let _ = events.unbounded_send(CodeEvent::LocalAcpAdmissionChanged);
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
pub(in crate::code_run) mod tests;

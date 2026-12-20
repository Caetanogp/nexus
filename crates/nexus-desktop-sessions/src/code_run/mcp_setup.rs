//! The direct Desktop runner's MCP settings authority and card answer.

use std::sync::{
    Arc, RwLock, Weak,
    atomic::{AtomicBool, Ordering},
};

use nexus_desktop_gateway::account::AccountGateway;
use nexus_desktop_services::mcp_setup as settings;
use nexus_task::SpawnBoxed;
use nexus_workbench::app_actions::{
    ActionRequest,
    mcp::{Definition, Error, Store, Target},
};

use super::CodeRunner;

type Current = RwLock<Option<Arc<DesktopStore>>>;

#[derive(Clone, Default)]
pub(super) struct Slot(Arc<Current>);

impl Slot {
    pub(super) fn current(&self) -> Option<Arc<DesktopStore>> {
        let owner = self.0.read().ok()?.clone()?;
        owner.account.current().then_some(owner)
    }

    pub(super) fn authority(&self) -> Option<String> {
        self.current().map(|store| store.id.clone())
    }

    pub(super) fn with_composer_authority<T>(
        &self,
        account: &AccountGateway,
        scope: &str,
        action: impl FnOnce(&str) -> T,
    ) -> Option<T> {
        // Admission can hold a Workbench live lock. A busy slot must fail closed.
        let slot = self.0.try_read().ok()?;
        let current = slot.as_ref()?;
        (current.scope == scope
            && account.current()
            && current.account.current()
            && current.account.same_sign_in(account))
        .then(|| action(&current.id))
    }

    pub(super) fn clear(&self) {
        if let Ok(mut slot) = self.0.write() {
            Self::replace(&mut slot, None);
        }
    }

    pub(super) fn leave_other_scope(&self, scope: &str) {
        if let Ok(mut slot) = self.0.write()
            && slot.as_ref().is_some_and(|owner| owner.scope != scope)
        {
            Self::replace(&mut slot, None);
        }
    }

    pub(super) fn set(&self, scope: &str, target: Option<(AccountGateway, String)>) {
        let Ok(mut slot) = self.0.write() else { return };
        let next = target.map(|(account, label)| {
            if let Some(existing) = slot.as_ref()
                && existing.scope == scope
                && existing.label == label
                && existing.account.same_sign_in(&account)
            {
                return existing.clone();
            }
            Arc::new(DesktopStore {
                slot: Arc::downgrade(&self.0),
                account,
                id: uuid::Uuid::new_v4().simple().to_string(),
                scope: scope.into(),
                label,
                active: AtomicBool::new(true),
            })
        });
        Self::replace(&mut slot, next);
    }

    fn replace(slot: &mut Option<Arc<DesktopStore>>, next: Option<Arc<DesktopStore>>) {
        if let Some(previous) = slot.as_ref()
            && next.as_ref().is_none_or(|current| !Arc::ptr_eq(previous, current))
        {
            previous.active.store(false, Ordering::Release);
        }
        *slot = next;
    }
}

pub(super) struct DesktopStore {
    slot: Weak<Current>,
    account: AccountGateway,
    id: String,
    scope: String,
    label: String,
    active: AtomicBool,
}

impl DesktopStore {
    fn snapshot(&self, latest: &nexus_desktop_core::settings::Settings) -> Result<Target, Error> {
        let key = nexus_desktop_core::device_key::stored_key_strict(&crate::keychain::vault(), self.account.url())
            .map_err(|_| Error::Unavailable)?;
        // This authority is process-local. An unpaired device stays bound to this runner.
        let device = key.as_ref().map_or_else(
            || format!("local-{}", self.id),
            |key| nexus_desktop_core::device_key::public(key).fingerprint,
        );
        Ok(Target {
            account: self.id.clone(),
            device,
            scope: self.scope.clone(),
            device_label: nexus_desktop_services::computer_name::desktop_label(),
            scope_label: self.label.clone(),
            revision: settings::revision(latest)?,
        })
    }
}

impl Store for DesktopStore {
    fn authority(&self) -> &str {
        &self.id
    }

    fn is_current(&self, account: &str, scope: &str) -> bool {
        self.id == account && self.scope == scope && self.active.load(Ordering::Acquire) && self.account.current()
    }

    fn writable(&self) -> bool {
        crate::desktop_settings::writable()
    }

    fn target(&self) -> Result<Target, Error> {
        if !self.writable() || !self.is_current(&self.id, &self.scope) {
            return Err(Error::Unavailable);
        }
        self.snapshot(&settings::read()?)
    }

    fn validate_add(&self, definition: &Definition) -> Result<(), Error> {
        settings::validate(&settings::read()?, definition)
    }

    fn save_disabled(
        &self,
        definition: &Definition,
        recheck: &mut dyn FnMut(Target) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.account
            .dispatch(|_| {
                let slot = self.slot.upgrade().ok_or(Error::Unavailable)?;
                // A scope switch may complete while settings or the keychain wait.
                // Hold the current scope from the final check through the file write.
                let mut scope_guard = None;
                let result = settings::save_disabled(definition, |latest| {
                    let target = self.snapshot(latest)?;
                    let current = slot.read().map_err(|_| Error::Unavailable)?;
                    if current.as_ref().is_none_or(|owner| owner.id != self.id) {
                        return Err(Error::Conflict);
                    }
                    recheck(target)?;
                    scope_guard = Some(current);
                    Ok(())
                });
                drop(scope_guard);
                result
            })
            .ok_or(Error::Unavailable)?
    }
}

impl CodeRunner {
    pub fn set_mcp_setup_target(&self, scope: &str, target: Option<(AccountGateway, String)>) {
        let target = target.filter(|_| self.api.remote().is_none() && self._owner.is_some());
        self.host.mcp_setup.set(scope, target);
    }

    pub fn answer_mcp_setup(
        &self,
        caller: String,
        displayed: ActionRequest,
        approve: bool,
    ) -> super::Answer<serde_json::Value> {
        let wb = self.api.workbench().clone();
        let (send, receive) = futures::channel::oneshot::channel();
        self.runtime.spawn_blocking_boxed(move || {
            let result = wb
                .displayed_mcp_consent(&caller, &displayed)
                .ok_or_else(|| "This MCP request is no longer available.".to_owned())
                .and_then(|consent| wb.answer_mcp_setup(consent, approve));
            let _ = send.send(result);
        });
        receive
    }
}

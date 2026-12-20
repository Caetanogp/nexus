//! Gateway connection and sign-in state. Only a signed-in workspace can acquire an account context.

use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;

pub(crate) use crate::gateway::account::AccountGateway;
use crate::{
    backend::{AccountCredential, Backend, ExecutionAuthority},
    gateway::Event,
};

use super::{Auth, Workspace};

/// The active backend. A connected URL exists even before the person signs in.
pub(crate) struct GatewayAccess {
    backend: Arc<dyn Backend>,
    credential: Option<AccountCredential>,
}

impl GatewayAccess {
    pub(crate) fn new(backend: Arc<dyn Backend>) -> Self {
        let credential = backend.account_credential();
        Self { backend, credential }
    }

    pub(crate) fn accept_sign_in(&mut self) {
        self.credential = self.backend.account_credential();
    }

    pub(crate) fn account(&self) -> Option<AccountGateway> {
        AccountGateway::for_credential(self.backend.clone(), self.credential.clone()?)
    }

    pub(super) fn url(&self) -> &str {
        self.backend.url()
    }

    pub(super) fn site_url(&self) -> String {
        self.backend.site_url()
    }

    pub(super) fn marker(&self) -> Option<String> {
        self.backend.marker()
    }

    /// The account handle of an accepted account read, while that sign-in is still the app's ([`account_for_read`]).
    pub(super) fn account_for(&self, authority: &ExecutionAuthority) -> Option<AccountGateway> {
        account_for_read(&self.backend, authority)
    }

    pub(super) fn signed_out_guard(&self) -> impl Fn() -> bool + Send + Sync + use<> {
        let backend = self.backend.clone();
        move || backend.marker().is_none()
    }

    pub(super) fn saved_sign_in(&self) -> Option<bool> {
        self.backend.saved_sign_in()
    }

    /// Restore a saved credential. The backend warms the connection only after finding a token.
    pub(super) fn restore_saved_sign_in(&self) {
        self.backend.restore();
    }

    pub(crate) fn choose_gateway(&self, url: &str, restore: bool) -> (Arc<dyn Backend>, UnboundedReceiver<Event>) {
        let (gateway, events) = self.backend.switched(url);
        if !restore {
            gateway.resolve_signed_out();
        }
        (gateway, events)
    }

    pub(super) fn begin_device_sign_in(&self) {
        self.backend.sign_in();
    }

    pub(super) fn cancel_device_sign_in(&self) {
        self.backend.cancel_sign_in();
    }

    pub(super) fn begin_key_sign_in(&self, key: String) {
        self.backend.sign_in_with_key(key);
    }

    /// The runner links to the credential when available. Its local-provider path needs none.
    pub(super) fn runner_sign_in(&self) -> crate::backend::SessionClient {
        self.backend.session_client()
    }
}

/// Match a window's accepted account read to the app's Gateway.
pub(crate) fn account_for_read(backend: &Arc<dyn Backend>, authority: &ExecutionAuthority) -> Option<AccountGateway> {
    let read = AccountGateway::for_credential(backend.clone(), AccountCredential::SignedIn(authority.clone()))?;
    let current = AccountGateway::for_credential(backend.clone(), backend.account_credential()?)?;
    (read.same_sign_in(&current) && read.current()).then_some(read)
}

/// The account's calls that reach app code: Code sessions' routes, the services that follow the sign-in, and window
/// identities.
pub(crate) trait AccountApp {
    fn matches_identity(&self, identity: &crate::windows::retention::Identity) -> bool;
    fn preview_code_route(
        &self,
        runner: &crate::code_run::CodeRunner,
        agent: nexus_workbench::event::SessionAgent,
        via: nexus_workbench::event::Via,
    ) -> Option<crate::code_run::Answer<Option<nexus_client::auto_route::Answer>>>;
    fn preview_code_route_across(
        &self,
        runner: &crate::code_run::CodeRunner,
        via: nexus_workbench::event::Via,
    ) -> Option<crate::code_run::Answer<Option<(nexus_workbench::event::SessionAgent, nexus_client::auto_route::Answer)>>>;
    fn update_workspace_services(&self, owns_store: bool);
    fn update_release_access(&self);
    fn sync_machines(&self, machines: &crate::machines::Machines, settings: &nexus_desktop_core::settings::Settings);
}

impl AccountApp for AccountGateway {
    fn matches_identity(&self, identity: &crate::windows::retention::Identity) -> bool {
        identity.matches_credential(self.url(), self.marker().as_deref())
    }

    fn preview_code_route(
        &self,
        runner: &crate::code_run::CodeRunner,
        agent: nexus_workbench::event::SessionAgent,
        via: nexus_workbench::event::Via,
    ) -> Option<crate::code_run::Answer<Option<nexus_client::auto_route::Answer>>> {
        self.dispatch(|backend| {
            let client = backend.session_client()()?;
            Some(runner.auto_preview(client, agent, via))
        })
        .flatten()
    }

    fn preview_code_route_across(
        &self,
        runner: &crate::code_run::CodeRunner,
        via: nexus_workbench::event::Via,
    ) -> Option<crate::code_run::Answer<Option<(nexus_workbench::event::SessionAgent, nexus_client::auto_route::Answer)>>>
    {
        self.dispatch(|backend| {
            let client = backend.session_client()()?;
            Some(runner.auto_preview_across(client, via))
        })
        .flatten()
    }

    fn update_workspace_services(&self, owns_store: bool) {
        let client = self.live_client();
        if owns_store && let Some(client) = &client {
            crate::cloud::start(client.clone());
            crate::path_notices::start(client.clone());
        }
        crate::cloud::session_changed(client.clone());
        crate::path_notices::session_changed(client);
    }

    fn update_release_access(&self) {
        let token = self.live_client().and_then(|client| client.options().api_key.clone());
        crate::updates::session(self.url(), token);
    }

    fn sync_machines(&self, machines: &crate::machines::Machines, settings: &nexus_desktop_core::settings::Settings) {
        if self.live_client().is_some() {
            machines.sync(settings);
        }
    }
}

/// Stops the services that follow the signed-in account.
pub(crate) fn clear_workspace_services() {
    crate::cloud::session_changed(None);
    crate::path_notices::session_changed(None);
}

const ACCOUNT_CONTROL_REASON: &str = "Sign in to Nexus to use this.";

impl Workspace {
    pub(super) fn account_gateway(&self) -> Option<AccountGateway> {
        if !matches!(self.auth, Auth::SignedIn) {
            return None;
        }
        self.gateway.account()
    }

    /// Account tools on an account-free session cannot borrow authority from an adjacent organization.
    pub(super) fn session_account_gateway(&self) -> Option<AccountGateway> {
        if self.editing_local_code() {
            return None;
        }
        self.account_gateway()
    }

    pub(super) fn account_control_reason(&self) -> Option<&'static str> {
        self.account_gateway().is_none().then_some(ACCOUNT_CONTROL_REASON)
    }

    pub(super) fn session_account_control_reason(&self) -> Option<&'static str> {
        self.session_account_gateway()
            .is_none()
            .then_some(if self.account_gateway().is_some() {
                "Unavailable in sessions started without an account."
            } else {
                ACCOUNT_CONTROL_REASON
            })
    }

    pub(super) fn current_identity(
        &self,
        account: &crate::gateway::Account,
    ) -> Option<crate::windows::retention::Identity> {
        let gateway = self.account_gateway()?;
        crate::windows::retention::Identity::at(gateway.url(), gateway.marker()?, account)
    }

    pub(super) fn request_sign_out(&self) {
        if let Some(account) = self.account_gateway() {
            account.sign_out();
        }
    }
}

#[cfg(test)]
mod senses_tests {
    use std::sync::Arc;

    use super::AccountGateway;
    use crate::voice::pane::Senses;
    use crate::workspace::navigation::test_backend::BackendProbe;

    #[test]
    fn voice_asks_the_agent_api_through_the_accounts_backend() {
        let probe = BackendProbe::new();
        let gateway = AccountGateway::fixture(Arc::new(probe.clone()));
        let call = crate::agent::Call::Ask {
            body: "{\"message\":\"hi\"}".into(),
        };
        let _stream = Senses::ask(&gateway, call.clone());
        let calls = probe.agent_calls.lock().expect("agent calls");
        assert_eq!(calls.len(), 1, "one call reaches the backend");
        assert_eq!(calls[0].0, call);
    }
}

#[cfg(test)]
#[path = "gateway_access_tests.rs"]
mod gateway_tests;

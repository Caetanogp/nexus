//! The signed-in account's handle on Gateway. Every call checks that the account it was made for is still the
//! signed-in one, so an open page cannot send a deferred call as a different account.

use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::Value;

use crate::{
    ChatChoices, Event, Verb,
    backend::{
        AccountCredential, Backend, DetailedRequest, ExecutionAuthority, Query, Request, SESSION_AUTH_TRANSITION,
        TextRequest,
    },
};

/// The projects model's calls (`models/gateway_projects.rs`) go through the account's guards.
impl nexus_desktop_models::gateway_projects::ProjectsGateway for AccountGateway {
    fn list(&self) -> DetailedRequest {
        self.projects_probe()
    }

    fn rename(&self, id: &str, name: &str) -> DetailedRequest {
        self.request_typed(
            Verb::Patch,
            nexus_client::projects::one(id),
            Some(serde_json::json!({ "name": name })),
        )
    }

    fn saved_list(&self) -> Option<(Value, i64)> {
        self.saved(nexus_client::projects::LIST)
    }

    fn read(&self, path: &str) -> DetailedRequest {
        self.request_typed(Verb::Get, path.to_string(), None)
    }

    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, key: String) -> DetailedRequest {
        AccountGateway::write_keyed(self, verb, path, body, key)
    }

    fn write_matched(
        &self,
        verb: Verb,
        path: String,
        body: Option<Value>,
        key: String,
        if_match: String,
    ) -> DetailedRequest {
        self.dispatch(|gate| gate.write_matched(verb, path, body, key, if_match))
            .unwrap_or_else(|| {
                Box::pin(async { Err(nexus_client::error::Transport::Other(ACCOUNT_CHANGED.into()).into()) })
            })
    }
}

/// The bots model's calls (`models/bots.rs`) go through the account's guards. Its paths come from
/// `nexus_client::bots`.
impl nexus_desktop_models::bots::BotsGateway for AccountGateway {
    fn read(&self, path: String) -> DetailedRequest {
        self.request_typed(Verb::Get, path, None)
    }

    fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, key: String) -> DetailedRequest {
        AccountGateway::write_keyed(self, verb, path, body, key)
    }
}

/// The authenticated capability held by Gateway views and signed-in pages. The app's connection owner makes it
/// ([`AccountGateway::for_credential`]).
#[derive(Clone)]
pub struct AccountGateway {
    backend: Arc<dyn Backend>,
    credential: AccountCredential,
}

// Dispatch and credential changes use the same lock. An open page cannot send a deferred call
// using a new account, even if the same credential is reinstalled later.
impl AccountGateway {
    /// Runs `call` on the backend while this account is still the signed-in one, under the sign-in transition lock.
    /// `None` when the account changed.
    pub fn dispatch<T>(&self, call: impl FnOnce(&dyn Backend) -> T) -> Option<T> {
        let _transition = SESSION_AUTH_TRANSITION
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.current() {
            return None;
        }
        Some(call(self.backend.as_ref()))
    }

    pub fn current(&self) -> bool {
        match &self.credential {
            AccountCredential::SignedIn(epoch) => epoch.current(),
            AccountCredential::Fixture => true,
        }
    }

    /// Whether both handles belong to the same accepted sign-in.
    pub fn same_sign_in(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.backend, &other.backend)
            && match (&self.credential, &other.credential) {
                (AccountCredential::SignedIn(a), AccountCredential::SignedIn(b)) => a.same_read(b),
                (AccountCredential::Fixture, AccountCredential::Fixture) => true,
                _ => false,
            }
    }

    pub fn url(&self) -> &str {
        self.backend.url()
    }

    pub fn site_url(&self) -> String {
        self.backend.site_url()
    }

    pub fn marker(&self) -> Option<String> {
        self.dispatch(|backend| backend.marker()).flatten()
    }

    pub fn request(&self, verb: Verb, path: String, body: Option<Value>) -> Request {
        self.dispatch(|gate| gate.request(verb, path, body))
            .unwrap_or_else(account_changed)
    }

    pub fn request_detailed(&self, verb: Verb, path: String, body: Option<Value>) -> DetailedRequest {
        self.dispatch(|gate| gate.request_detailed(verb, path, body))
            .unwrap_or_else(|| {
                Box::pin(async { Err(nexus_client::error::Transport::Other(ACCOUNT_CHANGED.into()).into()) })
            })
    }

    pub fn request_typed(&self, verb: Verb, path: String, body: Option<Value>) -> DetailedRequest {
        self.dispatch(|gate| gate.request_typed(verb, path, body))
            .unwrap_or_else(|| {
                Box::pin(async { Err(nexus_client::error::Transport::Other(ACCOUNT_CHANGED.into()).into()) })
            })
    }

    /// A write with the caller's own `Idempotency-Key` (`Backend::write_keyed`).
    pub fn write_keyed(&self, verb: Verb, path: String, body: Option<Value>, key: String) -> DetailedRequest {
        self.dispatch(|gate| gate.write_keyed(verb, path, body, key))
            .unwrap_or_else(|| {
                Box::pin(async { Err(nexus_client::error::Transport::Other(ACCOUNT_CHANGED.into()).into()) })
            })
    }

    pub fn projects_probe(&self) -> DetailedRequest {
        self.dispatch(|gate| gate.projects_probe()).unwrap_or_else(|| {
            Box::pin(async { Err(nexus_client::error::Transport::Other(ACCOUNT_CHANGED.into()).into()) })
        })
    }

    pub fn query(&self, path: String) -> Query {
        self.dispatch(|gate| gate.query(path))
            .unwrap_or_else(|| account_changed().into())
    }

    /// This account's saved answer to `path`, and when it was saved (`Backend::saved`).
    pub fn saved(&self, path: &str) -> Option<(Value, i64)> {
        self.dispatch(|gate| gate.saved(path)).flatten()
    }

    pub fn skill_query(&self) -> Query {
        self.dispatch(|gate| gate.skill_query())
            .unwrap_or_else(|| account_changed().into())
    }

    pub fn start_budget_snapshot(&self) -> Request {
        self.dispatch(|gate| gate.start_budget_snapshot())
            .unwrap_or_else(account_changed)
    }

    pub fn text(&self, path: String) -> TextRequest {
        self.dispatch(|gate| gate.text(path))
            .unwrap_or_else(|| Box::pin(async { Err(ACCOUNT_CHANGED.into()) }))
    }

    pub fn open_session(&self, id: String) -> Option<u64> {
        self.dispatch(|gate| gate.open_session(id))
    }

    pub fn peer_tokens(&self) -> Vec<(String, String)> {
        self.dispatch(|gate| gate.peer_tokens()).unwrap_or_default()
    }

    pub fn session_stream(&self, thread: &str) -> Option<crate::team_sessions::SessionStream> {
        self.dispatch(|gate| gate.session_stream(thread)).flatten()
    }

    pub fn session_artifacts(&self) -> Option<Arc<dyn crate::backend::SessionArtifacts>> {
        self.dispatch(|gate| gate.session_artifacts())
            .flatten()
            .map(|artifacts| {
                Arc::new(AccountArtifacts(self.clone(), artifacts)) as Arc<dyn crate::backend::SessionArtifacts>
            })
    }

    pub fn execution_window(
        &self,
        authority: &ExecutionAuthority,
    ) -> Option<(Arc<dyn Backend>, UnboundedReceiver<Event>)> {
        self.dispatch(|gate| gate.execution_window(authority)).flatten()
    }

    pub fn agent(&self, base: Option<String>, call: crate::agent::Call) -> crate::agent::Stream {
        self.dispatch(|gate| gate.agent(base, call))
            .unwrap_or_else(closed_agent)
    }

    pub fn agent_as(&self, base: Option<String>, token: String, call: crate::agent::Call) -> crate::agent::Stream {
        self.dispatch(|gate| gate.agent_as(base, token, call))
            .unwrap_or_else(closed_agent)
    }

    pub fn dictate(&self, id: u64) -> Option<crate::dictation::Dictation> {
        self.dispatch(|gate| gate.dictate(id))
    }

    pub fn hear(&self) -> crate::voice::Hearing {
        self.dispatch(|gate| gate.hear())
            .unwrap_or_else(crate::voice::Hearing::unavailable)
    }

    /// Voice mode's voice: the Gateway's, while this account is signed in, with the system voice to fall back on.
    pub fn voice(&self) -> Box<dyn crate::voice::speaker::Speaker> {
        let gateway = self.clone();
        let say: crate::voice::gateway_voice::Say = std::rc::Rc::new(move |ask| {
            gateway.dispatch(|gate| gate.say(ask)).unwrap_or_else(|| {
                crate::voice::gateway_voice::Fetching::refused(crate::voice::gateway_voice::Refusal::Failed)
            })
        });
        crate::voice::gateway_voice::voice(say, crate::voice::speaker::system())
    }

    /// The signed-in client, while this account is current.
    pub fn live_client(&self) -> Option<nexus_client::Client> {
        self.dispatch(|gate| gate.session_client()()).flatten()
    }
}

const ACCOUNT_CHANGED: &str = "The signed-in account changed.";

fn account_changed() -> Request {
    Box::pin(async { Err(ACCOUNT_CHANGED.into()) })
}

fn closed_agent() -> crate::agent::Stream {
    let (_, chunks) = futures::channel::mpsc::unbounded();
    crate::agent::Stream { chunks, _stop: None }
}

struct AccountArtifacts(AccountGateway, Arc<dyn crate::backend::SessionArtifacts>);

impl crate::backend::SessionArtifacts for AccountArtifacts {
    fn share(&self, body: Value) -> Request {
        self.0.dispatch(|_| self.1.share(body)).unwrap_or_else(account_changed)
    }

    fn stop(&self, session_key: &str) -> Request {
        self.0
            .dispatch(|_| self.1.stop(session_key))
            .unwrap_or_else(account_changed)
    }
}

macro_rules! account_events {
    ($(fn $name:ident($($arg:ident: $ty:ty),*);)*) => {
        impl AccountGateway {
            $(
                pub fn $name(&self, $($arg: $ty),*) {
                    self.dispatch(|gate| gate.$name($($arg),*));
                }
            )*
        }
    };
}

account_events! {
    fn sign_out();
    fn switch_org(id: String);
    fn switch_org_keeping(id: String, leaving: Option<String>, entering: Option<String>);
    fn load_account();
    fn load_org_settings();
    fn load_inbox();
    fn load_notifications(request: crate::inbox::PageRequest);
    fn mark_notification(id: String, mark: crate::inbox::Mark);
    fn read_all_notifications(known: Vec<String>);
    fn docs_index();
    fn docs_page(path: String);
    fn list_sessions();
    fn preload_session(id: String);
    fn list_models();
    fn load_pays();
    fn list_providers();
    fn suggest(session: String);
    fn ask(turn: u64, session: Option<String>, prompt: String, model: Option<String>, attachments: crate::attachments::Draft, choices: ChatChoices);
    fn stop(turn: u64);
    fn rewind(ask: u64, session: String, message: String, text: String, attachments: Vec<String>);
    fn search(seq: u64, query: String);
    fn load_library(org: Option<String>);
    fn frame_artifact(id: String, path: String);
    fn frame_page(id: String, path: String);
    fn frame_page_version(id: String, version: u32, path: String);
    fn prefetch_frame_page_version(id: String, version: u32);
    fn chat_text(id: String, title: String, path: String);
    fn load_notification_settings();
    fn set_notification_setting(group: String, channel: String, on: bool);
    fn load_month_report();
    fn set_month_report(on: bool);
    fn load_colour_theme();
    fn set_colour_theme(choice: serde_json::Value);
    fn list_tokens();
    fn create_token(label: String);
    fn revoke_tokens(ids: Vec<String>);
    fn drop_peer(org: &str);
}

/// Voice's senses in the app: this account's ears, and the agent API the Assistant asks, both closed once the account
/// signs out.
impl crate::voice::pane::Senses for AccountGateway {
    fn hear(&self) -> crate::voice::Hearing {
        AccountGateway::hear(self)
    }

    fn ask(&self, call: crate::agent::Call) -> crate::agent::Stream {
        self.agent(crate::backend::agent_base(), call)
    }
}

impl AccountGateway {
    /// The account handle for `credential` on `backend`, or `None` when that credential is no longer current. Only the
    /// app's connection owner (`workspace/gateway_access.rs`) calls this.
    pub fn for_credential(backend: Arc<dyn Backend>, credential: AccountCredential) -> Option<Self> {
        let account = Self { backend, credential };
        account.current().then_some(account)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl AccountGateway {
    pub fn fixture(backend: Arc<dyn Backend>) -> Self {
        let credential = backend.account_credential().unwrap_or(AccountCredential::Fixture);
        Self { backend, credential }
    }
}

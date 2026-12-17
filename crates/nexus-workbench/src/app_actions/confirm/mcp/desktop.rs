//! The Desktop-owned action route. The app may supply a settings writer, and only
//! the displayed Desktop card receives a consent capability.

use std::sync::Arc;
use tokio::time::Instant;

use nexus_importers::mcp_preview::proposal;
use serde_json::{Value, json};

use super::person::{Answer, Decision, Outcome};
use super::{
    Access, Approved, Binding, Definition, Endpoint, Error, Labels, Owner, Proposer, Requests, Timeout, change_context,
};
use crate::app_actions::ActionRequest;
use crate::event::PermissionMode;
use crate::{Workbench, orchestra};

pub const ADD: &str = "mcp.add";
pub const STATUS: &str = "mcp.status";
pub const EXAMPLE: &str =
    r#"{"type":"http","name":"docs","url":"https://example.com/mcp","header_names":["Authorization"]}"#;
pub const EXAMPLE_STDIO: &str =
    r#"{"type":"stdio","name":"docs","command":"local-docs","args":[],"env_names":["DOCS_TOKEN"]}"#;
const MAX_RECEIPTS: usize = 96;

pub(crate) fn instructions() -> &'static str {
    "To add an MCP server, find mcp.add. Send credential names only. Check mcp.status."
}

#[derive(Clone, Copy)]
pub enum Action {
    Add,
    Status,
}

impl Action {
    pub(crate) fn add_args() -> Value {
        json!({
            "type": "object", "required": ["definition"], "additionalProperties": false,
            "properties": {"definition": {
                "type": "string",
                "description": "One JSON object as text. Use a stdio command and env_names, or an HTTP URL and header_names. Enter values in Desktop Settings.",
                "examples": [EXAMPLE, EXAMPLE_STDIO]
            }}
        })
    }

    pub(crate) fn status_args() -> Value {
        json!({
            "type": "object", "required": ["request"], "additionalProperties": false,
            "properties": {"request": {"type": "string", "description": "Request id from mcp.add. Expired means the review ended without a save. Unavailable means the request or route is inaccessible."}}
        })
    }

    pub(crate) fn run(
        self,
        wb: &Workbench,
        caller: &str,
        grant: Option<&orchestra::Grant>,
        origin: Option<&Origin>,
        args: &Value,
    ) -> Value {
        let (Some(grant), Some(origin)) = (grant, origin) else {
            return Status::Unavailable.response(None);
        };
        let Some(store) = wb.inner.host.mcp_setup() else {
            return Status::Unavailable.response(None);
        };
        let owner = Session {
            wb,
            caller,
            run: &grant.agent_id,
            store,
        };
        let one_argument = |name: &str| args.as_object().filter(|args| args.len() == 1)?.get(name)?.as_str();
        let result = match self {
            Action::Add => one_argument("definition")
                .ok_or(Error::Invalid)
                .and_then(|text| owner.propose(origin, text)),
            Action::Status => one_argument("request")
                .ok_or(Error::Invalid)
                .and_then(|id| owner.status(origin, id)),
        };
        result.unwrap_or_else(|error| Status::from_error(&error).response(None))
    }
}

pub(crate) fn outside() -> Value {
    Status::Unavailable.response(None)
}

tokio::task_local! {
    static DESKTOP_INPUT: Option<String>;
}

/// Scope an in-process interaction from the Desktop Code composer. Wire handlers
/// and service routes never enter this scope.
pub async fn with_desktop_input<T>(authority: Option<String>, input: impl Future<Output = T>) -> T {
    DESKTOP_INPUT.scope(authority, input).await
}

pub(crate) fn direct_input() -> Option<String> {
    DESKTOP_INPUT.try_with(Clone::clone).ok().flatten()
}

pub(crate) struct Origin {
    turn: String,
    authority: String,
}

impl Origin {
    fn matches(&self, state: &crate::LiveState, run: &str) -> bool {
        !state.unreserved_steers.crossed_result
            && state.grant.as_ref().is_some_and(|grant| grant.agent_id == run)
            && state.turns.front().is_some_and(|turn| {
                turn.phase == crate::TurnPhase::Active
                    && turn.id == self.turn
                    && turn.mcp_setup.as_deref() == Some(self.authority.as_str())
            })
    }
}

pub(crate) fn origin(wb: &Workbench, caller: &str, grant: &orchestra::Grant) -> Option<Origin> {
    let store = wb.inner.host.mcp_setup()?;
    let session = Session {
        wb,
        caller,
        run: &grant.agent_id,
        store,
    };
    let record = session.record().ok()?;
    if !session.store.writable() || wb.mode_in_force(&record) == PermissionMode::Plan {
        return None;
    }
    let live = wb.live(caller)?;
    let state = live.state();
    let origin = Origin {
        turn: state.turns.front()?.id.clone(),
        authority: session.store.authority().to_owned(),
    };
    origin.matches(&state, &grant.agent_id).then_some(origin)
}

pub(crate) fn available(wb: &Workbench, caller: &str, grant: &orchestra::Grant) -> bool {
    origin(wb, caller, grant).is_some()
}

/// Fingerprint of the saved server definitions captured for the review.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Revision([u8; 32]);

impl From<[u8; 32]> for Revision {
    fn from(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

/// The signed-in Desktop settings target at a particular revision.
pub struct Target {
    pub account: String,
    pub device: String,
    pub scope: String,
    pub device_label: String,
    pub scope_label: String,
    pub revision: Revision,
}

pub trait Store: Send + Sync {
    fn authority(&self) -> &str;
    /// True while this authority is current. Does not read settings or credentials.
    fn is_current(&self, account: &str, scope: &str) -> bool;
    fn writable(&self) -> bool {
        true
    }
    fn target(&self) -> Result<Target, Error>;
    fn validate_add(&self, definition: &Definition) -> Result<(), Error>;
    /// Invoke recheck once, under the settings and account guards, after blocking
    /// validation and immediately before inserting the disabled definition.
    fn save_disabled(
        &self,
        definition: &Definition,
        recheck: &mut dyn FnMut(Target) -> Result<(), Error>,
    ) -> Result<(), Error>;
}

struct Session<'a> {
    wb: &'a Workbench,
    caller: &'a str,
    run: &'a str,
    store: Arc<dyn Store>,
}

impl Session<'_> {
    fn bound_record(&self) -> Result<crate::store::ThreadRecord, Error> {
        let record = self.wb.record(self.caller).map_err(|_| Error::Unavailable)?;
        let current = self.wb.live(self.caller).and_then(|live| live.state().grant.clone());
        if current.is_none_or(|grant| {
            grant.agent_id != self.run || grant.choice_identity != self.wb.inner.host.session_choice_identity()
        }) || !self.store.is_current(self.store.authority(), &record.scope)
            || record.summary.parent_thread_id.is_some()
            || record.summary.side_chat
            || record.summary.archived
        {
            return Err(Error::Unavailable);
        }
        Ok(record)
    }

    fn record(&self) -> Result<crate::store::ThreadRecord, Error> {
        let record = self.bound_record()?;
        if !record.summary.orchestration {
            return Err(Error::Unavailable);
        }
        Ok(record)
    }

    fn origin_run(&self, origin: &Origin) -> Result<Arc<crate::Live>, Error> {
        if origin.authority != self.store.authority() {
            return Err(Error::Unavailable);
        }
        self.wb.live(self.caller).ok_or(Error::Unavailable)
    }

    fn origin_is_current(&self, origin: &Origin, state: &crate::LiveState, binding: &Binding) -> bool {
        origin.matches(state, self.run)
            && self.store.is_current(&binding.account, &binding.scope)
            && self.wb.in_scope(&binding.scope)
    }

    fn context_for(&self, target: Target) -> Result<(Access, Binding), Error> {
        let record = self.record()?;
        if record.scope != target.scope || target.account != self.store.authority() {
            return Err(Error::Unavailable);
        }
        Ok((
            Access::Session(self.wb.mode_in_force(&record)),
            Binding {
                caller: self.caller.into(),
                run: self.run.into(),
                account: target.account,
                device: target.device,
                scope: target.scope,
                labels: Labels {
                    session: record.summary.title,
                    device: target.device_label,
                    scope: target.scope_label,
                },
                revision: target.revision,
            },
        ))
    }

    fn propose(&self, origin: &Origin, text: &str) -> Result<Value, Error> {
        let (name, endpoint) = proposal::parse(text).map_err(|_| Error::Invalid)?.into_parts();
        crate::mcp_servers::CustomName::parse(&name).map_err(|_| Error::Conflict)?;
        let endpoint = match endpoint {
            proposal::Endpoint::Stdio {
                command,
                args,
                env_names,
            } => Endpoint::Stdio {
                command,
                args,
                env_names,
            },
            proposal::Endpoint::Http { url, header_names } => Endpoint::Http { url, header_names },
        };
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| Error::Unavailable)?;
        let live = self.origin_run(origin)?;
        let now = Instant::now();
        let prepared = super::Pending::prepare(self, Definition { name, endpoint }, now)?;
        let timeout = {
            let state = live.state();
            if !self.origin_is_current(origin, &state, &prepared.binding) {
                return Err(Error::Unavailable);
            }
            self.wb.app_requests().enqueue_add(prepared, Instant::now())?
        };
        let answer = Status::Pending.response(Some(&timeout.id));
        let wb = Arc::downgrade(&self.wb.inner);
        runtime.spawn(async move {
            tokio::time::sleep_until(timeout.deadline).await;
            if let Some(inner) = wb.upgrade() {
                Workbench { inner }.expire_mcp_setup(&timeout);
            }
        });
        self.wb.emit_summary(self.caller);
        Ok(answer)
    }

    fn status(&self, origin: &Origin, id: &str) -> Result<Value, Error> {
        let context = change_context(self)?;
        let live = self.origin_run(origin)?;
        let state = live.state();
        if !self.origin_is_current(origin, &state, &context) {
            return Err(Error::Unavailable);
        }
        let mut requests = self.wb.app_requests();
        requests.remove_expired(Instant::now());
        let status = if requests
            .additions
            .iter()
            .any(|pending| pending.request.id == id && context.same_run(&pending.binding))
        {
            Some(Status::Pending)
        } else {
            requests
                .mcp_results
                .iter()
                .find(|receipt| receipt.id == id && context.same_run(&receipt.binding))
                .map(|receipt| receipt.status)
        };
        Ok(status.map_or_else(
            || Status::Unavailable.response(None),
            |status| status.response(Some(id)),
        ))
    }
}

impl Proposer for Session<'_> {
    fn context(&self) -> Result<(Access, Binding), Error> {
        self.context_for(self.store.target()?)
    }

    fn validate_add(&self, definition: &Definition) -> Result<(), Error> {
        self.store.validate_add(definition)
    }
}

impl Owner for Session<'_> {
    fn add_disabled(&mut self, approved: Approved) -> Result<(), Error> {
        let definition = approved.definition().clone();
        let mut approved = Some(approved);
        self.store.save_disabled(&definition, &mut |target| {
            let (access, current) = self.context_for(target)?;
            if !matches!(access, Access::Session(mode) if mode != PermissionMode::Plan) {
                return Err(Error::Denied);
            }
            approved
                .take()
                .ok_or(Error::Missing)?
                .consume_at(&current, Instant::now())?;
            Ok(())
        })?;
        if approved.is_some() {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
}

/// Identifies a specific rendered card. This capability has no wire representation.
pub struct Consent {
    binding: Binding,
    id: String,
    store: Arc<dyn Store>,
}

impl Workbench {
    pub(in crate::app_actions::confirm) fn visible_app_actions(&self, caller: &str) -> Vec<ActionRequest> {
        let scope = self.config().scope;
        let store = self.inner.host.mcp_setup();
        let run = self
            .live(caller)
            .and_then(|live| live.state().grant.as_ref().map(|grant| grant.agent_id.clone()));
        let mut queue = self.app_requests();
        queue.remove_expired(Instant::now());
        let mut cards: Vec<_> = queue
            .waiting
            .iter()
            .filter(|entry| entry.caller == caller && entry.scope == scope)
            .map(|entry| (entry.order, entry.request.clone()))
            .collect();
        let mut cancelled = Vec::new();
        queue.additions.retain(|entry| {
            let binding = &entry.binding;
            if binding.caller != caller {
                return true;
            }
            if binding.scope != scope
                || run.as_deref() != Some(&binding.run)
                || !store
                    .as_ref()
                    .is_some_and(|store| store.is_current(&binding.account, &scope))
            {
                cancelled.push((binding.clone(), entry.request.id.clone()));
                return false;
            }
            cards.push((entry.order, entry.request.clone()));
            true
        });
        for (binding, id) in cancelled {
            queue.finish_add(&binding, &id, Status::Unavailable, Instant::now());
        }
        cards.sort_by_key(|(order, _)| *order);
        cards.into_iter().map(|(_, request)| request).collect()
    }

    /// The Desktop handler calls this with the exact first card accepted by its view.
    pub fn displayed_mcp_consent(&self, caller: &str, displayed: &ActionRequest) -> Option<Consent> {
        if displayed.action != ADD || self.visible_app_actions(caller).first()? != displayed {
            return None;
        }
        let store = self.inner.host.mcp_setup()?;
        let queue = self.app_requests();
        let pending = queue.additions.iter().find(|entry| {
            entry.binding.caller == caller
                && entry.request == *displayed
                && store.is_current(&entry.binding.account, &entry.binding.scope)
        })?;
        Some(Consent {
            binding: pending.binding.clone(),
            id: displayed.id.clone(),
            store,
        })
    }

    /// Consume a displayed approval. The generic app-action answer route cannot call this.
    pub fn answer_mcp_setup(&self, consent: Consent, approve: bool) -> Result<Value, String> {
        let Consent { binding, id, store } = consent;
        let mut owner = Session {
            wb: self,
            caller: &binding.caller,
            run: &binding.run,
            store,
        };
        owner
            .bound_record()
            .map_err(|error| Status::from_error(&error).message())?;
        let decision = if approve { Decision::Approve } else { Decision::Decline };
        let outcome = Answer { id: &id, decision }
            .apply(&self.inner.app_requests, &binding, &mut owner, Instant::now())
            .map_err(|error| Status::from_error(&error).message())?;
        self.emit_summary(&binding.caller);
        let status = Status::from_outcome(&outcome);
        let answer = status.response(Some(&id));
        self.tell_mcp_caller(&binding, &id, &answer);
        match status {
            Status::Applied | Status::Declined => Ok(answer),
            _ => Err(status.message().into()),
        }
    }

    fn expire_mcp_setup(&self, timeout: &Timeout) {
        if timeout.claim(&self.inner.app_requests, Instant::now()) {
            self.emit_summary(&timeout.binding.caller);
            self.tell_mcp_caller(
                &timeout.binding,
                &timeout.id,
                &Status::Expired.response(Some(&timeout.id)),
            );
        }
    }

    fn tell_mcp_caller(&self, binding: &Binding, id: &str, answer: &Value) {
        let caller = &binding.caller;
        let (Some(store), Some(live)) = (self.inner.host.mcp_setup(), self.live(caller)) else {
            return;
        };
        let owner = Session {
            wb: self,
            caller,
            run: &binding.run,
            store,
        };
        if !owner.store.is_current(&binding.account, &binding.scope) || owner.bound_record().is_err() {
            return;
        }
        // Use this exact live process throughout, including any queued delivery.
        let current = |state: &crate::LiveState| {
            state.grant.as_ref().is_some_and(|grant| {
                grant.agent_id == binding.run && grant.choice_identity == self.inner.host.session_choice_identity()
            }) && self.in_scope(&binding.scope)
                && owner.store.is_current(&binding.account, &binding.scope)
        };
        let text = format!("The answer to your app action request {id}: {answer}");
        let say = crate::driver::Say::Steer {
            text: text.clone(),
            images: vec![],
            person: false,
            mcp_setup: None,
        };
        let sent = self.begin_turn_if(
            caller,
            &live,
            true,
            Some(say),
            None,
            false,
            current,
            crate::steered_notices::TurnCause::Notice(crate::steered_notices::NoticeKind::Other),
        );
        // If the turn cannot take a steer, record it there once for the person.
        // An error can follow admission and logging, so never replay that send.
        if matches!(sent, Ok(false)) && current(&live.state()) {
            let _ = self.append_from(caller, &live, crate::event::WbEvent::Notice { text });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Pending,
    Declined,
    Conflict,
    Unavailable,
    Expired,
    Applied,
    Invalid,
}

pub const STATUSES: [&str; 7] = [
    Status::Pending.label(),
    Status::Declined.label(),
    Status::Conflict.label(),
    Status::Unavailable.label(),
    Status::Expired.label(),
    Status::Applied.label(),
    Status::Invalid.label(),
];

impl Status {
    const fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Declined => "declined",
            Self::Conflict => "conflict",
            Self::Unavailable => "unavailable",
            Self::Expired => "expired",
            Self::Applied => "applied",
            Self::Invalid => "invalid",
        }
    }
    pub(super) fn from_outcome(outcome: &Result<Outcome, Error>) -> Self {
        match outcome {
            Ok(Outcome::Declined) => Self::Declined,
            Ok(Outcome::SavedDisabled) => Self::Applied,
            Err(error) => Self::from_error(error),
        }
    }

    fn from_error(error: &Error) -> Self {
        match error {
            Error::Invalid => Self::Invalid,
            Error::Conflict => Self::Conflict,
            Error::Expired => Self::Expired,
            Error::Denied | Error::Unavailable | Error::Missing | Error::Full => Self::Unavailable,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Pending => "Review the disabled save on the Desktop session card.",
            Self::Declined => "The person declined the save.",
            Self::Conflict => "The name is unavailable or the reviewed settings changed. Start a new proposal.",
            Self::Unavailable => "MCP setup or this request is unavailable in this session.",
            Self::Expired => "The review expired without a save. Submit a new proposal to try again.",
            Self::Applied => "Saved disabled. Use Desktop Settings to enter credentials and enable the server.",
            Self::Invalid => "Provide one stdio command or HTTP URL with credential names only.",
        }
    }

    fn response(self, id: Option<&str>) -> Value {
        let mut value = json!({"status": self.label(), "message": self.message()});
        if let Some(id) = id {
            value["request"] = json!(id);
        }
        value
    }
}

pub(in crate::app_actions::confirm) struct Receipt {
    id: String,
    binding: Binding,
    status: Status,
    pub(super) expires: Instant,
}

impl Requests {
    pub(super) fn was_expired(&self, binding: &Binding, id: &str) -> bool {
        self.mcp_results
            .iter()
            .any(|receipt| receipt.id == id && receipt.binding == *binding && receipt.status == Status::Expired)
    }

    pub(super) fn finish_add(&mut self, binding: &Binding, id: &str, status: Status, now: Instant) {
        self.mcp_results
            .retain(|result| result.id != id && now < result.expires);
        if self.mcp_results.len() == MAX_RECEIPTS {
            self.mcp_results.remove(0);
        }
        self.mcp_results.push(Receipt {
            id: id.into(),
            binding: binding.clone(),
            status,
            expires: now + super::LIFETIME,
        });
    }
}

#[cfg(all(test, unix))]
#[path = "desktop_tests.rs"]
mod tests;

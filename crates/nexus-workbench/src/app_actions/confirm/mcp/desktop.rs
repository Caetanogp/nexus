//! The Desktop-owned action route. The app may supply a settings writer, and only
//! the displayed Desktop card receives a consent capability.

use std::sync::Arc;
use std::time::Instant;

use nexus_importers::mcp_preview::proposal;
use serde_json::{Value, json};

use super::person::{Answer, Decision, Outcome};
use super::{Access, Approved, Binding, Definition, Endpoint, Error, Labels, Owner, Proposer, Requests, binding};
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
            "properties": {"request": {"type": "string", "description": "Request id from mcp.add."}}
        })
    }

    pub(crate) fn run(self, wb: &Workbench, caller: &str, grant: Option<&orchestra::Grant>, args: &Value) -> Value {
        let Some(grant) = grant.filter(|grant| available(wb, caller, grant)) else {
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
                .and_then(|text| owner.propose(text)),
            Action::Status => one_argument("request")
                .ok_or(Error::Invalid)
                .and_then(|id| owner.status(id)),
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

pub(crate) fn available(wb: &Workbench, caller: &str, grant: &orchestra::Grant) -> bool {
    let Some(store) = wb.inner.host.mcp_setup() else {
        return false;
    };
    let session = Session {
        wb,
        caller,
        run: &grant.agent_id,
        store,
    };
    session
        .record()
        .is_ok_and(|record| wb.mode_in_force(&record) != PermissionMode::Plan)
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
    fn record(&self) -> Result<crate::store::ThreadRecord, Error> {
        let record = self.wb.record(self.caller).map_err(|_| Error::Unavailable)?;
        let current = self.wb.live(self.caller).and_then(|live| live.state().grant.clone());
        if current.is_none_or(|grant| {
            grant.agent_id != self.run
                || grant.mcp_setup.as_deref() != Some(self.store.authority())
                || grant.choice_identity != self.wb.inner.host.session_choice_identity()
        }) || !self.store.is_current(self.store.authority(), &record.scope)
            || record.summary.parent_thread_id.is_some()
            || record.summary.side_chat
            || record.summary.archived
            || !record.summary.orchestration
        {
            return Err(Error::Unavailable);
        }
        Ok(record)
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

    fn propose(&self, text: &str) -> Result<Value, Error> {
        let (name, endpoint) = proposal::parse(text).map_err(|_| Error::Invalid)?.into_parts();
        crate::mcp_servers::CustomName::parse(&name).map_err(|_| Error::Conflict)?;
        let endpoint = match endpoint {
            proposal::Endpoint::Stdio {
                command,
                args,
                env_names,
            } => {
                let record = self.wb.record(self.caller).map_err(|_| Error::Unavailable)?;
                let cwd = self.wb.workdir(&record).ok_or(Error::Unavailable)?;
                let cwd = cwd.to_str().ok_or(Error::Invalid)?.to_owned();
                Endpoint::Stdio {
                    command,
                    args,
                    cwd,
                    env_names,
                }
            }
            proposal::Endpoint::Http { url, header_names } => Endpoint::Http { url, header_names },
        };
        let id = super::propose_add(
            &self.wb.inner.app_requests,
            self,
            Definition { name, endpoint },
            Instant::now(),
        )?;
        self.wb.emit_summary(self.caller);
        let wb = self.wb.clone();
        let caller = self.caller.to_owned();
        let expires = super::LIFETIME;
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let request = id.clone();
            runtime.spawn(async move {
                tokio::time::sleep(expires).await;
                let expired = {
                    let mut queue = wb.app_requests();
                    let expired = queue.additions.iter().any(|entry| entry.request.id == request);
                    queue.remove_expired(Instant::now());
                    expired
                };
                wb.emit_summary(&caller);
                if expired {
                    wb.tell_agent(&caller, &request, &Status::Unavailable.response(Some(&request)));
                }
            });
        }
        Ok(Status::Pending.response(Some(&id)))
    }

    fn status(&self, id: &str) -> Result<Value, Error> {
        let context = binding(self, super::Intent::Change)?;
        let mut requests = self.wb.app_requests();
        requests.remove_expired(Instant::now());
        let status = if let Some(pending) = requests
            .additions
            .iter()
            .find(|pending| pending.request.id == id && same_target(&context, &pending.binding))
        {
            Some(if pending.binding.run == context.run {
                Status::Pending
            } else {
                Status::Unavailable
            })
        } else {
            requests
                .mcp_results
                .iter()
                .find(|receipt| receipt.id == id && same_target(&context, &receipt.binding))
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
            if let Endpoint::Stdio { cwd, .. } = &definition.endpoint {
                let record = self.wb.record(self.caller).map_err(|_| Error::Unavailable)?;
                if self.wb.workdir(&record).as_deref().and_then(std::path::Path::to_str) != Some(cwd) {
                    return Err(Error::Conflict);
                }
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
    caller: String,
    run: String,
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
            caller: caller.into(),
            run: pending.binding.run.clone(),
            id: displayed.id.clone(),
            store,
        })
    }

    /// Consume a displayed approval. The generic app-action answer route cannot call this.
    pub fn answer_mcp_setup(&self, consent: Consent, approve: bool) -> Result<Value, String> {
        let Consent { caller, run, id, store } = consent;
        let mut owner = Session {
            wb: self,
            caller: &caller,
            run: &run,
            store,
        };
        let decision = if approve { Decision::Approve } else { Decision::Decline };
        let outcome = Answer { id: &id, decision }.apply(&self.inner.app_requests, &mut owner, Instant::now());
        self.emit_summary(&caller);
        let status = Status::from_outcome(&outcome);
        let answer = status.response(Some(&id));
        self.tell_agent(&caller, &id, &answer);
        match status {
            Status::Applied | Status::Declined => Ok(answer),
            _ => Err(status.message().into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Pending,
    Declined,
    Conflict,
    Unavailable,
    Applied,
    Invalid,
}

pub const STATUSES: [&str; 6] = [
    Status::Pending.label(),
    Status::Declined.label(),
    Status::Conflict.label(),
    Status::Unavailable.label(),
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
            Error::Denied | Error::Unavailable | Error::Expired | Error::Missing | Error::Full => Self::Unavailable,
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Pending => "Review the disabled save on the Desktop session card.",
            Self::Declined => "The person declined the save.",
            Self::Conflict => "The name is unavailable or the reviewed settings changed. Start a new proposal.",
            Self::Unavailable => "MCP setup or this request is unavailable in this session.",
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

fn same_target(a: &Binding, b: &Binding) -> bool {
    a.caller == b.caller && a.account == b.account && a.scope == b.scope && a.device == b.device
}

impl Requests {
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

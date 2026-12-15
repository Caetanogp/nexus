//! Review and consent for a single disabled MCP server.

use super::{ActionRequest, Requests};
use std::sync::Mutex;
mod card;
pub(super) mod desktop;
mod person;
use crate::event::PermissionMode;
use card::review;
pub use desktop::{
    ADD, Action, Consent, EXAMPLE, EXAMPLE_STDIO, Revision, STATUS, STATUSES, Store, Target, with_desktop_input,
};
pub(crate) use desktop::{available, direct_input, instructions, outside};
pub(super) use person::Approved;
use std::time::{Duration, Instant};

const REVIEW_LIMIT: usize = 512;
const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Clone, PartialEq, Eq)]
pub enum Endpoint {
    Stdio {
        command: String,
        args: Vec<String>,
        cwd: String,
        env_names: Vec<String>,
    },
    Http {
        url: String,
        header_names: Vec<String>,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Definition {
    pub name: String,
    pub endpoint: Endpoint,
}

impl Definition {
    pub fn disabled_server(&self) -> crate::mcp_servers::McpServer {
        let (command, args, url, secrets) = match &self.endpoint {
            Endpoint::Stdio {
                command,
                args,
                env_names,
                ..
            } => (Some(command.clone()), args.clone(), None, env_names.clone()),
            Endpoint::Http { url, header_names } => (None, Vec::new(), Some(url.clone()), header_names.clone()),
        };
        crate::mcp_servers::McpServer {
            name: self.name.clone(),
            enabled: false,
            command,
            args,
            url,
            secrets,
            tool_timeout_sec: None,
            plugin: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Access {
    Session(PermissionMode),
    #[cfg(test)]
    Child,
    #[cfg(test)]
    Outside,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub caller: String,
    pub run: String,
    pub account: String,
    pub device: String,
    pub scope: String,
    pub labels: Labels,
    pub revision: desktop::Revision,
}

/// The owner resolves unique display names from trusted state, without ID fallbacks.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Labels {
    pub session: String,
    pub device: String,
    pub scope: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    Invalid,
    Unavailable,
    Conflict,
    /// Tell the caller that nothing was saved. Require a fresh proposal and review.
    Expired,
    /// A sweep may already have removed an expired request. Never retry this ID.
    Missing,
    Full,
}

pub(super) trait Proposer {
    fn context(&self) -> Result<(Access, Binding), Error>;
    fn validate_add(&self, definition: &Definition) -> Result<(), Error>;
}

pub(super) trait Owner: Proposer {
    fn now(&self) -> Instant {
        Instant::now()
    }

    /// At insertion, atomically check the binding and absence of the name.
    /// Separately recheck the current permission mode and reject Plan even if the binding still matches.
    fn add_disabled(&mut self, approved: Approved) -> Result<(), Error>;
}

enum Intent {
    Change,
    Dismiss,
}

fn binding(owner: &dyn Proposer, intent: Intent) -> Result<Binding, Error> {
    match owner.context()? {
        #[cfg(test)]
        (Access::Child | Access::Outside, _) => Err(Error::Denied),
        (Access::Session(PermissionMode::Plan), _) if matches!(intent, Intent::Change) => Err(Error::Denied),
        (Access::Session(_), binding) => {
            let labels = &binding.labels;
            let ids = [
                &binding.caller,
                &binding.run,
                &binding.device,
                &binding.account,
                &binding.scope,
            ];
            if ids
                .iter()
                .any(|id| id.is_empty() || id.len() > REVIEW_LIMIT || !id.bytes().all(|b| b.is_ascii_graphic()))
            {
                return Err(Error::Invalid);
            }
            if matches!(intent, Intent::Dismiss) {
                return Ok(binding);
            }
            if [
                (&labels.session, &binding.caller),
                (&labels.device, &binding.device),
                (&labels.scope, &binding.scope),
            ]
            .into_iter()
            .any(|(label, id)| {
                label.is_empty() || label.trim() != label.as_str() || label.contains("  ") || label == id
            }) {
                return Err(Error::Invalid);
            }
            Ok(binding)
        }
    }
}

pub(super) struct Pending {
    binding: Binding,
    definition: Definition,
    expires: Instant,
    request: ActionRequest,
    order: u64,
}

pub(super) fn propose_add(
    queue: &Mutex<Requests>,
    owner: &dyn Proposer,
    definition: Definition,
    now: Instant,
) -> Result<String, Error> {
    let prepared = Pending::prepare(owner, definition, now)?;
    queue.lock().map_err(|_| Error::Unavailable)?.enqueue_add(prepared, now)
}

impl Requests {
    fn enqueue_add(&mut self, mut prepared: Pending, now: Instant) -> Result<String, Error> {
        if self.full_for(prepared.caller(), now) {
            return Err(Error::Full);
        }
        let id = prepared.request.id.clone();
        prepared.order = self.next_order();
        self.additions.push(prepared);
        Ok(id)
    }

    pub(super) fn remove_expired(&mut self, now: Instant) {
        let expired: Vec<_> = self.additions.extract_if(.., |p| now >= p.expires).collect();
        for pending in expired {
            self.finish_add(&pending.binding, &pending.request.id, desktop::Status::Unavailable, now);
        }
        self.mcp_results.retain(|result| now < result.expires);
    }
}

impl Pending {
    pub(super) fn caller(&self) -> &str {
        &self.binding.caller
    }

    fn prepare(owner: &dyn Proposer, definition: Definition, now: Instant) -> Result<Self, Error> {
        let binding = binding(owner, Intent::Change)?;
        owner.validate_add(&definition)?;
        let request = ActionRequest {
            id: format!("r_{}", uuid::Uuid::new_v4().simple()),
            action: desktop::ADD.into(),
            question: "Save this MCP server disabled?".into(),
            detail: review(&binding, &definition)?,
        };
        Ok(Self {
            binding,
            definition,
            request,
            expires: now + LIFETIME,
            order: 0,
        })
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;

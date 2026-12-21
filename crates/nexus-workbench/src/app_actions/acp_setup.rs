//! Route portable ACP profiles to the Desktop review owner.

use std::sync::{Arc, Weak};

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::setup_rights;
use crate::acp_profile::LocalScope;
use crate::acp_profile::setup::{Proposal, validate};
use crate::event::{PermissionMode, SessionAgent};
use crate::orchestra::{AppActions, Grant};
use crate::store::ThreadRecord;
use crate::{Inner, Live, LiveState, TurnPhase, Workbench};

pub const LIST_PROFILES: &str = "acp.profiles.list";

pub(super) fn list_profiles(
    workbench: &crate::Workbench,
    _: &dyn super::Targets,
    args: &serde_json::Map<String, Value>,
) -> Result<super::Outcome, crate::linked::OrchError> {
    if !args.is_empty() {
        return Err(crate::linked::OrchError::new(
            crate::linked::OrchCode::BadInput,
            "This action takes no arguments.",
        ));
    }
    let result = workbench
        .inner
        .host
        .local_acp_profiles()
        .map_err(crate::linked::OrchError::from)?;
    Ok(super::Outcome {
        result,
        undo: Vec::new(),
    })
}

pub const HELP: &str = "acp.setup.help";
pub const PROPOSE: &str = "acp.setup.propose";
pub const STATUS: &str = "acp.setup.status";

pub(crate) const INSTRUCTIONS: &str = "To set up a custom ACP agent, use find_app_action. Open acp.setup.help for the profile format and Desktop review steps.";

#[cfg(not(windows))]
const EXAMPLE: &str =
    r#"{"version":1,"name":"Example agent","protocol":"acp","command":"/opt/example/bin/example-agent"}"#;
#[cfg(windows)]
const EXAMPLE: &str =
    r#"{"version":1,"name":"Example agent","protocol":"acp","command":"C:\\Example\\example-agent.exe"}"#;

/// The current Desktop review authority.
/// Rotate the epoch on sign-out and each sign-in change, even if the same account returns.
#[derive(Clone)]
pub struct Authority {
    pub scope: String,
    pub local_scope: LocalScope,
    pub epoch: Uuid,
    /// Copy the trusted authority held by the Desktop composer when it stamps direct input.
    pub composer_authority: Option<String>,
}

impl Authority {
    /// Match a review or status receipt by account and queue epoch.
    /// A composer authority change leaves admitted proposals with the same epoch.
    pub fn same_epoch(&self, current: &Self) -> bool {
        self.scope == current.scope && self.local_scope == current.local_scope && self.epoch == current.epoch
    }
}

/// The session and run that made a proposal under this Desktop authority.
pub struct Owner {
    workbench: Weak<Inner>,
    session: String,
    run: String,
    choice_identity: Option<String>,
    authority: Authority,
}

impl Owner {
    pub fn session_id(&self) -> &str {
        &self.session
    }

    pub fn run_id(&self) -> &str {
        &self.run
    }

    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    /// Check the run for review, status, or preparation.
    pub fn is_current(&self, current: &Authority) -> bool {
        self.eligible_live(current)
            .is_some_and(|live| self.holds_grant(&live.state()))
    }

    /// Accept the human decision while the original run's grant is current.
    ///
    /// Use nonblocking Desktop guards inside the closure. Recheck the exact ticket, review, surface
    /// and authority, then move the reserved review to saving in memory.
    /// Finish the prepared write and publish its outcome after this method releases the live lock.
    pub fn authorize_if_current<T>(&self, current: &Authority, accept: impl FnOnce() -> T) -> Option<T> {
        let live = self.eligible_live(current)?;
        let state = live.state();
        let decision = self.holds_grant(&state).then(accept);
        drop(state);
        decision
    }

    fn eligible_live(&self, current: &Authority) -> Option<Arc<Live>> {
        if !self.authority.same_epoch(current) {
            return None;
        }
        let wb = Workbench {
            inner: self.workbench.upgrade()?,
        };
        if wb.inner.host.cloud_session(&self.session).is_some()
            || wb.inner.host.session_choice_identity() != self.choice_identity
        {
            return None;
        }
        let record = wb.record(&self.session).ok()?;
        if record.scope != current.scope
            || !wb.in_scope(&record.scope)
            || !eligible(&record)
            || setup_rights::mode(&wb, &record)? == PermissionMode::Plan
        {
            return None;
        }
        wb.live(&self.session)
    }

    fn holds_grant(&self, state: &LiveState) -> bool {
        state.can_send_input()
            && state.grant.as_ref().is_some_and(|grant| {
                grant.toolsets.app == AppActions::Full
                    && grant.agent_id == self.run
                    && grant.choice_identity == self.choice_identity
            })
    }
}

/// One request from an active turn that may submit a draft.
pub struct Submission {
    owner: Owner,
    origin: setup_rights::Origin,
    received_turn: String,
}

impl Submission {
    /// Recheck the exact active turn and grant before admitting a proposal.
    /// Revalidate the Desktop authority with nonblocking guards in the closure.
    /// Only update the in-memory review queue while the live turn is locked.
    pub fn admit(self, current: &Authority, enqueue: impl FnOnce(Owner) -> Outcome) -> Outcome {
        let Self {
            owner,
            origin,
            received_turn,
        } = self;
        if current.composer_authority.as_deref() != Some(origin.authority().as_str()) {
            return Outcome::Unavailable;
        }
        let Some(live) = owner.eligible_live(current) else {
            return Outcome::Unavailable;
        };
        let state = live.state();
        if !owner.holds_grant(&state)
            || !origin.matches(&state)
            || state.turns.front().is_none_or(|turn| turn.id != received_turn)
        {
            return Outcome::Unavailable;
        }
        enqueue(owner)
    }
}

/// Desktop's local, human-owned review queue.
pub trait Review: Send + Sync {
    /// Return the current authority only when policy and the review surface permit setup.
    /// This snapshot must be cheap and must not read credentials.
    fn authority(&self) -> Option<Authority>;

    /// Queue one draft per authority epoch through Submission::admit.
    /// The human decision path checks the owner again before saving.
    fn propose(&self, submission: Submission, proposal: Proposal) -> Outcome;

    /// Recheck the owner and report this origin's latest accepted submission.
    /// A rejected conflict leaves the previous receipt intact.
    /// Return Pending until the run records the outcome, or Unavailable for a missing receipt.
    fn status(&self, owner: Owner) -> Outcome;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pending,
    Declined,
    Unavailable,
    Conflict,
    /// The person approved the profile and Desktop saved it.
    Applied,
}

impl Outcome {
    fn response(self) -> Value {
        let (status, message) = match self {
            Self::Pending => (
                "pending",
                "A draft awaits human review in Desktop. Use acp.setup.status after review.",
            ),
            Self::Declined => ("declined", "The person declined the custom ACP profile."),
            Self::Unavailable => (
                "unavailable",
                "Custom ACP setup or its latest proposal is unavailable in this session. Ask the person to review it in Desktop.",
            ),
            Self::Conflict => (
                "conflict",
                "The proposal conflicts with another draft or a saved profile. Ask the person to review it in Desktop.",
            ),
            Self::Applied => (
                "applied",
                "Desktop saved the human-approved profile. Launch is a separate step for the person.",
            ),
        };
        json!({"status": status, "message": message})
    }
}

pub(crate) fn unavailable() -> Value {
    Outcome::Unavailable.response()
}

const ENV_GUIDANCE: &str =
    "Desktop cannot save environment values. Omit env and use an agent that needs no custom environment variables.";

fn invalid_proposal() -> Value {
    json!({"status": "invalid", "message": "Check acp.setup.help. Supply a version 1 ACP profile with a local command and literal arguments. Omit env."})
}

#[derive(Clone, Copy)]
pub enum Action {
    Help,
    Propose,
    Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalArgs<'a> {
    profile: &'a str,
}

impl Action {
    pub(crate) fn proposal_args() -> Value {
        json!({
            "type": "object", "required": ["profile"], "additionalProperties": false,
            "properties": {"profile": {
                "type": "string",
                "description": "One portable JSON profile as text. Use acp.setup.help for the format. Keep credentials out."
            }}
        })
    }

    pub(crate) fn run(
        self,
        wb: &Workbench,
        caller: &str,
        grant: Option<&Grant>,
        args: Option<&Value>,
        received_turn: Option<String>,
    ) -> Value {
        let (Some(grant), Some(review)) = (grant, wb.inner.host.acp_setup()) else {
            return unavailable();
        };
        let Some(owner) = context(wb, caller, grant, review.as_ref()) else {
            return unavailable();
        };
        match self {
            Self::Help | Self::Status
                if args.is_some_and(|args| !args.as_object().is_some_and(|args| args.is_empty())) =>
            {
                json!({"status": "invalid", "message": "This action takes no arguments."})
            }
            Self::Help => help(),
            Self::Status => match review.status(owner) {
                Outcome::Unavailable => json!({
                    "status": "unavailable",
                    "message": "No custom ACP proposal is available to this run."
                }),
                outcome => outcome.response(),
            },
            Self::Propose => {
                let (Some(received_turn), Some(composer)) =
                    (received_turn, owner.authority.composer_authority.as_deref())
                else {
                    return unavailable();
                };
                let Some(origin) = setup_rights::origin(wb, caller, &owner.run).filter(|origin| {
                    origin.authority().as_str() == composer && origin.scope() == owner.authority.scope
                }) else {
                    return unavailable();
                };
                let Some(args @ Value::Object(_)) = args else {
                    return invalid_proposal();
                };
                let Ok(ProposalArgs { profile }) = ProposalArgs::deserialize(args) else {
                    return invalid_proposal();
                };
                let Ok(proposal) = validate(profile) else {
                    return invalid_proposal();
                };
                if proposal.requires_environment() {
                    return json!({"status": "invalid", "message": ENV_GUIDANCE});
                }
                let submission = Submission {
                    owner,
                    origin,
                    received_turn,
                };
                review.propose(submission, proposal).response()
            }
        }
    }
}

fn help() -> Value {
    json!({
        "status": "done",
        "proposal_action": PROPOSE,
        "status_action": STATUS,
        "example": EXAMPLE,
        "guidance": [
            "Send the profile as JSON text in args.profile. Use version 1 and protocol acp.",
            "Use the absolute path to an installed executable that speaks ACP over stdin and stdout.",
            "Replace the example path with the exact local path. Use the agent executable directly.",
            "Pass args as an array of literal strings. Avoid shell commands, pipes, and variable expansion.",
            ENV_GUIDANCE,
            "Keep credentials out of the whole proposal, including args. Omit nexusTools to leave Nexus tools off.",
            "Submit the draft during a direct Desktop composer turn.",
            "Ask the person to review the executable and arguments in Desktop. They decide whether to save.",
            "After review, use acp.setup.status. The person can choose when to start a saved profile."
        ],
        "common_errors": [
            "Invalid profile. Check the version, protocol, absolute path and literal args. Omit env.",
            "Profile too large. Shorten the profile so it fits in 64 KiB with defaults included.",
            "Unavailable. Ask the person to complete setup in Desktop.",
            "Conflict. Ask the person to inspect pending drafts or existing profiles before proposing again."
        ]
    })
}

fn eligible(record: &ThreadRecord) -> bool {
    let summary = &record.summary;
    summary.agent != SessionAgent::Acp
        && summary.orchestration
        && summary.parent_thread_id.is_none()
        && summary.depth == 0
        && !summary.side_chat
        && !summary.archived
}

fn context(wb: &Workbench, caller: &str, grant: &Grant, review: &dyn Review) -> Option<Owner> {
    if grant.toolsets.app != AppActions::Full {
        return None;
    }
    let authority = review.authority()?;
    let owner = Owner {
        workbench: Arc::downgrade(&wb.inner),
        session: caller.into(),
        run: grant.agent_id.clone(),
        choice_identity: grant.choice_identity.clone(),
        authority,
    };
    owner.is_current(&owner.authority).then_some(owner)
}

/// Pin the turn at RPC ingress before the blocking validation can take time.
pub(crate) fn received_turn(wb: &Workbench, caller: &str, grant: Option<&Grant>) -> Option<String> {
    let run = &grant.filter(|grant| grant.toolsets.app == AppActions::Full)?.agent_id;
    let live = wb.live(caller)?;
    let state = live.state();
    let turn = state.turns.front()?;
    (state.grant.as_ref().is_some_and(|grant| grant.agent_id == *run) && turn.phase == TurnPhase::Active)
        .then(|| turn.id.clone())
}

pub(crate) async fn available(wb: &Workbench, caller: &str, grant: Option<&Grant>) -> bool {
    let Some(grant) = grant.filter(|grant| grant.toolsets.app == AppActions::Full).cloned() else {
        return false;
    };
    let wb = wb.clone();
    let caller = caller.to_owned();
    nexus_task::spawn_blocking(move || available_now(&wb, &caller, Some(&grant)))
        .await
        .unwrap_or(false)
}

pub(crate) fn available_now(wb: &Workbench, caller: &str, grant: Option<&Grant>) -> bool {
    grant
        .zip(wb.inner.host.acp_setup())
        .is_some_and(|(grant, review)| context(wb, caller, grant, review.as_ref()).is_some())
}

#[cfg(test)]
mod tests;

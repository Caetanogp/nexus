//! Confirm-tier actions ask the person first. `do_app_action` answers `pending` with a request id, and the calling
//! session shows a card, like the session-start card (`session_choice.rs`): Approve runs the action, Decline refuses it
//! with the code `declined`. Either way the answer reaches the agent as a message, which wakes it if its turn ended.
//!
//! Requests live in memory only: a restart forgets them, so nothing the person never saw runs.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::{Action, Owned, run_store, store};
use crate::Workbench;
use crate::event::WbEvent;
use crate::linked::{OrchCode, OrchError};

/// The most requests one session may have waiting.
pub const MAX_WAITING: usize = 3;

/// What the card in the calling session asks (`actionRequests` on its summary).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequest {
    pub id: String,
    /// The action's id, such as `session.delete`.
    pub action: String,
    /// "Delete “Fix the build”?"
    pub question: String,
    /// One line on what it does.
    pub detail: String,
}

pub mod mcp;

struct Waiting {
    caller: String,
    scope: String,
    action: &'static Action,
    args: Value,
    request: ActionRequest,
    order: u64,
}

/// The requests waiting for the person, oldest first.
#[derive(Default)]
pub(crate) struct Requests {
    waiting: Vec<Waiting>,
    additions: Vec<mcp::Pending>,
    mcp_results: Vec<mcp::desktop::Receipt>,
    next_order: u64,
}

/// What the card asks for `action` with `args`, found before anything waits: a target the caller may not touch, or
/// bad arguments, refuse the call at once.
fn card(workbench: &Workbench, caller: &str, action: &Action, args: &Value) -> Result<(String, String), OrchError> {
    let targets = Owned::new(workbench);
    let empty = serde_json::Map::new();
    let args = match args {
        Value::Object(args) => args,
        Value::Null => &empty,
        _ => return Err(OrchError::new(OrchCode::BadInput, "The arguments are one JSON object.")),
    };
    match action.id {
        "session.delete" => store::session_delete_card(&targets, caller, args),
        id => Ok((format!("Run {id}?"), action.summary.to_string())),
    }
}

impl Requests {
    fn next_order(&mut self) -> u64 {
        self.next_order += 1;
        self.next_order
    }

    fn active(&mut self, now: Instant) -> &[Waiting] {
        self.remove_expired(now);
        &self.waiting
    }

    fn full_for(&mut self, caller: &str, now: Instant) -> bool {
        let store = self.active(now).iter().filter(|w| w.caller == caller).count();
        let additions = self.additions.iter().filter(|p| p.caller() == caller).count();
        store + additions >= MAX_WAITING
    }

    fn enqueue(
        &mut self,
        caller: &str,
        scope: String,
        action: &'static Action,
        (question, detail): (String, String),
        now: Instant,
        args: Value,
    ) -> Result<String, OrchError> {
        if self.full_for(caller, now) {
            return Err(OrchError::new(
                OrchCode::BadInput,
                format!("{MAX_WAITING} requests already wait for the person. Wait for their answers."),
            ));
        }
        let id = format!("r_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let order = self.next_order();
        self.waiting.push(Waiting {
            caller: caller.into(),
            scope,
            action,
            args,
            order,
            request: ActionRequest {
                id: id.clone(),
                action: action.id.into(),
                question,
                detail,
            },
        });
        Ok(id)
    }
}

impl Workbench {
    fn app_requests(&self) -> std::sync::MutexGuard<'_, Requests> {
        self.inner.app_requests.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Session `caller` asks to run Confirm-tier `action`: a card asks the person, and the call answers `pending`.
    pub(crate) fn ask_app_action(
        &self,
        caller: &str,
        action: &'static Action,
        args: Value,
    ) -> Result<Value, OrchError> {
        let (question, detail) = card(self, caller, action, &args)?;
        let id = self.app_requests().enqueue(
            caller,
            self.config().scope,
            action,
            (question, detail),
            Instant::now(),
            args,
        )?;
        self.emit_summary(caller);
        Ok(json!({
            "status": "pending",
            "request": id,
            "next": "The person answers on a card in this session. End your turn: the answer arrives as a message.",
        }))
    }

    /// The requests session `thread_id` has waiting, oldest first: its summary's `actionRequests`.
    pub(crate) fn app_action_requests(&self, thread_id: &str) -> Vec<ActionRequest> {
        self.visible_app_actions(thread_id)
    }

    /// The person's answer to request `request` of session `thread_id`: approve runs the action, as the agent asked
    /// it, with the ownership check again; decline refuses it. The agent hears the outcome as a message. Blocking:
    /// the action may wait on the store or on git.
    pub fn answer_app_action(&self, thread_id: &str, request: &str, approve: bool) -> crate::Result<Value> {
        let waiting = {
            let mut requests = self.app_requests();
            let at = requests
                .waiting
                .iter()
                .position(|w| w.caller == thread_id && w.request.id == request && self.in_scope(&w.scope))
                .ok_or("That request is no longer waiting.")?;
            requests.waiting.remove(at)
        };
        self.emit_summary(thread_id);
        let Waiting { action, args, .. } = waiting;
        if !approve {
            let refusal = OrchError::new(
                OrchCode::Declined,
                format!("The person declined {}. Don't ask again unless they say so.", action.id),
            );
            self.tell_agent(thread_id, request, &json!({"status": "refused", "error": refusal}));
            return Ok(json!({"status": "declined"}));
        }
        match run_store(self, &Owned::new(self), action, &args) {
            Ok(outcome) => {
                let title = self.record(thread_id).map(|r| r.summary.title).unwrap_or_default();
                self.tell_app_action(thread_id, &title, action, &outcome.result, None);
                let done = json!({"status": "done", "result": outcome.result});
                self.tell_agent(thread_id, request, &done);
                Ok(done)
            }
            Err(error) => {
                self.tell_agent(thread_id, request, &json!({"status": "refused", "error": error}));
                Err(error.message)
            }
        }
    }

    /// The answer to request `request`, for session `thread_id`'s agent. An agent that is not running finds it in the
    /// transcript.
    pub(super) fn tell_agent(&self, thread_id: &str, request: &str, answer: &Value) {
        let text = format!("The answer to your app action request {request}: {answer}");
        // `steer_notice` needs Tokio; without it the notice stays in the transcript.
        if tokio::runtime::Handle::try_current().is_ok() && self.steer_notice(thread_id, &text).is_ok() {
            return;
        }
        if let Err(error) = self.append(thread_id, WbEvent::Notice { text }) {
            eprintln!("nexus-workbench: {thread_id}: {error}");
        }
    }
}

//! Desktop-to-desktop control over the device link (`session_sync/LINK.md`): this computer dials another of the
//! person's computers through Gateway's relay, as the phone does, and asks it one request or command on that link.
//! Nothing is stored on Gateway and nothing is polled. The other computer runs it through the same checks as a phone's
//! (`link_request.rs`, `Workbench::control_direct`).
//!
//! The link is the only way to another computer. A computer that Gateway does not list as connected, or a link that
//! does not open, is unreachable: nothing reached it. Once a request is on the link, a dropped link is an error, never a
//! second send.

use std::sync::Arc;
use std::time::Duration;

use nexus_link::channel::{self, Link, Out, Signer};
use nexus_link::message::{Command, Hello, Message};
use serde_json::{Value, json};

use super::*;
use crate::session_sync::Backend;
use crate::session_sync::control::Action;

/// How long a link waits for the other computer's answer.
const ANSWER_WAIT: Duration = Duration::from_secs(30);

const DROPPED: &str = "The link to the other computer closed before it answered. Check the other computer.";
const NO_ANSWER: &str = "The other computer did not answer in time. Check the other computer.";
const CLAIMED: &str = "The other computer took the command but did not confirm it yet. Check the session there.";
const INVALID_REPLY: &str = "The other computer did not return a verified reply.";
/// No link opened: Gateway does not list the computer as connected, or its link refused this device.
pub(crate) const UNREACHABLE: &str =
    "This computer isn't reachable now. Check that Nexus is open on it and that it is online.";

impl Api {
    /// `operation` to `computer` over the device link.
    pub(super) async fn request_over_link(
        &self,
        backend: &Arc<dyn Backend>,
        computer: &str,
        id: &str,
        operation: &Operation,
    ) -> Result<CallResult> {
        let (target, mut link, hello) = self.open_link(backend, computer).await?.ok_or(UNREACHABLE)?;
        if let Some(why) = operation.unsupported(&hello.capabilities) {
            return Err(why.into());
        }
        let now = crate::now_ms();
        let expires_at = now + operation.admission_ms();
        let request = json!({
            "version": 1, "kind": "computerRequest", "scope": target.scope, "computerId": computer, "id": id,
            "senderDeviceId": target.me, "runnerDeviceId": target.runner_device_id, "generation": hello.generation,
            "issuedAt": now, "expiresAt": expires_at, "operation": operation,
        });
        if !send(&link, Message::Request { id: id.into(), request }).await {
            return Err(UNREACHABLE.into());
        }
        let reply = answer(&mut link, |message| match message {
            Message::Reply { id: got, reply } if got == id => Some(Ok(reply)),
            Message::Error(error) if error.id.as_deref() == Some(id) => Some(Err(error.message.unwrap_or(error.code))),
            _ => None,
        })
        .await
        .unwrap_or_else(|| Err(NO_ANSWER.into()))?;
        Ok(CallResult {
            request_id: id.into(),
            state: "replied".into(),
            result: Some(reply_outcome(&reply, computer, id, &target.me)?),
            expires_at,
        })
    }

    /// `action` on `thread`, which runs on `computer`, over the device link. The answer is the command's row: `id`,
    /// `threadId` and `state` (`completed` or `rejected`).
    pub(super) async fn command_over_link(
        &self,
        backend: &Arc<dyn Backend>,
        computer: &str,
        thread: &str,
        id: &str,
        action: &Action,
    ) -> Result<Value> {
        let (_, mut link, _) = self.open_link(backend, computer).await?.ok_or(UNREACHABLE)?;
        let action = serde_json::to_value(action).map_err(|_| "Invalid session command.")?;
        let command = Message::Command(Command {
            id: id.into(),
            thread_id: thread.into(),
            action,
        });
        if !send(&link, command).await {
            return Err(UNREACHABLE.into());
        }
        let mut claimed = false;
        let state = answer(&mut link, |message| match message {
            Message::CommandState(state) if state.id == id && state.state == "claimed" => {
                claimed = true;
                None
            }
            Message::CommandState(state) if state.id == id => Some(Ok(state)),
            Message::Error(error) if error.id.as_deref() == Some(id) || error.thread_id.as_deref() == Some(thread) => {
                Some(Err(error.message.unwrap_or(error.code)))
            }
            _ => None,
        })
        .await
        .unwrap_or_else(|| Err(if claimed { CLAIMED } else { NO_ANSWER }.into()))?;
        let mut row = json!({"id": id, "threadId": thread, "state": state.state});
        if let Some(reason) = state.reason {
            row["reason"] = json!(reason);
        }
        Ok(row)
    }

    /// A verified link to `computer` and its `hello`. None when Gateway does not list it as connected or the link
    /// does not open.
    async fn open_link(&self, backend: &Arc<dyn Backend>, computer: &str) -> Result<Option<(LinkTarget, Link, Hello)>> {
        let transport = backend.computer().ok_or("Computer transport unavailable.")?;
        let Some(target) = worker::bounded(transport.link_target(computer.to_string())).await? else {
            return Ok(None);
        };
        let Some(access) = backend.link_access() else {
            return Ok(None);
        };
        let signer = backend.clone();
        let sign: Signer = Arc::new(move |message: &[u8]| signer.link_sign(message).unwrap_or([0; 64]));
        let relay = nexus_link::gateway::Target {
            gateway: access.gateway.clone(),
            computer_id: computer.into(),
            device_id: target.me.clone(),
            token: access.token,
            client: access.client,
        };
        let Ok(socket) =
            nexus_link::gateway::connect(&relay, backend.control_now(), &|text| sign(text.as_bytes())).await
        else {
            return Ok(None);
        };
        let binding = nexus_link::auth::Binding {
            gateway_origin: nexus_link::auth::origin(&access.gateway),
            tenant_id: access.tenant_id,
            person_id: access.person_id,
            computer_id: computer.into(),
        };
        let expect = (target.runner_device_id.as_str(), target.runner_key);
        let Ok(accepted) = channel::connect(socket, &binding, &target.me, &sign, expect, Vec::new(), None).await else {
            return Ok(None);
        };
        let mut link = accepted.link;
        let hello = tokio::time::timeout(channel::AUTH_DEADLINE, next(&mut link)).await;
        let Ok(Some(Message::Hello(hello))) = hello else {
            return Ok(None);
        };
        Ok(Some((target, link, hello)))
    }
}

async fn send(link: &Link, message: Message) -> bool {
    match serde_json::to_value(message) {
        Ok(doc) => link.outbox.send(Out::Doc(doc)).await.is_ok(),
        Err(_) => false,
    }
}

/// The next message on `link`, past the ones that carry nothing here. None once the link closed.
async fn next(link: &mut Link) -> Option<Message> {
    loop {
        let doc = link.inbox.recv().await?;
        match serde_json::from_value::<Message>(doc) {
            Ok(Message::Ping { .. } | Message::Pong { .. } | Message::Ack { .. } | Message::Unknown) | Err(_) => {}
            Ok(message) => return Some(message),
        }
    }
}

/// Waits up to [`ANSWER_WAIT`] for the message `pick` takes. A `bye` or a closed link ends the wait with an error.
/// None when the time ran out.
async fn answer<T>(
    link: &mut Link,
    mut pick: impl FnMut(Message) -> Option<std::result::Result<T, String>>,
) -> Option<Result<T>> {
    let waiting = async {
        loop {
            match next(link).await {
                None => return Err(DROPPED.to_string()),
                Some(Message::Bye { reason }) => return Err(gone(&reason)),
                Some(message) => {
                    if let Some(answer) = pick(message) {
                        return answer;
                    }
                }
            }
        }
    };
    tokio::time::timeout(ANSWER_WAIT, waiting).await.ok()
}

/// Why the other computer ended the link, by its `bye` reason (LINK.md, section 10.4).
fn gone(reason: &str) -> String {
    match reason {
        "remote_control_off" => "Remote control is off on the other computer.".into(),
        "policy" => "The other computer's organization does not allow this.".into(),
        "revoked" => "The other computer no longer lets this computer control it.".into(),
        "computer_sleeping" => "The other computer went to sleep. Try again when it wakes.".into(),
        "signed_out" => "The other computer signed out.".into(),
        _ => DROPPED.into(),
    }
}

/// The result in a `reply`, once it names this request, this computer and this device wherever it names them. A
/// refusal sent before the request could be read names fewer.
fn reply_outcome(reply: &Value, computer: &str, id: &str, me: &str) -> Result<Outcome> {
    let names = |field: &str, want: &str| reply.get(field).and_then(Value::as_str).is_none_or(|got| got == want);
    if reply["version"] != 1
        || reply["kind"] != "computerReply"
        || !names("requestId", id)
        || !names("computerId", computer)
        || !names("recipientDeviceId", me)
    {
        return Err(INVALID_REPLY.into());
    }
    serde_json::from_value(reply["result"].clone()).map_err(|_| INVALID_REPLY.into())
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;

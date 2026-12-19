//! A computer request that came over the device link (LINK.md, Messages): the same JSON the phone seals for
//! `/v1/computers/{id}/requests`, now in the clear inside the link, from the phone the link verified. It runs through
//! the mailbox's code: the same reservation by id, the same admission and the same handlers. Its reply is the JSON the
//! computer seals today, sent back on the link.

use super::worker::{bounded, hash};
use super::*;
use crate::device_link::consent_snapshot::{Desktop, UNREAD};
use serde_json::{Value, json};
use std::path::Path;

/// The request body, as the phone seals it today.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    version: u8,
    kind: String,
    scope: Scope,
    computer_id: String,
    id: String,
    sender_device_id: String,
    runner_device_id: String,
    generation: i64,
    issued_at: i64,
    expires_at: i64,
    operation: Operation,
}

fn refused(code: &str, message: &str) -> Outcome {
    Outcome::Refused {
        code: code.into(),
        message: message.into(),
    }
}

/// A refusal before the request could be answered in full. It still names the request (`requestId`) and the computer
/// (`computerId`) whenever the body says them, so the phone routes it (LINK.md, section 5).
pub(crate) fn refusal_reply(body: &Value, code: &str, message: &str) -> Value {
    let mut reply = json!({"version": 1, "kind": "computerReply", "result": refused(code, message)});
    for (from, to) in [("id", "requestId"), ("computerId", "computerId")] {
        if let Some(value) = body.get(from).and_then(Value::as_str) {
            reply[to] = json!(value);
        }
    }
    reply
}

/// Whether `body` reads as a request: the fields `link_request` parses, and an operation the computer takes.
#[cfg(test)]
pub(crate) fn readable(body: &Value) -> bool {
    serde_json::from_value::<Body>(body.clone()).is_ok_and(|body| body.operation.valid())
}

impl Api {
    /// Answers `body` from `phone`. Returns the reply JSON for the link's `reply`.
    pub(crate) async fn link_request(&self, phone: &str, body: Value) -> Value {
        self.answer_link_request(phone, body, None).await
    }

    /// Answers `body` from `phone` for the desktop app's computer `computer_id`, which `nexus devices serve` hosts in
    /// the desktop's link folder `dir` while the app is away (`device_link/away.rs`). The same checks run, with the
    /// desktop's consent from that folder in place of this computer's (`device_link/consent_snapshot.rs`). Public for
    /// the tests that play the service.
    #[doc(hidden)]
    pub async fn desktop_link_request(&self, dir: &Path, computer_id: &str, phone: &str, body: Value) -> Value {
        let desktop = Desktop {
            dir: dir.to_path_buf(),
            computer_id: computer_id.to_string(),
        };
        self.answer_link_request(phone, body, Some(desktop)).await
    }

    async fn answer_link_request(&self, phone: &str, body: Value, desktop: Option<Desktop>) -> Value {
        let Ok(backend) = self.computer_backend() else {
            return refusal_reply(&body, "unavailable", "This computer cannot take requests now.");
        };
        let request_hash = hash(&serde_json::to_vec(&body).unwrap_or_default());
        let Ok(parsed) = serde_json::from_value::<Body>(body.clone()) else {
            return refusal_reply(&body, "invalid_request", "The request could not be read.");
        };
        let body = parsed;
        let outcome = self.link_outcome(&backend, phone, &body, &request_hash, desktop).await;
        let runner = bounded(backend.link_device()).await.unwrap_or_default();
        json!({
            "version": 1, "kind": "computerReply", "scope": body.scope, "computerId": body.computer_id,
            "requestId": body.id, "requestHash": request_hash, "runnerDeviceId": runner,
            "recipientDeviceId": phone, "result": outcome,
        })
    }

    async fn link_outcome(
        &self,
        backend: &Arc<dyn crate::session_sync::Backend>,
        phone: &str,
        body: &Body,
        request_hash: &str,
        desktop: Option<Desktop>,
    ) -> Outcome {
        let wb = self.workbench();
        let identity = backend.identity().clone();
        let info = match &desktop {
            // The desktop's computer at its consent's generation. No consent to read: the desktop gave none here.
            Some(desktop) => match desktop.consent(&identity) {
                Some(consent) => Ok(Info {
                    available: true,
                    computer_id: desktop.computer_id.clone(),
                    name: String::new(),
                    enabled: consent.enabled,
                    scope: None,
                    runner_device_id: None,
                    generation: consent.generation,
                }),
                None => return refused("unavailable", UNREAD),
            },
            None => self.computer_info().await,
        };
        let Ok(info) = info else {
            return refused("unavailable", "This computer cannot take requests now.");
        };
        let runner = bounded(backend.link_device()).await.ok();
        let scope = backend.link_access().map(|access| Scope {
            gateway: access.gateway,
            tenant_id: access.tenant_id,
            person_id: access.person_id,
        });
        let now = backend.control_now();
        let uuid = |value: &str| uuid::Uuid::try_parse(value).is_ok_and(|id| id.hyphenated().to_string() == value);
        let ttl = body.expires_at.saturating_sub(body.issued_at);
        if body.version != 1
            || body.kind != "computerRequest"
            || Some(&body.scope) != scope.as_ref()
            || body.computer_id != info.computer_id
            || Some(&body.runner_device_id) != runner.as_ref()
            || body.sender_device_id != phone
            || !uuid(&body.id)
            || body.expires_at <= now
            || ttl <= 0
            || ttl > body.operation.admission_ms()
            || body.issued_at > now + 5_000
            || !body.operation.valid()
        {
            return refused(
                "invalid_request",
                "The request does not fit this computer. Refresh and try again.",
            );
        }
        if body.generation != info.generation {
            return refused("unavailable", "This computer changed. Refresh and try again.");
        }
        let target = RequestTarget {
            id: body.id.clone(),
            hash: request_hash.to_string(),
            sender: phone.to_string(),
            computer_id: body.computer_id.clone(),
            generation: body.generation,
            expires_at: body.expires_at,
            creation_hash: None,
            desktop,
        };
        let reserved = wb.store().computer_reserve(&identity.scope, &identity.user, &target);
        match reserved {
            Ok(true) => {}
            // A request seen before never runs again: only a provable session or none.
            Ok(false) => {
                let stored = wb.store().computer_request(&identity.scope, &identity.user, &target.id);
                return match stored {
                    Ok(Some(stored)) if stored.sender == phone => self.recovered_computer_result(&stored),
                    _ => Outcome::Uncertain { thread_id: None },
                };
            }
            Err(_) => return refused("unavailable", "This computer cannot take requests now."),
        }
        let staged = wb
            .store()
            .computer_stage(&identity.scope, &identity.user, &target, "executing");
        if staged.is_err() {
            return Outcome::Uncertain { thread_id: None };
        }
        let request = Request {
            target: target.clone(),
            operation: body.operation.clone(),
        };
        let outcome = self.answer_request(backend, &info, request).await;
        // Its reply goes on the link: nothing waits for the mailbox.
        let _ = wb.store().computer_ack(&identity.scope, &identity.user, &target.id);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_names_the_request_and_the_computer_when_the_body_does() {
        let body = json!({"id": "r-1", "computerId": "c-1", "operation": "unreadable"});
        let reply = refusal_reply(&body, "invalid_request", "The request could not be read.");
        assert_eq!(reply["requestId"], "r-1");
        assert_eq!(reply["computerId"], "c-1");
        assert_eq!(reply["result"]["kind"], "refused");
        assert_eq!(reply["result"]["code"], "invalid_request");
        let bare = refusal_reply(&json!("not an object"), "invalid_request", "No.");
        assert!(bare.get("requestId").is_none() && bare.get("computerId").is_none());
    }
}

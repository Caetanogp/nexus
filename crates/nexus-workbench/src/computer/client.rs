//! The local renderer's typed client. The journal keeps no plaintext content ([`kept`]); the native device key stays in
//! transport.
use super::worker::{bounded, hash};
use super::*;
use crate::session_sync::{Backend, ContentPolicy, DeviceTrust};

/// Whether this computer may control another of the person's computers: in the pairing preview, or when Gateway
/// vouches for the person's devices.
fn desktop_control(preview: bool, trust: DeviceTrust) -> bool {
    preview || trust == DeviceTrust::Gateway
}

impl Api {
    pub(super) async fn computer_answer<T: Send>(
        &self,
        backend: &dyn Backend,
        call: BoxFuture<'_, Result<T>>,
    ) -> Result<T> {
        if !self.workbench().sync_current(backend) {
            return Err("Account changed.".into());
        }
        let result = bounded(call).await?;
        if !self.workbench().sync_current(backend) {
            return Err("Account changed.".into());
        }
        Ok(result)
    }

    pub(super) async fn computer_sender(&self) -> Result<Arc<dyn Backend>> {
        let backend = self.computer_backend()?;
        if !matches!(
            self.workbench().sync_policy(backend.as_ref()).await,
            Ok(ContentPolicy::UserOnly | ContentPolicy::UserAndOrgAdmins)
        ) {
            return Err("Encrypted sessions are not available in this organization.".into());
        }
        Ok(backend)
    }
    pub(super) async fn desktop_computer_sender(&self) -> Result<Arc<dyn Backend>> {
        let trust = self
            .computer_backend()
            .map_or(DeviceTrust::Approvals, |backend| backend.device_trust());
        if !desktop_control(self.workbench().config().remote_pairing_preview, trust) {
            return Err("Desktop-to-desktop control is unavailable.".into());
        }
        self.computer_sender().await
    }

    pub async fn computer_list(&self) -> Result<serde_json::Value> {
        let backend = self.desktop_computer_sender().await?;
        self.computer_answer(
            backend.as_ref(),
            backend.computer().ok_or("Computer transport unavailable.")?.computers(),
        )
        .await
    }
    /// Remove from list: takes another, offline computer off the person's list. Its device stays trusted.
    pub async fn computer_remove_from_list(&self, computer_id: String) -> Result<ListRemoval> {
        let backend = self.desktop_computer_sender().await?;
        self.computer_answer(
            backend.as_ref(),
            backend
                .computer()
                .ok_or("Computer transport unavailable.")?
                .remove_from_list(computer_id),
        )
        .await
    }
    /// `operation` on `computer_id`, over the device link. The answer is journaled under `request_id`: the same id
    /// again reads it back and is never sent a second time.
    pub async fn computer_request(
        &self,
        computer_id: String,
        request_id: String,
        operation: Operation,
    ) -> Result<CallResult> {
        let backend = self.desktop_computer_sender().await?;
        let digest = hash(&serde_json::to_vec(&(&computer_id, &operation)).map_err(|_| "Invalid computer request.")?);
        if let Some((old, saved)) = self.journaled(&backend, REQUEST, &request_id)? {
            if old != digest || saved.target != computer_id {
                return Err("This request ID already belongs to another start.".into());
            }
            return answer_in(saved);
        }
        let result = self
            .request_over_link(&backend, &computer_id, &request_id, &operation)
            .await;
        if !self.workbench().sync_current(backend.as_ref()) {
            return Err("Account changed.".into());
        }
        let result = result?;
        self.journal(&backend, &digest, REQUEST, &request_id, &computer_id, &kept(&result))?;
        Ok(result)
    }
    /// The journaled answer to `request_id`, a request this computer sent `computer_id`. An answer that carried
    /// content comes back with its state only ([`kept`]).
    pub async fn computer_request_get(&self, computer_id: String, request_id: String) -> Result<CallResult> {
        let backend = self.desktop_computer_sender().await?;
        let (_, saved) = self
            .journaled(&backend, REQUEST, &request_id)?
            .ok_or("This computer request is not in this account's journal.")?;
        if saved.target != computer_id {
            return Err("This request belongs to another computer.".into());
        }
        answer_in(saved)
    }
    pub async fn synced_thread_page(
        &self,
        thread_id: String,
        before: Option<i64>,
        after: Option<i64>,
        limit: Option<usize>,
    ) -> Result<serde_json::Value> {
        let backend = self.desktop_computer_sender().await?;
        self.computer_answer(
            backend.as_ref(),
            backend
                .computer()
                .ok_or("Computer transport unavailable.")?
                .synced_page(thread_id, before, after, limit.unwrap_or(100).clamp(1, 100)),
        )
        .await
    }
    /// `action` on another computer's session, over the device link to `computer_id`, the computer the session runs
    /// on. The command's row is journaled under `request_id`, as a request's answer is.
    pub async fn synced_command(
        &self,
        thread_id: String,
        request_id: String,
        action: crate::session_sync::control::Action,
        computer_id: Option<String>,
    ) -> Result<serde_json::Value> {
        if !action.valid() {
            return Err("Invalid session command.".into());
        }
        let backend = self.desktop_computer_sender().await?;
        let digest = hash(&serde_json::to_vec(&(&thread_id, &action)).map_err(|_| "Invalid session command.")?);
        if let Some((old, saved)) = self.journaled(&backend, COMMAND, &request_id)? {
            if old != digest || saved.target != thread_id {
                return Err("This request ID belongs to another command.".into());
            }
            return row_in(saved);
        }
        let computer = computer_id.ok_or("Name the computer this session runs on.")?;
        let row = self
            .command_over_link(&backend, &computer, &thread_id, &request_id, &action)
            .await;
        if !self.workbench().sync_current(backend.as_ref()) {
            return Err("Account changed.".into());
        }
        let row = row?;
        self.journal(&backend, &digest, COMMAND, &request_id, &thread_id, &row)?;
        Ok(row)
    }
    /// The journaled row of `request_id`, a command this computer sent on `thread_id`.
    pub async fn synced_command_get(&self, thread_id: String, request_id: String) -> Result<serde_json::Value> {
        let backend = self.desktop_computer_sender().await?;
        let (_, saved) = self
            .journaled(&backend, COMMAND, &request_id)?
            .ok_or("This session command is not in this account's journal.")?;
        if saved.target != thread_id {
            return Err("This command belongs to another session.".into());
        }
        row_in(saved)
    }
    fn journaled(&self, backend: &Arc<dyn Backend>, kind: &str, id: &str) -> Result<Option<(String, Outbound)>> {
        let identity = backend.identity();
        self.workbench()
            .store()
            .computer_outgoing(&identity.scope, &identity.user, kind, id)
    }
    fn journal<T: Serialize>(
        &self,
        backend: &Arc<dyn Backend>,
        digest: &str,
        kind: &str,
        id: &str,
        target: &str,
        answer: &T,
    ) -> Result<()> {
        let entry = Outbound {
            id: id.into(),
            target: target.into(),
            kind: kind.into(),
            body: serde_json::to_value(answer).map_err(|_| "Could not keep the answer.")?,
            expires_at: 0,
        };
        let identity = backend.identity();
        self.workbench()
            .store()
            .computer_outgoing_save(&identity.scope, &identity.user, digest, &entry)
    }
}

/// The journal's kinds: a request's answer, and a command's row.
const REQUEST: &str = "computer";
const COMMAND: &str = "thread";

/// An entry from before the link: it kept the sealed mailbox request, not an answer.
const SENT_BY_MAILBOX: &str =
    "This was sent through the old mailbox, which this version no longer reads. Send it again with a new request ID.";

/// What the journal keeps of an answer. The store holds no plaintext content (`storage.rs`), so an outcome with
/// projects, settings, branches or a diff keeps its state and drops the outcome. Ids, refusals and an uncertain start
/// stay: a repeated call needs them.
fn kept(answer: &CallResult) -> CallResult {
    let result = answer.result.as_ref().filter(|outcome| {
        matches!(
            outcome,
            Outcome::Created { .. } | Outcome::Compacted { .. } | Outcome::Refused { .. } | Outcome::Uncertain { .. }
        )
    });
    CallResult {
        result: result.cloned(),
        ..answer.clone()
    }
}

/// The answer kept in `saved`.
fn answer_in(saved: Outbound) -> Result<CallResult> {
    serde_json::from_value(saved.body).map_err(|_| SENT_BY_MAILBOX.into())
}

/// The command row kept in `saved`: it always has a `state`.
fn row_in(saved: Outbound) -> Result<serde_json::Value> {
    if saved.body.get("state").is_some_and(serde_json::Value::is_string) {
        Ok(saved.body)
    } else {
        Err(SENT_BY_MAILBOX.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_controls_another_in_the_preview_or_under_gateway_trust() {
        assert!(!desktop_control(false, DeviceTrust::Approvals));
        assert!(desktop_control(true, DeviceTrust::Approvals));
        assert!(desktop_control(false, DeviceTrust::Gateway));
        assert!(desktop_control(true, DeviceTrust::Gateway));
    }

    #[test]
    fn the_journal_keeps_a_refusal_and_drops_a_diff() {
        let answer = |result: Outcome| CallResult {
            request_id: "r".into(),
            state: "replied".into(),
            expires_at: 0,
            result: Some(result),
        };
        let diff = kept(&answer(Outcome::SessionChanges {
            thread_id: "t".into(),
            files: vec!["secret.rs".into()],
            patch: "+let key = 1;".into(),
            truncated: false,
        }));
        assert_eq!(diff.state, "replied");
        assert!(diff.result.is_none(), "no plaintext content in the store");
        let refused = kept(&answer(Outcome::Refused {
            code: "device_not_connected".into(),
            message: "Not connected.".into(),
        }));
        assert!(matches!(refused.result, Some(Outcome::Refused { code, .. }) if code == "device_not_connected"));
    }

    #[test]
    fn remove_from_list_reads_gateways_answers_as_the_phone_does() {
        // 404 `computer_not_found`: gone already, which counts as removed.
        assert_eq!(
            ListRemoval::from_refusal(404, Some("computer_not_found")),
            Some(ListRemoval::Removed)
        );
        assert_eq!(
            ListRemoval::from_refusal(409, Some("computer_online")),
            Some(ListRemoval::Online)
        );
        // An older Gateway with no such route.
        for (status, code) in [(404, None), (404, Some("not_found")), (405, None), (501, None)] {
            assert_eq!(
                ListRemoval::from_refusal(status, code),
                Some(ListRemoval::Unsupported),
                "{status} {code:?}"
            );
        }
        for (status, code) in [(409, Some("conflict")), (403, Some("forbidden")), (500, None)] {
            assert_eq!(ListRemoval::from_refusal(status, code), None, "{status} {code:?}");
        }
        assert_eq!(
            serde_json::to_value(ListRemoval::Unsupported).expect("serialize"),
            serde_json::json!("unsupported")
        );
    }
}

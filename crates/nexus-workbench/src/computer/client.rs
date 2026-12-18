//! The local renderer's typed client. Only ciphertext is journaled; the native device key stays in transport.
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
    pub async fn computer_request(
        &self,
        computer_id: String,
        request_id: String,
        operation: Operation,
    ) -> Result<CallResult> {
        let backend = self.desktop_computer_sender().await?;
        let transport = backend.computer().ok_or("Computer transport unavailable.")?;
        let digest = hash(&serde_json::to_vec(&(&computer_id, &operation)).map_err(|_| "Invalid computer request.")?);
        let stored = self.workbench().store().computer_outgoing(
            &backend.identity().scope,
            &backend.identity().user,
            "computer",
            &request_id,
        )?;
        // A request already sent through the mailbox stays there: its receipt is read there.
        if stored.is_none() {
            let linked = self
                .request_over_link(&backend, &computer_id, &request_id, &operation)
                .await;
            if !self.workbench().sync_current(backend.as_ref()) {
                return Err("Account changed.".into());
            }
            if let Some(result) = linked? {
                return Ok(result);
            }
        }
        let outbound = if let Some((old, outbound)) = stored {
            if old != digest || outbound.target != computer_id {
                return Err("This request ID already belongs to another start.".into());
            }
            outbound
        } else {
            let outbound = bounded(transport.seal_request(computer_id.clone(), request_id.clone(), operation)).await?;
            if !self.workbench().sync_current(backend.as_ref()) {
                return Err("Account changed.".into());
            }
            self.workbench().store().computer_outgoing_save(
                &backend.identity().scope,
                &backend.identity().user,
                &digest,
                &outbound,
            )?;
            let (saved, stored) = self
                .workbench()
                .store()
                .computer_outgoing(
                    &backend.identity().scope,
                    &backend.identity().user,
                    "computer",
                    &request_id,
                )?
                .ok_or("Computer request was not saved.")?;
            if saved != digest || stored.target != computer_id {
                return Err("This request ID already belongs to another start.".into());
            }
            stored
        };
        self.computer_answer(backend.as_ref(), transport.send_request(outbound))
            .await
    }
    pub async fn computer_request_get(&self, computer_id: String, request_id: String) -> Result<CallResult> {
        let backend = self.desktop_computer_sender().await?;
        let (_, outbound) = self
            .workbench()
            .store()
            .computer_outgoing(
                &backend.identity().scope,
                &backend.identity().user,
                "computer",
                &request_id,
            )?
            .ok_or("This computer request is not in this account's journal.")?;
        if outbound.target != computer_id {
            return Err("This request belongs to another computer.".into());
        }
        self.computer_answer(
            backend.as_ref(),
            backend
                .computer()
                .ok_or("Computer transport unavailable.")?
                .get_request(outbound),
        )
        .await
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
    /// `action` on another computer's session. With `computer_id`, the computer the session runs on, it goes over the
    /// device link when that computer is on it; else through the mailbox.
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
        let transport = backend.computer().ok_or("Computer transport unavailable.")?;
        let digest = hash(&serde_json::to_vec(&(&thread_id, &action)).map_err(|_| "Invalid session command.")?);
        let stored = self.workbench().store().computer_outgoing(
            &backend.identity().scope,
            &backend.identity().user,
            "thread",
            &request_id,
        )?;
        if let (None, Some(computer)) = (&stored, &computer_id) {
            let linked = self
                .command_over_link(&backend, computer, &thread_id, &request_id, &action)
                .await;
            if !self.workbench().sync_current(backend.as_ref()) {
                return Err("Account changed.".into());
            }
            if let Some(row) = linked? {
                return Ok(row);
            }
        }
        let outbound = if let Some((old, outbound)) = stored {
            if old != digest || outbound.target != thread_id {
                return Err("This request ID belongs to another command.".into());
            }
            outbound
        } else {
            let outbound = bounded(transport.seal_command(thread_id.clone(), request_id.clone(), action)).await?;
            if !self.workbench().sync_current(backend.as_ref()) {
                return Err("Account changed.".into());
            }
            self.workbench().store().computer_outgoing_save(
                &backend.identity().scope,
                &backend.identity().user,
                &digest,
                &outbound,
            )?;
            let (saved, outbound) = self
                .workbench()
                .store()
                .computer_outgoing(
                    &backend.identity().scope,
                    &backend.identity().user,
                    "thread",
                    &request_id,
                )?
                .ok_or("Session command was not saved.")?;
            if saved != digest {
                return Err("This request ID belongs to another command.".into());
            }
            outbound
        };
        self.computer_answer(backend.as_ref(), transport.send_command(outbound))
            .await
    }
    pub async fn synced_command_get(&self, thread_id: String, request_id: String) -> Result<serde_json::Value> {
        let backend = self.desktop_computer_sender().await?;
        let (_, outbound) = self
            .workbench()
            .store()
            .computer_outgoing(
                &backend.identity().scope,
                &backend.identity().user,
                "thread",
                &request_id,
            )?
            .ok_or("This session command is not in this account's journal.")?;
        if outbound.target != thread_id {
            return Err("This command belongs to another session.".into());
        }
        self.computer_answer(
            backend.as_ref(),
            backend
                .computer()
                .ok_or("Computer transport unavailable.")?
                .get_command(thread_id, request_id),
        )
        .await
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

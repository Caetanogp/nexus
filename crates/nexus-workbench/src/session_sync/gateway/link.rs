//! What the device link asks of this backend (LINK.md): who this computer is, its signatures, and whether a phone is
//! one of the person's verified holders, from the cached directory.

use super::*;
use crate::session_sync::LinkAccess;

impl GatewayBackend {
    pub(super) fn access(&self) -> Option<LinkAccess> {
        let token = self.client.options().api_key.clone()?;
        if self.computer_scope.tenant_id.is_empty() {
            return None;
        }
        Some(LinkAccess {
            gateway: self.computer_scope.gateway.clone(),
            tenant_id: self.computer_scope.tenant_id.clone(),
            person_id: self.computer_scope.person_id.clone(),
            token,
            client: self
                .client
                .options()
                .client
                .clone()
                .unwrap_or_else(|| "nexus-link".to_string()),
        })
    }

    /// Signs the link's kinds of message: `auth` bytes over a handshake hash, the Gateway proof text, and the session
    /// server's proof text (`nexus_link::auth::session_server_proof`).
    pub(super) fn sign_link(&self, message: &[u8]) -> Option<[u8; 64]> {
        if message.starts_with(b"nexus-link-auth-v1\n") {
            return self.device.sign_link_auth(message);
        }
        let text = std::str::from_utf8(message).ok()?;
        (text.starts_with("nexus-link-gateway-v1\n")
            || text.starts_with("nexus-session-server-v1\n")
            || text.starts_with("nexus-computer-same-machine-v1\n"))
        .then(|| self.device.sign(text))
    }

    /// As `computer_id`'s runner device, vouches for `device_id` on the same machine:
    /// `PUT /v1/computers/{computerId}/machine-devices/{deviceId}` with the person's token. A second PUT replaces the row.
    pub(super) async fn vouch_machine(
        &self,
        computer_id: &str,
        device_id: &str,
        proof: &crate::session_sync::MachineProof,
    ) -> std::result::Result<(), String> {
        let body = serde_json::to_vec(proof).map_err(|error| error.to_string())?;
        let answer = self
            .client
            .exchange(
                nexus_client::Method::PUT,
                &machine_device_path(computer_id, device_id),
                &[],
                Some(bytes::Bytes::from(body)),
            )
            .await
            .map_err(|error| error.to_string())?;
        match answer.status {
            200..=299 => Ok(()),
            status => Err(nexus_link::dial::error_code(&answer.body).unwrap_or_else(|| format!("http_{status}"))),
        }
    }

    /// Records the person's answer to "Enable Remote control on this computer?" with Gateway:
    /// `PUT /v1/computers/consent` for a yes, `DELETE` for a no. Both are idempotent. The device proves itself with
    /// the session server's proof for the role `consent`, with no computer id.
    pub(super) async fn record_consent(&self, accept: bool) -> std::result::Result<(), String> {
        let (method, body) = if accept {
            (nexus_client::Method::PUT, Some(bytes::Bytes::from_static(b"{}")))
        } else {
            (nexus_client::Method::DELETE, None)
        };
        let answer = self.proved_exchange("consent", "", method, CONSENT_PATH, body).await?;
        match answer.status {
            200..=299 => Ok(()),
            status => Err(format!("Gateway answered {status} about the Remote control consent")),
        }
    }

    /// Gateway's record of this device's answer: `GET /v1/computers/consent`.
    pub(super) async fn consent_record(&self) -> std::result::Result<crate::session_sync::ConsentRecord, String> {
        let answer = self
            .proved_exchange("consent", "", nexus_client::Method::GET, CONSENT_PATH, None)
            .await?;
        if !(200..=299).contains(&answer.status) {
            return Err(format!(
                "Gateway answered {} about the Remote control consent",
                answer.status
            ));
        }
        serde_json::from_slice(&answer.body).map_err(|_| "Gateway's consent record did not read".to_string())
    }

    /// Deletes this computer's `session_id` from the session server, with the device's proof for the role `serve`.
    pub(super) async fn delete_served(&self, computer_id: &str, session_id: &str) -> std::result::Result<(), String> {
        let path = format!("/v1/computers/{computer_id}/sessions/{session_id}");
        let answer = self
            .proved_exchange("serve", computer_id, nexus_client::Method::DELETE, &path, None)
            .await?;
        if served_copy_gone(answer.status, &answer.body) {
            return Ok(());
        }
        Err(format!(
            "Gateway answered {} to a session server deletion",
            answer.status
        ))
    }

    /// One call to `path` with the device's session server proof for `role` and `computer_id` (empty for none).
    async fn proved_exchange(
        &self,
        role: &str,
        computer_id: &str,
        method: nexus_client::Method,
        path: &str,
        body: Option<bytes::Bytes>,
    ) -> std::result::Result<nexus_client::Exchange, String> {
        let access = self.access().ok_or("signed out")?;
        let device = self.me_cached().await?;
        let issued_at = nexus_link::auth::rfc3339(Backend::control_now(self));
        let origin = nexus_link::auth::origin(&access.gateway);
        let proof = nexus_link::auth::session_server_proof(role, &origin, computer_id, &device, &issued_at);
        let signature = self.sign_link(proof.as_bytes()).ok_or("this device cannot sign")?;
        let headers = proved_headers(device, issued_at, &signature);
        self.client
            .exchange(method, path, &headers, body)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Where Gateway keeps whether this device agreed to Remote control.
const CONSENT_PATH: &str = "/v1/computers/consent";

/// Where Gateway keeps that `device_id` is on the same machine as `computer_id`'s runner device.
fn machine_device_path(computer_id: &str, device_id: &str) -> String {
    format!("/v1/computers/{computer_id}/machine-devices/{device_id}")
}

/// The device's proof and the `serve` contract ([`nexus_link::serve::CONTRACT_HEADER`]) for one proved call. Without
/// the contract, Gateway answers as for an end-to-end organization.
fn proved_headers(device: String, issued_at: String, signature: &[u8; 64]) -> [(String, String); 4] {
    let (contract, version) = nexus_link::serve::CONTRACT_HEADER;
    [
        ("x-nexus-device-id".to_string(), device),
        ("x-nexus-link-issued-at".to_string(), issued_at),
        ("x-nexus-link-proof".to_string(), nexus_link::auth::b64(signature)),
        (contract.to_string(), version.to_string()),
    ]
}

/// Whether Gateway's answer to a session server deletion means the copy is gone. A 404: the server holds no such
/// session. A 403 `remote_control_not_enabled` or a 409 `end_to_end_org`: Gateway deleted this device's sessions
/// when the person withdrew, or when the organization turned on end-to-end encrypted sessions.
fn served_copy_gone(status: u16, body: &[u8]) -> bool {
    let code = || nexus_link::dial::error_code(body);
    match status {
        200..=299 | 404 => true,
        403 => code().as_deref() == Some(nexus_link::serve::NOT_ENABLED),
        409 => code().as_deref() == Some(nexus_link::serve::END_TO_END_ORG),
        _ => false,
    }
}

impl GatewayBackend {
    /// The phone's signing key when the directory names it a holder other than this device. A device the cached
    /// directory does not know, dialing from `source`, reads it again (`cache::Cache::may_refresh`); a known phone's
    /// recheck (`source` None) never does.
    pub(super) async fn phone_key(&self, device: &str, source: Option<&str>) -> Option<[u8; 32]> {
        let find = |trusted: &Trusted| {
            trusted
                .holders
                .iter()
                .find(|holder| holder.id == device && holder.id != trusted.me.id)
                .and_then(|holder| holder.keys.signing)
        };
        let trusted = self.directory_cached().await.ok()?;
        if let Some(key) = find(&trusted) {
            return Some(key);
        }
        let again = self.directory_again(source?).await?.ok()?;
        find(&again)
    }
}

#[cfg(test)]
mod tests {
    use super::served_copy_gone;

    #[test]
    fn a_deletion_gateway_already_did_counts_as_done() {
        let withdrawn = br#"{"error":{"code":"remote_control_not_enabled"}}"#;
        let end_to_end = br#"{"error":{"code":"end_to_end_org"}}"#;
        assert!(served_copy_gone(403, withdrawn));
        assert!(served_copy_gone(409, end_to_end));
        assert!(
            !served_copy_gone(403, br#"{"error":{"code":"forbidden"}}"#),
            "another refusal"
        );
        assert!(
            !served_copy_gone(503, end_to_end),
            "Gateway did not answer the deletion"
        );
    }
}

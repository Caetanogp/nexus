//! Adapter boundary for the session-sync runner. These types do not define the Gateway HTTP schema.

use crate::Result;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// A verified person in one Gateway and organization. `scope` is the workbench's Gateway/organization scope.
/// Never derive `user` from a token hash, display name, or an unverified request field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub scope: String,
    pub user: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentPolicy {
    NeverLeaves,
    UserOnly,
    UserAndOrgAdmins,
}

/// The errors the engine acts on. A `Backend` returns exactly this text; any other error counts as unavailable.
/// Gateway refused new events sealed with an older key (409 `key_version_behind`) and stored none of them. The engine
/// confirms the head, drops the refused ciphertext, and seals those events again with the key `key` returns next.
pub const KEY_ROTATED: &str = "session sync: the thread's content key rotated";
/// One person's synced threads in the organization hold Gateway's limit (413 `session_store_full`).
pub const STORE_FULL: &str = "session sync: synced sessions are full in this organization; delete some";
/// An older Gateway rejected the ACP agent id before accepting events.
pub(super) const ACP_AGENT_UNSUPPORTED: &str = "session sync: Gateway does not support this ACP agent";

/// Gateway no longer has the thread (410 `thread_deleted`, 404 `thread_not_found`). Its phone control ends.
pub const THREAD_GONE: &str = "session sync: Gateway no longer has the thread";

/// How Gateway vouches for the person's devices: `GET /v1/devices`'s `trust`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeviceTrust {
    /// Each device is trusted through a chain of signed approvals, and the person confirms its approver by its code.
    /// An absent or unknown `trust` reads as this.
    #[default]
    Approvals,
    /// Gateway vouches for every device the person signed in on: a device it lists as trusted is trusted.
    Gateway,
}

impl DeviceTrust {
    /// The trust in a `GET /v1/devices` answer. Only `"gateway"` reads as [`DeviceTrust::Gateway`].
    pub fn of(answer: &serde_json::Value) -> DeviceTrust {
        match answer.get("trust").and_then(serde_json::Value::as_str) {
            Some("gateway") => DeviceTrust::Gateway,
            _ => DeviceTrust::Approvals,
        }
    }
}

/// Returned from a fresh policy read. Unknown policy or failed reads must return an error, never a default.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub content: ContentPolicy,
}

/// Immutable credentials and a trusted crypto provider for exactly `identity()`. Every request must use that
/// account's credential, even if the host switches accounts during an await. Errors must contain no content.
/// Implement this with the final transport and the reviewed crypto, once their contracts land.
pub trait Backend: Send + Sync {
    fn identity(&self) -> &Identity;
    fn computer(&self) -> Option<&dyn crate::computer::Transport> {
        None
    }
    /// The managed local-cache switch, read locally. False forbids all sync calls, including deletion and retries.
    fn allow_local_cache(&self) -> bool;
    fn policy(&self) -> BoxFuture<'_, Result<Policy>>;
    /// Highest contiguous zero-based event number committed by Gateway. None means an empty remote log.
    fn head(&self, thread: &str) -> BoxFuture<'_, Result<Option<u64>>>;
    /// Refresh the signed holder directory and verify approval chains and pinned organization keys before returning.
    /// Remember revocations durably; rotate before sealing new events after a revoke. Refresh at every call here,
    /// including when a closed thread resumes. Publish locked keys durably before returning this key.
    fn key(
        &self,
        thread: &str,
        previous_epoch: Option<u64>,
        policy: ContentPolicy,
    ) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>>;
    /// Atomically append or confirm an identical retried prefix. Never count these usage observations as new bills.
    fn append(&self, batch: Batch) -> BoxFuture<'_, Result<u64>>;
    /// Idempotently remove the remote thread and its locked keys (crypto-shredding).
    fn delete(&self, thread: &str) -> BoxFuture<'_, Result<()>>;
    /// Whether each of the person's synced threads that Gateway lists is archived, by synced id. None when Gateway does
    /// not say, as one from before archives: the engine then leaves every archive alone. A thread it does not list is
    /// left alone too.
    fn archives(&self) -> BoxFuture<'_, Result<Option<HashMap<String, bool>>>> {
        Box::pin(async { Ok(None) })
    }
    /// Archive a synced thread for every device, or bring it back. Called only after [`Backend::archives`] answered.
    fn set_archived(&self, _thread: &str, _archived: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err(NO_ARCHIVES.to_string()) })
    }
    /// Keep a synced thread from the person's teammates. Gateway takes it before the first event once this person's
    /// keys for the thread are stored, and then makes the thread private. A backend that cannot refuses, so a thread
    /// that must stay private is never uploaded.
    fn set_private(&self, _thread: &str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err("session sync: this backend cannot keep a thread private".to_string()) })
    }
    /// Whether the person deleted this synced thread elsewhere: true only when Gateway keeps its deletion (410
    /// `thread_deleted`). A thread Gateway never had (404) is not deleted: its first upload may not have landed yet.
    fn deleted(&self, _thread: &str) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(false) })
    }
    /// The trust Gateway's device list named at its last read. [`DeviceTrust::Approvals`] until a read says otherwise.
    fn device_trust(&self) -> DeviceTrust {
        DeviceTrust::Approvals
    }
    /// How many times a directory read found a trusted device this backend had not seen, its first read included. 0
    /// before any read. When it changes, the engine gives that device every synced thread's keys at once
    /// ([`Backend::lacking_copies`]), not a few idle threads at a time.
    fn holders_gained(&self) -> u64 {
        0
    }
    /// Of `threads` (synced ids), the ones whose stored keys a trusted device lacks, by this computer's own records of
    /// whom it gave each epoch to. Local: no network.
    fn lacking_copies(&self, _threads: &[String]) -> Vec<String> {
        Vec::new()
    }
    /// The person's devices other than this one whose signed commands this computer opens, as the last verified
    /// directory read named them. Empty before a read, and after one refused this device.
    fn controllers(&self) -> Vec<String> {
        Vec::new()
    }
    /// The name Gateway's device list gave one of [`Backend::controllers`] at the last verified directory read.
    fn device_name(&self, _device_id: &str) -> Option<String> {
        None
    }
    /// Advertise the computer's local opt-in. Legacy backends never receive remote commands.
    fn supports_control(&self) -> bool {
        false
    }
    /// This computer's lease for `thread`: Gateway lists a command queued for it, and lets this computer claim it, only
    /// while the lease is on. The device link's drain publishes it before it reads the inbox.
    fn control_lease(&self, _thread: &str, _enabled: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    /// An ended run's last lease: disabled, and it lapses about a second later by Gateway's clock, so the phone reads
    /// the session offline at once. A backend without its own publishes a disabled lease.
    fn control_lease_end<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, Result<()>> {
        self.control_lease(thread, false)
    }
    /// Decrypt only commands signed by the same person's freshly verified trusted devices.
    fn control_commands(&self) -> BoxFuture<'_, Result<Vec<super::control::Command>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// One thread's commands, as [`Backend::control_commands`] checks them. A CLI run reads only its own thread, so
    /// other threads' commands cannot fill its read. By default, the device inbox, kept to `thread`.
    fn control_thread_commands(&self, thread: &str) -> BoxFuture<'_, Result<Vec<super::control::Command>>> {
        let thread = thread.to_string();
        Box::pin(async move {
            let mut commands = self.control_commands().await?;
            commands.retain(|command| command.thread_id == thread);
            Ok(commands)
        })
    }
    /// The inbox with the commands this computer refuses: addressed to it, but from an untrusted sender, badly
    /// signed, unreadable, expired or invalid. The loop claims each one and rejects it. A backend that refuses nothing
    /// returns only [`Backend::control_commands`].
    fn control_inbox(&self) -> BoxFuture<'_, Result<super::control::Inbox>> {
        Box::pin(async {
            Ok(super::control::Inbox {
                commands: self.control_commands().await?,
                refused: Vec::new(),
            })
        })
    }
    /// One thread's inbox, with the commands refused there, as [`Backend::control_inbox`] reads the device's. A
    /// backend that refuses nothing returns only [`Backend::control_thread_commands`].
    fn control_thread_inbox(&self, thread: &str) -> BoxFuture<'_, Result<super::control::Inbox>> {
        let thread = thread.to_string();
        Box::pin(async move {
            Ok(super::control::Inbox {
                commands: self.control_thread_commands(&thread).await?,
                refused: Vec::new(),
            })
        })
    }
    /// Gateway's clock now, in Unix milliseconds, as far as this backend knows it: command expiry is judged by it.
    /// This computer's clock when Gateway has not said.
    fn control_now(&self) -> i64 {
        crate::now_ms()
    }
    /// Gateway's clock minus this computer's, as last measured. None before a measurement, or from an older Gateway.
    fn control_skew(&self) -> Option<i64> {
        None
    }
    /// Why Remote control cannot work now, as the last read of the device directory found it.
    fn control_hindrance(&self) -> Option<super::control::Hindrance> {
        None
    }
    fn control_claim(&self, _thread: &str, _id: &str) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn control_finish(&self, _thread: &str, _id: &str, _completed: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    /// The live stream: follow the person's live events, and notify `wakes.sessions` when a local session has an input
    /// for this computer, and once when the stream opens. Returns when the stream ends, and an error when it cannot
    /// open. A backend without one never wakes the local-children pass: its poll goes on.
    fn control_watch(&self, _wakes: Wakes) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err(NO_CONTROL_WATCH.to_string()) })
    }
    /// The device link (LINK.md): who this computer is to Gateway's link routes and to a phone. None, the default: no
    /// link. No network.
    fn link_access(&self) -> Option<LinkAccess> {
        None
    }
    /// This device's Ed25519 signature for the link: `auth` bytes over a handshake hash, or a Gateway proof text.
    fn link_sign(&self, _message: &[u8]) -> Option<[u8; 64]> {
        None
    }
    /// Records the person's answer to "Enable Remote control on this computer?" with Gateway (`PUT` or `DELETE
    /// /v1/computers/consent`), idempotently. Gateway's answer never changes the answer kept here.
    fn remote_control_consent(&self, _accept: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err("this backend has no session server".to_string()) })
    }
    /// Deletes this computer's session `session_id` from the session server (`DELETE
    /// /v1/computers/{computerId}/sessions/{sessionId}`). A session the server does not hold counts as deleted.
    fn delete_served_session<'a>(&'a self, _computer_id: &'a str, _session_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err("this backend has no session server".to_string()) })
    }
    /// Gateway's record of this device's answer (`GET /v1/computers/consent`).
    fn remote_control_record(&self) -> BoxFuture<'_, Result<ConsentRecord>> {
        Box::pin(async { Err("this backend has no session server".to_string()) })
    }
    /// As computer `computer_id`'s runner device, vouches that `device_id` is on the same machine (`PUT
    /// /v1/computers/{computerId}/machine-devices/{deviceId}`). The error is Gateway's error code, or `http_<status>`
    /// when it gave none.
    fn vouch_machine_device<'a>(
        &'a self,
        _computer_id: &'a str,
        _device_id: &'a str,
        _proof: &'a MachineProof,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async { Err("device link: this backend has no link".to_string()) })
    }
    /// This device's id, from the cached directory.
    fn link_device(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async { Err("device link: this backend has no link".to_string()) })
    }
    /// A phone's Ed25519 signing key when it is one of the person's verified holders, from the cached directory. A device
    /// the cache does not know refreshes the directory once, at most every so often per `source` (the address or relay
    /// stream it came from), so one peer cannot spend the refreshes another needs. None for a known phone's recheck.
    fn link_phone<'a>(&'a self, _device: &'a str, _source: Option<&'a str>) -> BoxFuture<'a, Option<[u8; 32]>> {
        Box::pin(async { None })
    }
    /// Says whether a phone is linked now. The directory is then read again at least once a minute, so a phone revoked
    /// elsewhere is dropped within a minute.
    fn link_peers(&self, _linked: bool) {}
    /// Whether the organization lets its people open sessions in a browser: `webSessionViewer` of `GET
    /// /v1/orgs/settings`, on unless it says false. An error when the settings cannot be read: a browser is then refused.
    fn web_sessions(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(true) })
    }
    /// Forwarding's plan (README, Forwarding): the synced threads (ids) whose keys this device holds only as its copies
    /// in Gateway, and that a device it trusts lacks, the newest first. Empty while forwarding is off.
    fn forwardable(&self) -> BoxFuture<'_, Result<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// Seals the planned copies of `threads` for the trusted devices that lack them. Answers the threads to try again:
    /// a Gateway call failed for them.
    fn forward_keys<'a>(&'a self, _threads: &'a [String]) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    /// The copies of the approval of `device` (`POST /v1/devices/{id}/approve`'s `keys`): every version of `order`'s
    /// threads in this device's key store, in that order, then forwarded copies when forwarding is on, at most
    /// [`APPROVAL_KEYS`]. The rest goes through the backfill once the device is trusted.
    fn approval_keys<'a>(
        &'a self,
        _device: &'a ApprovalDevice,
        _order: &'a [String],
    ) -> BoxFuture<'a, Result<SealedApproval>> {
        Box::pin(async { Ok(SealedApproval::default()) })
    }
    /// The approval that carried `sent` stood: `device` holds those versions, and the next directory read counts as a
    /// trust change ([`Backend::holders_gained`]).
    fn approved(&self, _device: &str, _sent: &[(String, u64)]) {}
}

/// At most this many copies go in an approval: the most one `PUT /v1/threads/{threadId}/keys` takes.
pub const APPROVAL_KEYS: usize = 100;

/// A device being approved, with the keys the person checked by its code (base64url).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDevice {
    pub id: String,
    pub encryption_key: String,
    pub signing_key: String,
}

/// [`Backend::approval_keys`]: the copies, and the versions of this device's own threads among them.
#[derive(Debug, Clone, Default)]
pub struct SealedApproval {
    pub keys: Vec<serde_json::Value>,
    pub sent: Vec<(String, u64)>,
}

/// Gateway's record of this device's Remote control answer, for [`Backend::remote_control_record`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentRecord {
    /// When Gateway recorded a yes, in Unix ms. Never an answer here: only the person's answer here is.
    #[serde(default)]
    pub accepted_at: Option<i64>,
    /// The organization keeps end-to-end encrypted sessions: sealed sync only, and the question is not asked.
    #[serde(default)]
    pub end_to_end: bool,
    /// Every phone on the account reads the session server, so a served session's sealed copy may go. Absent reads
    /// as false.
    #[serde(default)]
    pub viewers_ready: bool,
}

/// Who this computer is on the device link, for [`Backend::link_access`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkAccess {
    /// Gateway's base URL, as the person's client uses it.
    pub gateway: String,
    pub tenant_id: String,
    pub person_id: String,
    /// The person's token, for the host connection's `Authorization`.
    pub token: String,
    /// `x-nexus-client`.
    pub client: String,
}

/// The body of `PUT /v1/computers/{computerId}/machine-devices/{deviceId}` ([`Backend::vouch_machine_device`]): the
/// computer's runner device and the other device each sign `nexus_link::auth::same_machine_proof`, in standard base64.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineProof {
    pub issued_at: String,
    pub runner_signature: String,
    pub device_signature: String,
}

/// What the live stream wakes ([`Backend::control_watch`]): the local-children pass.
#[derive(Clone, Default)]
pub struct Wakes {
    pub sessions: Arc<tokio::sync::Notify>,
}

/// [`Backend::control_watch`]'s answer from a backend that has no live stream.
pub const NO_CONTROL_WATCH: &str = "phone control: this backend has no live command stream";

/// [`Backend::set_archived`]'s answer from a backend that keeps no archive.
pub const NO_ARCHIVES: &str = "session sync: this backend keeps no archive";

/// An opaque key owned by the shared crypto core. Never expose secret bytes, Debug, or serialization here.
pub trait ContentKey: Send + Sync {
    fn epoch(&self) -> u64;
    /// AES-256-GCM, with a fresh random nonce. Bind thread UUID, epoch and zero-based sequence through
    /// length-prefixed associated data. Implementations must reject an exhausted key instead of reusing a nonce.
    fn seal(&self, thread: &str, seq: u64, plaintext: &[u8]) -> Result<Vec<u8>>;
}

/// These are runner/adapter types, not a proposed HTTP schema. Identity comes from the immutable credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub thread: String,
    pub policy: ContentPolicy,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub seq: u64,
    pub at: i64,
    pub agent: crate::event::SessionAgent,
    pub usage: Option<Usage>,
    pub status: Option<Status>,
    pub epoch: Option<u64>,
    /// Base64 of the crypto core's versioned sealed bytes. None under NeverLeaves.
    pub sealed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Running,
    Completed,
    Interrupted,
    Error,
}

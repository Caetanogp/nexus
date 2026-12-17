//! The production `Backend`: Gateway's session store and key directory through `nexus-client`, and the
//! crypto core's keys (`nexus_client::e2e`). One value holds one immutable credential and one device key, so every
//! call is the same person's. Every error is one of this file's fixed texts: none carries content, a key or a path.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use futures::future::BoxFuture;
use nexus_client::e2e::{self, DeviceKey};
use nexus_client::{Client, Error as ClientError};
use serde_json::{Value, json};

use super::keystore::{self, Audience, KeyStore, Recipient, StoredKey};
use super::org_key;
use super::trust::{self, Holder, Keys, Listed, Trusted};
use super::{
    Backend, Batch, ContentKey, ContentPolicy, DeviceTrust, Event, Identity, KEY_ROTATED, Policy, STORE_FULL,
    THREAD_GONE, Wakes,
};
use crate::Result;

mod approval;
#[cfg(test)]
mod approval_tests;
mod cache;
mod computer;
mod control;
mod forward;
#[cfg(test)]
mod forward_tests;
#[cfg(test)]
mod holder_notice_tests;
#[cfg(test)]
mod inbox_tests;
mod link;
#[cfg(test)]
mod load_tests;
mod org;
mod team;
mod team_policy;
#[cfg(test)]
mod trust_mode_tests;

pub(crate) const UNREACHABLE: &str = "session sync: Nexus Gateway is unreachable";
pub(crate) const NOT_A_PERSON: &str = "session sync: the credential is not a person's";
const POLICY_UNKNOWN: &str = "session sync: the organization's content policy is unknown";
const NO_CONTENT_KEY: &str = "session sync: this policy takes no content key";
const INVALID_ANSWER: &str = "session sync: Gateway's answer is not in the expected form";
const INVALID_EVENT: &str = "session sync: an event is not in the form Gateway takes";
const INVALID_THREAD: &str = "session sync: a thread id is not a UUID";
const CRYPTO: &str = "session sync: a content key could not be locked, opened or used";
/// Gateway takes at most this many copies in one `PUT /v1/threads/{threadId}/keys`.
const MAX_COPIES: usize = 100;

pub struct GatewayBackend {
    client: Client,
    identity: Identity,
    computer_scope: crate::computer::Scope,
    allow_local_cache: bool,
    device: Arc<DeviceKey>,
    me: Keys,
    keys: Arc<KeyStore>,
    /// The key directory's memory belongs to the person on this Gateway, whatever the organization.
    owner: String,
    /// One key preparation at a time, so two threads never race the directory's memory.
    preparing: tokio::sync::Mutex<()>,
    /// One read of the directory from Gateway at a time: callers that ask while it is out take its answer
    /// ([`GatewayBackend::directory`]).
    reading_directory: tokio::sync::Mutex<()>,
    /// The administrator file is local; team operations read it again so an opt-out takes effect.
    team_policy_path: std::path::PathBuf,
    members: team::Members,
    /// When this device last handed the team key over.
    handed_over: tokio::sync::Mutex<Option<std::time::Instant>>,
    /// Whether this computer follows Gateway's own trust (`DeviceTrust::Gateway`) since the device list's last read.
    gateway_trust: AtomicBool,
    /// This device's id, and when the directory last verified it ([`GatewayBackend::me`]).
    verified_me: std::sync::Mutex<Option<(std::time::Instant, String)>>,
    /// Gateway's clock, from its control answers (`control::Clock`).
    clock: control::Clock,
    /// Why the last directory read refused this device, for the Devices page. None after one verifies.
    hindrance: std::sync::Mutex<Option<super::control::Hindrance>>,
    /// The trusted devices the last verified directory named.
    holders: std::sync::Mutex<Holders>,
    /// `GET /v1/devices` and `GET /v1/orgs/settings`, as last read: no pass reads them again (LINK.md, What stays on
    /// Gateway).
    cache: cache::Cache,
    /// The forwarding [`Backend::forwardable`] planned last.
    forwarding: std::sync::Mutex<Option<forward::Plan>>,
    /// Whether this device forwards other devices' keys ([`super::forwarding_by_env`]).
    forwards: bool,
    /// Tests of Gateway's protocol stand for a person who allows every device at once (`allowing_every_holder`).
    #[cfg(test)]
    allow_every_holder: bool,
    /// Whether a new device waits for the person's answer before it gets key copies from this computer. Off unless
    /// `NEXUS_ASK_BEFORE_SHARING_KEYS` is `1` or `true`: until then every trusted device gets copies, as before.
    ask_new_devices: bool,
}

/// Whether the rollout setting `NEXUS_ASK_BEFORE_SHARING_KEYS` is on. Off by default.
fn ask_before_sharing(var: &dyn Fn(&str) -> Option<String>) -> bool {
    matches!(
        var("NEXUS_ASK_BEFORE_SHARING_KEYS").as_deref().map(str::trim),
        Some("1") | Some("true")
    )
}

/// The trusted devices a verified directory named.
#[derive(Default)]
struct Holders {
    /// How many times a read found one not named before ([`Backend::holders_gained`]).
    gained: u64,
    /// A trust change made here (an approval, a confirmed approver): the next verified read counts as gained too.
    changed: bool,
    /// The ones that may get key copies from this computer: this device and those the person allowed here.
    ids: BTreeSet<String>,
    /// The ones other than this device that may send it commands ([`Backend::controllers`]).
    controllers: Vec<String>,
    /// Their names in Gateway's device list ([`Backend::device_name`]).
    names: std::collections::HashMap<String, String>,
}

/// How long a verified directory names this device for a call that names only this device.
const ME_FRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// How long one read of the directory from Gateway serves every check that verifies it: each read of the mailbox, each
/// key preparation, each presence. Each check still verifies it. A revocation made on another device takes effect
/// within it. Without it, every upload batch and every command pass read the whole device list again.
pub(crate) const DIRECTORY_FRESH: std::time::Duration = std::time::Duration::from_secs(5);

/// A content key from the crypto core. Its seal count starts at zero each time it is opened (`e2e::ContentKey`).
struct SealingKey(e2e::ContentKey);

impl ContentKey for SealingKey {
    fn epoch(&self) -> u64 {
        self.0.epoch()
    }
    fn seal(&self, thread: &str, seq: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
        self.0
            .seal_event(thread, seq, plaintext)
            .map_err(|_| CRYPTO.to_string())
    }
}

/// Gateway's error as one of the texts the engine reads, or a content-free one. A Gateway error code is a fixed slug.
pub(crate) fn refusal(error: &ClientError) -> String {
    match error {
        ClientError::Core(core) => match (core.status, core.code.as_deref()) {
            (409, Some("key_version_behind")) => KEY_ROTATED.to_string(),
            (413, Some("session_store_full")) => STORE_FULL.to_string(),
            (status, code) => {
                let code = code
                    .filter(|code| code.len() <= 64 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
                    .map(|code| format!(" {code}"))
                    .unwrap_or_default();
                format!("session sync: Gateway refused the call ({status}{code})")
            }
        },
        ClientError::Transport(_) => UNREACHABLE.to_string(),
    }
}

/// Older Gateways cannot deserialize these agent ids. Only this definite refusal pauses uploads.
fn rejects_acp_agent(error: &ClientError, agent: crate::event::SessionAgent) -> bool {
    let ClientError::Core(core) = error else {
        return false;
    };
    core.status == 400
        && matches!(
            agent.coding(),
            Some(nexus_agents::Agent::Antigravity | nexus_agents::Agent::Grok | nexus_agents::Agent::Opencode)
        )
        && core
            .message
            .strip_prefix("the request body is not valid:")
            .is_some_and(|message| message.contains(&format!("unknown variant `{}`", agent.as_str())))
}

/// Why a directory read refused this device, for the Devices page. `listed_here`: Gateway lists this device's key.
fn hindrance(error: &str, listed_here: bool) -> super::control::Hindrance {
    use super::control::Hindrance;
    match error {
        _ if !listed_here => Hindrance::NotRegistered,
        trust::APPROVER_UNCONFIRMED => Hindrance::ApproverUnconfirmed,
        _ => Hindrance::NotTrusted,
    }
}

/// Gateway's name for each listed holder, for the notice before its first key copy: the device's name, or its kind
/// for a recovery key with none. Only a label: the notice's code comes from the holder's keys.
fn listed_names(answer: &Value) -> std::collections::HashMap<String, String> {
    let listed = answer.get("devices").and_then(Value::as_array).into_iter().flatten();
    listed
        .filter_map(|device| {
            let id = device.get("id").and_then(Value::as_str)?;
            let text = |field: &str| {
                device
                    .get(field)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
            };
            let name = text("name").map(str::to_string).or_else(|| {
                text("kind")
                    .filter(|kind| *kind != "device")
                    .map(|kind| kind.replace('_', " "))
            })?;
            Some((id.to_string(), name))
        })
        .collect()
}

/// `trusted` with only the holders admitted here: this device and each one the person allowed on this computer
/// ([`GatewayBackend::admit`]). Every route by which another device reaches this computer reads it: its commands, its
/// computer requests and their replies, the device link, and forwarded keys. A device that waits for the person's
/// answer, or that they refused here, is then an unknown sender, so it neither controls this computer nor gets content
/// from it. With the rollout setting off, every holder is admitted and nothing changes.
fn only_admitted(mut trusted: Trusted, admitted: &BTreeSet<String>) -> Trusted {
    trusted.holders.retain(|holder| admitted.contains(&holder.id));
    trusted
}

fn not_found(error: &ClientError) -> bool {
    matches!(error, ClientError::Core(core) if core.status == 404)
}

/// Gateway keeps the thread's deletion (410 `thread_deleted`): the person deleted it on another device.
fn deleted_there(error: &ClientError) -> bool {
    matches!(error, ClientError::Core(core) if core.status == 410 && core.code.as_deref() == Some("thread_deleted"))
}

/// `sessionContent` of `GET /v1/orgs/settings`. Absent or unknown is an error, never a default.
pub(crate) fn content_policy(settings: &Value) -> std::result::Result<ContentPolicy, &'static str> {
    match settings.get("sessionContent").and_then(Value::as_str) {
        Some("never") => Ok(ContentPolicy::NeverLeaves),
        Some("user") => Ok(ContentPolicy::UserOnly),
        Some("user_and_org") => Ok(ContentPolicy::UserAndOrgAdmins),
        _ => Err(POLICY_UNKNOWN),
    }
}

/// A thread id as it goes in a path: the engine's lowercase UUID, nothing else.
fn thread_path(thread: &str) -> std::result::Result<&str, &'static str> {
    match uuid::Uuid::try_parse(thread) {
        Ok(uuid) if uuid.hyphenated().to_string() == thread => Ok(thread),
        _ => Err(INVALID_THREAD),
    }
}

/// One contract event as Gateway's `SyncedEvent`: the epoch as `keyVersion` (epoch + 1), the sealed bytes from the
/// engine's standard base64 to base64url without padding.
pub(crate) fn wire_event(event: &Event) -> std::result::Result<Value, &'static str> {
    let (key_version, sealed) = match (event.epoch, event.sealed.as_deref()) {
        (Some(epoch), Some(sealed)) => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(sealed)
                .map_err(|_| INVALID_EVENT)?;
            if bytes.is_empty() {
                return Err(INVALID_EVENT);
            }
            (
                Some(e2e::key_version(epoch).map_err(|_| INVALID_EVENT)?),
                Some(e2e::b64u(&bytes)),
            )
        }
        (None, None) => (None, None),
        _ => return Err(INVALID_EVENT),
    };
    let tokens = |count: u64| i64::try_from(count).map_err(|_| INVALID_EVENT);
    let usage = event
        .usage
        .as_ref()
        .map(|usage| {
            Ok::<_, &'static str>(json!({
                "model": usage.model,
                "inputTokens": tokens(usage.input_tokens)?,
                "outputTokens": tokens(usage.output_tokens)?,
                "cacheReadTokens": tokens(usage.cache_read_tokens)?,
                "cacheWriteTokens": tokens(usage.cache_write_tokens)?,
                "costUsd": usage.cost_usd,
            }))
        })
        .transpose()?;
    Ok(json!({
        "seq": tokens(event.seq)?,
        "at": event.at,
        "agent": event.agent.as_str(),
        "usage": usage,
        "status": event.status,
        "keyVersion": key_version,
        "sealed": sealed,
    }))
}

/// Threads in one `GET /v1/threads` page: Gateway's most.
const THREAD_PAGE: usize = 200;
/// Pages one archive comparison reads at most. Threads past them are left alone.
const MAX_THREAD_PAGES: usize = 10;

/// One `GET /v1/threads` page: each thread's id and whether it is archived, and the next page's `before`. None when a
/// thread does not say whether it is archived, as from a Gateway before archives.
type ArchivePage = (Vec<(String, bool)>, Option<String>);
fn archive_page(page: &Value) -> std::result::Result<Option<ArchivePage>, &'static str> {
    let threads = page.get("threads").and_then(Value::as_array).ok_or(INVALID_ANSWER)?;
    let mut read = Vec::with_capacity(threads.len());
    for thread in threads {
        let id = thread.get("threadId").and_then(Value::as_str).ok_or(INVALID_ANSWER)?;
        let Some(archived) = thread.get("archived").and_then(Value::as_bool) else {
            return Ok(None);
        };
        read.push((id.to_string(), archived));
    }
    let next = match page.get("nextBefore") {
        None | Some(Value::Null) => None,
        Some(next) => Some(
            next.as_str()
                .ok_or(INVALID_ANSWER)
                .and_then(|next| thread_path(next))?
                .to_string(),
        ),
    };
    Ok(Some((read, next)))
}

/// One of this device's copies of `thread`'s key as Gateway answers it: its epoch, its locked bytes, and whether a
/// device in `trusted` signed it.
pub(super) fn read_copy(
    copy: &Value,
    thread: &str,
    trusted: &Trusted,
) -> std::result::Result<(u64, Vec<u8>, bool), &'static str> {
    let text = |name: &str| copy.get(name).and_then(Value::as_str).ok_or(INVALID_ANSWER);
    let epoch = copy
        .get("keyVersion")
        .and_then(Value::as_i64)
        .and_then(|version| i32::try_from(version).ok())
        .and_then(e2e::epoch_of)
        .ok_or(INVALID_ANSWER)?;
    if text("deviceId")? != trusted.me.id {
        return Err(INVALID_ANSWER);
    }
    let decode = |name: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text(name)?)
            .map_err(|_| INVALID_ANSWER)
    };
    let (locked, signature) = (decode("lockedKey")?, decode("signature")?);
    let sender = text("senderDeviceId")?;
    let signed = trusted
        .holders
        .iter()
        .find(|holder| holder.id == sender)
        .is_some_and(|holder| {
            e2e::thread_key_message(thread, epoch, &trusted.me.id, &locked).is_ok_and(|message| {
                holder
                    .keys
                    .signing
                    .is_some_and(|signing| e2e::verify(&signing, &message, &signature))
            })
        });
    Ok((epoch, locked, signed))
}

/// Gateway's `lastSeq`: the highest stored event number, or none for an empty thread.
fn last_seq(answer: &Value) -> std::result::Result<Option<u64>, &'static str> {
    match answer.get("lastSeq") {
        None | Some(Value::Null) => Ok(None),
        Some(seq) => seq.as_u64().map(Some).ok_or(INVALID_ANSWER),
    }
}

impl GatewayBackend {
    #[cfg(test)]
    pub(super) fn with_team_policy_file(mut self, path: std::path::PathBuf) -> Self {
        self.team_policy_path = path;
        self
    }

    #[cfg(test)]
    pub(super) fn set_forwarding(&mut self, on: bool) {
        self.forwards = on;
    }

    /// For tests of the person's answers: this computer asks before a new device gets key copies.
    #[cfg(test)]
    pub(super) fn asking_new_devices(mut self) -> Self {
        self.ask_new_devices = true;
        self
    }

    /// For tests of Gateway's protocol: each device that waits for the person's answer is allowed at once.
    #[cfg(test)]
    pub(super) fn allowing_every_holder(mut self) -> Self {
        self.allow_every_holder = true;
        self
    }

    /// The holders that may get copies, after the person's answers. Under approvals each holder's approval is the
    /// person's answer ([`KeyStore::admit`]). Tests that stand for a person who allows every device answer each waiting
    /// one first.
    fn admit(
        &self,
        trusted: &Trusted,
        answer: &Value,
        trust: DeviceTrust,
    ) -> std::result::Result<BTreeSet<String>, String> {
        if !self.ask_new_devices {
            return Ok(std::iter::once(trusted.me.id.clone())
                .chain(trusted.holders.iter().map(|holder| holder.id.clone()))
                .collect());
        }
        let names = listed_names(answer);
        let admitted = self
            .keys
            .admit(&self.owner, &trusted.me.id, &trusted.holders, &names, trust)?;
        #[cfg(test)]
        if self.allow_every_holder {
            for holder in trusted.holders.iter().filter(|holder| !admitted.contains(&holder.id)) {
                self.keys
                    .answer_holder(&self.owner, holder, super::keystore::Choice::Accepted)?;
            }
            return Ok(self
                .keys
                .admit(&self.owner, &trusted.me.id, &trusted.holders, &names, trust)?);
        }
        Ok(admitted)
    }

    /// Reads who the credential is (`GET /v1/auth/whoami`): only a person's own credential syncs. `client` must hold
    /// the credential and never change; `scope` is the workbench's scope for that credential's organization.
    pub async fn connect(
        client: Client,
        scope: String,
        device: DeviceKey,
        keys: Arc<KeyStore>,
        allow_local_cache: bool,
    ) -> Result<GatewayBackend> {
        let whoami = client.get("/v1/auth/whoami").await.map_err(|error| refusal(&error))?;
        let user = match (
            whoami.get("kind").and_then(Value::as_str),
            whoami.get("userId").and_then(Value::as_str),
        ) {
            (Some("person"), Some(user)) if !user.is_empty() => user.to_string(),
            _ => return Err(NOT_A_PERSON.to_string()),
        };
        let owner = super::approver::owner(client.base(), &user);
        let me = Keys {
            encryption: device.encryption_key(),
            signing: Some(device.signing_key()),
        };
        let backend = GatewayBackend {
            computer_scope: crate::computer::Scope {
                gateway: client.base().trim_end_matches('/').to_string(),
                tenant_id: whoami
                    .get("tenantId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                person_id: user.clone(),
            },
            client,
            identity: Identity { scope, user },
            allow_local_cache,
            device: Arc::new(device),
            me,
            keys,
            owner,
            preparing: tokio::sync::Mutex::new(()),
            reading_directory: tokio::sync::Mutex::new(()),
            team_policy_path: nexus_client::config::managed_config_path(&|name| std::env::var(name).ok()),
            members: tokio::sync::Mutex::new(None),
            handed_over: tokio::sync::Mutex::new(None),
            gateway_trust: AtomicBool::new(false),
            verified_me: std::sync::Mutex::new(None),
            clock: control::Clock::default(),
            hindrance: std::sync::Mutex::new(None),
            holders: std::sync::Mutex::new(Holders::default()),
            cache: cache::Cache::default(),
            forwarding: std::sync::Mutex::new(None),
            forwards: super::forwarding_by_env(),
            #[cfg(test)]
            allow_every_holder: false,
            ask_new_devices: ask_before_sharing(&|name| std::env::var(name).ok()),
        };
        // The device list's trust, read now so the Remote control default is right before the first sync. An
        // unanswered read leaves approvals, and the next read of the list sets it.
        if let Ok(answer) = backend.client.get("/v1/devices").await {
            backend.cache.keep_devices(&answer);
            backend.note_trust(&answer);
        }
        Ok(backend)
    }

    /// `GET /v1/devices` from Gateway now. The answer is kept for the device link's reads.
    async fn devices_now(&self) -> std::result::Result<Value, String> {
        let answer = self.client.get("/v1/devices").await.map_err(|error| refusal(&error))?;
        self.cache.keep_devices(&answer);
        Ok(answer)
    }

    /// `GET /v1/devices`, from the cache while it stands ([`cache::MAX_AGE`]). Only the device link and its host's
    /// bookkeeping read it: the mailbox, key preparation and presence read the directory within [`DIRECTORY_FRESH`].
    ///
    /// While Gateway cannot be reached, the last answer read stands up to [`cache::STALE_MAX`]: the direct path keeps
    /// working through a short outage, and then fails closed (LINK.md, section 3).
    pub(super) async fn devices_cached(&self) -> std::result::Result<Value, String> {
        if let Some(answer) = self.cache.devices() {
            return Ok(answer);
        }
        match self.devices_now().await {
            Err(error) if error == UNREACHABLE => self.cache.devices_within(cache::STALE_MAX).ok_or(error),
            read => read,
        }
    }

    /// `GET /v1/orgs/settings`, from the cache while it stands ([`cache::SETTINGS_MAX_AGE`]).
    pub(super) async fn org_settings(&self) -> std::result::Result<Value, String> {
        if let Some(answer) = self.cache.settings() {
            return Ok(answer);
        }
        let answer = self
            .client
            .get("/v1/orgs/settings")
            .await
            .map_err(|error| refusal(&error))?;
        self.cache.keep_settings(&answer);
        Ok(answer)
    }

    /// The directory read again from Gateway, when a device the link's cache does not know tries to link from `source`:
    /// only the holders admitted here ([`only_admitted`]). None when that source, or any, made it read a moment ago
    /// (`cache::UNKNOWN_EVERY`, `cache::UNKNOWN_ANY`).
    async fn directory_again(&self, source: &str) -> Option<std::result::Result<Trusted, String>> {
        if !self.cache.may_refresh(source) {
            return None;
        }
        Some(self.admitted_directory_now().await)
    }

    /// The directory from the cache while it stands: the device link and its host's bookkeeping only. Every mailbox
    /// read, key preparation and presence verifies a directory read within [`DIRECTORY_FRESH`]
    /// ([`GatewayBackend::directory`]).
    pub(super) async fn directory_cached(&self) -> std::result::Result<Trusted, String> {
        Ok(self.directory_cached_admitted().await?.0)
    }

    async fn directory_cached_admitted(&self) -> std::result::Result<(Trusted, BTreeSet<String>), String> {
        let answer = self.devices_cached().await?;
        self.verify_directory(&answer)
    }

    /// [`GatewayBackend::directory_cached`] with only the holders admitted here ([`only_admitted`]).
    pub(super) async fn admitted_directory_cached(&self) -> std::result::Result<Trusted, String> {
        let (trusted, admitted) = self.directory_cached_admitted().await?;
        Ok(only_admitted(trusted, &admitted))
    }

    /// Keeps the trust this computer follows for a `GET /v1/devices` answer, for [`Backend::device_trust`]. Gateway's
    /// own trust is followed only as the pin allows ([`KeyStore::settle_trust`]): its answer alone never moves a computer
    /// off approvals. A key store that fails keeps approvals.
    fn note_trust(&self, answer: &Value) -> DeviceTrust {
        let trust = self
            .keys
            .settle_trust(&self.owner, DeviceTrust::of(answer))
            .unwrap_or(DeviceTrust::Approvals);
        self.gateway_trust
            .store(trust == DeviceTrust::Gateway, Ordering::SeqCst);
        trust
    }

    /// The directory, read from Gateway within [`DIRECTORY_FRESH`] and verified: each read of the mailbox, each key
    /// preparation and each presence. Callers that ask at once share one read. A revocation made on another device
    /// takes effect within [`DIRECTORY_FRESH`].
    async fn directory(&self) -> std::result::Result<Trusted, String> {
        Ok(self.directory_fresh_admitted().await?.0)
    }

    /// [`GatewayBackend::directory`] with only the holders admitted here ([`only_admitted`]): for every route by which
    /// another device reaches this computer or gets something from it.
    pub(super) async fn admitted_directory(&self) -> std::result::Result<Trusted, String> {
        let (trusted, admitted) = self.directory_fresh_admitted().await?;
        Ok(only_admitted(trusted, &admitted))
    }

    async fn directory_fresh_admitted(&self) -> std::result::Result<(Trusted, BTreeSet<String>), String> {
        let answer = match self.cache.devices_within(DIRECTORY_FRESH) {
            Some(answer) => answer,
            None => {
                let _one = self.reading_directory.lock().await;
                match self.cache.devices_within(DIRECTORY_FRESH) {
                    Some(answer) => answer,
                    None => self.devices_now().await?,
                }
            }
        };
        self.verify_directory(&answer)
    }

    /// Lets the shared read of the directory go stale after a change made from here (a registration or an approval), so
    /// the next check reads it again. Tests call it for a change made through another connection, as
    /// [`DIRECTORY_FRESH`] passing does.
    pub(crate) fn directory_changed(&self) {
        self.trust_changed();
        self.cache.age_devices(DIRECTORY_FRESH);
    }

    /// The next verified read of the directory gives every synced thread's keys again ([`Backend::holders_gained`]),
    /// even when it names no device not seen before: a confirmed approver or a handover can make a listed device trusted.
    pub(super) fn trust_changed(&self) {
        self.holders.lock().unwrap_or_else(|p| p.into_inner()).changed = true;
    }

    /// The directory, read from Gateway now and verified: for pairing, where a device approved a moment ago must show,
    /// and for a device the link does not know. The read serves [`GatewayBackend::directory`] too.
    async fn directory_now(&self) -> std::result::Result<Trusted, String> {
        Ok(self.directory_admitted().await?.0)
    }

    /// [`GatewayBackend::directory_now`] with only the holders admitted here ([`only_admitted`]).
    pub(super) async fn admitted_directory_now(&self) -> std::result::Result<Trusted, String> {
        let (trusted, admitted) = self.directory_admitted().await?;
        Ok(only_admitted(trusted, &admitted))
    }

    /// The verified directory, read from Gateway now, and the holders that may get key copies from this computer: this
    /// device and each one the person allowed here ([`KeyStore::admit`]). A holder seen for the first time waits for the
    /// person's answer (`holder_notice`) and gets nothing.
    async fn directory_admitted(&self) -> std::result::Result<(Trusted, BTreeSet<String>), String> {
        let answer = self.devices_now().await?;
        self.verify_directory(&answer)
    }

    fn verify_directory(&self, answer: &Value) -> std::result::Result<(Trusted, BTreeSet<String>), String> {
        let listed: Vec<Listed> = answer
            .get("devices")
            .cloned()
            .and_then(|devices| serde_json::from_value(devices).ok())
            .ok_or(INVALID_ANSWER)?;
        let mut memory = self.keys.memory(&self.owner)?;
        let trust = self.note_trust(answer);
        let verified = match trust {
            // Gateway vouches for the person's devices: no approval chain, approver or handover.
            DeviceTrust::Gateway => trust::verify_gateway(&listed, &self.me, &mut memory),
            DeviceTrust::Approvals => {
                // The approver's handover, opened here; `verify_with` checks that the confirmed approver signed it.
                let handover = trust::open_handover(&listed, &self.me, &self.device);
                trust::verify_with(&listed, &self.me, &mut memory, handover.as_ref())
            }
        };
        // Revocations are kept even when this device is refused.
        self.keys.remember(&self.owner, &memory)?;
        *self.verified_me.lock().unwrap_or_else(|p| p.into_inner()) = verified
            .as_ref()
            .ok()
            .map(|trusted| (std::time::Instant::now(), trusted.me.id.clone()));
        *self.hindrance.lock().unwrap_or_else(|p| p.into_inner()) = verified.as_ref().err().map(|error| {
            let listed_here = listed
                .iter()
                .any(|device| trust::key32(&device.encryption_key) == Some(self.me.encryption));
            hindrance(error, listed_here)
        });
        let admitted = match verified.as_ref() {
            Ok(trusted) => Some(self.admit(trusted, answer, trust)?),
            Err(_) => None,
        };
        self.note_holders(verified.as_ref().ok().zip(admitted.as_ref()));
        self.note_names(answer);
        Ok((verified?, admitted.unwrap_or_default()))
    }

    /// Keeps the names Gateway's device list gives the controllers the last verified read named. A name is only a
    /// label: which device sent a command is its verified signature's.
    fn note_names(&self, answer: &Value) {
        let mut seen = self.holders.lock().unwrap_or_else(|p| p.into_inner());
        let named = answer.get("devices").and_then(Value::as_array).into_iter().flatten();
        let names = named
            .filter_map(|device| {
                let id = device.get("id").and_then(Value::as_str)?;
                let name = device
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())?;
                seen.controllers
                    .iter()
                    .any(|controller| controller == id)
                    .then(|| (id.to_string(), name.to_string()))
            })
            .collect();
        seen.names = names;
    }

    /// Keeps the holders a verified directory named that may get copies, or none when it refused this device. A holder
    /// not admitted before, as one the person just allowed, or the first read, counts as gained.
    fn note_holders(&self, read: Option<(&Trusted, &BTreeSet<String>)>) {
        let mut seen = self.holders.lock().unwrap_or_else(|p| p.into_inner());
        let Some((trusted, admitted)) = read else {
            seen.ids.clear();
            seen.controllers.clear();
            return;
        };
        let ids = admitted.clone();
        if seen.gained == 0 || !ids.is_subset(&seen.ids) || std::mem::take(&mut seen.changed) {
            seen.gained += 1;
        }
        seen.ids = ids;
        // A command opens only with a holder's signing key: a recovery key sends none. A device that waits for the
        // person's answer, or that they refused here, sends none either: only an admitted holder controls this computer.
        seen.controllers = trusted
            .holders
            .iter()
            .filter(|holder| {
                holder.id != trusted.me.id && holder.keys.signing.is_some() && admitted.contains(&holder.id)
            })
            .map(|holder| holder.id.clone())
            .collect();
    }

    /// The holders the last verified directory read admitted for key copies ([`GatewayBackend::directory_admitted`]).
    fn admitted_holders(&self) -> BTreeSet<String> {
        self.holders.lock().unwrap_or_else(|p| p.into_inner()).ids.clone()
    }

    /// This device's id when the directory verified it within [`ME_FRESH`]. A refused verification forgets it.
    fn known_me(&self) -> Option<String> {
        self.verified_me
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|(at, _)| at.elapsed() < ME_FRESH)
            .map(|(_, id)| id.clone())
    }

    /// This device's id, for a call that names only this device: a claim, a result or a lease. A recent verification
    /// stands for a new one. A call that trusts another device's key, as a command's signature or a key's holders,
    /// verifies the directory again itself.
    async fn me(&self) -> std::result::Result<String, String> {
        match self.known_me() {
            Some(id) => Ok(id),
            None => Ok(self.directory().await?.me.id),
        }
    }

    /// [`GatewayBackend::me`] for the device link's host, from the cached directory.
    pub(super) async fn me_cached(&self) -> std::result::Result<String, String> {
        match self.known_me() {
            Some(id) => Ok(id),
            None => Ok(self.directory_cached().await?.me.id),
        }
    }

    /// This device's newest copy in Gateway: its epoch, and the copy when a trusted device's signature verifies.
    async fn gateway_copy(
        &self,
        thread: &str,
        trusted: &Trusted,
    ) -> std::result::Result<Option<(u64, Option<Vec<u8>>)>, String> {
        let path = format!("/v1/threads/{thread}/keys?device={}", trusted.me.id);
        let copy = match self.client.get(&path).await {
            Ok(copy) => copy,
            Err(error) if not_found(&error) => return Ok(None),
            Err(error) => return Err(refusal(&error)),
        };
        let (epoch, locked, signed) = read_copy(&copy, thread, trusted)?;
        Ok(Some((epoch, signed.then_some(locked))))
    }

    /// The contract's `key`: refresh and verify the directory, take the thread's newest key, rotate it when
    /// a device that holds it was revoked, store it on this computer, lock it for every trusted device, then return it.
    /// A team-visible thread's new key is locked to the team key's current epoch too, and a key locked to
    /// another epoch, or to any once the thread is private, rotates (`team`).
    /// Under `user_and_org`, every epoch is locked to the organization's recovery key too, once the person confirmed
    /// it on this computer. A key locked for another organization key, or for any under `user`, rotates (`org`).
    async fn prepare(
        &self,
        thread: &str,
        previous: Option<u64>,
        policy: ContentPolicy,
    ) -> std::result::Result<SealingKey, String> {
        let _one = self.preparing.lock().await;
        let (trusted, admitted) = self.directory_admitted().await?;
        let me = &trusted.me;
        // Only the holders the person allowed on this computer get copies. One still waiting, or refused, gets none.
        let copied: Vec<&Holder> = trusted
            .holders
            .iter()
            .filter(|holder| admitted.contains(&holder.id))
            .collect();
        let org = self.org_lock(policy).await?;
        let team = if self.multiplayer().await? {
            // A failed handover must not stop this person's own sync: the next refresh tries again.
            let _ = self.hand_over(&trusted).await;
            match self.team_visible(thread).await? {
                true => self.team_epoch(&trusted).await?,
                false => team::TeamState::Off,
            }
        } else {
            team::TeamState::Off
        };
        let revoked = self.keys.memory(&self.owner)?.revoked;
        let gateway = self.gateway_copy(thread, &trusted).await?;
        let local = self.keys.latest(thread)?;
        // A newer verified copy in Gateway (rotated elsewhere) is adopted; an unverified one is rotated past.
        let mut newest_known = previous.max(local.as_ref().map(|key| key.epoch));
        if let Some((epoch, copy)) = gateway {
            newest_known = newest_known.max(Some(epoch));
            if let Some(locked) = copy
                && local.as_ref().is_none_or(|key| key.epoch < epoch)
            {
                self.keys.insert(
                    thread,
                    &StoredKey {
                        epoch,
                        holder: me.id.clone(),
                        locked,
                        holders: BTreeSet::from([me.id.clone()]),
                    },
                )?;
            }
        }
        let current = match self.keys.latest(thread)? {
            Some(stored) => Some((self.open(thread, &stored)?, stored)),
            None => None,
        };
        let mut allowed: Vec<Recipient> = copied.iter().map(|holder| Recipient::personal(holder)).collect();
        if let team::TeamState::Held(epoch) = &team {
            allowed.push(Recipient::shared(Audience::Team, &epoch.id, &epoch.encryption));
        }
        if let org_key::OrgLock::Pinned(key) = &org {
            allowed.push(Recipient::shared(Audience::Organization, &key.id, &key.encryption));
        }
        let history = match current.as_ref() {
            Some((_, stored)) => self.keys.write_recipients(thread, stored)?,
            None => None,
        };
        let verified_history = history.is_some_and(|recipients| {
            recipients.contains(&Recipient::personal(me))
                && recipients.iter().all(|recipient| allowed.contains(recipient))
                && current.as_ref().is_some_and(|(_, stored)| {
                    stored
                        .holders
                        .iter()
                        .all(|id| recipients.iter().any(|recipient| &recipient.holder.id == id))
                })
        });
        // A device revoked since this epoch was made may hold a copy another device forwarded to it.
        let outlives = match current.as_ref() {
            Some((_, stored)) => {
                keystore::outlives_revocations(self.keys.revoked_at_make(thread, stored.epoch)?.as_ref(), &revoked)
            }
            None => true,
        };
        let usable = current.filter(|(key, stored)| {
            let holders = &stored.holders;
            Some(key.epoch()) == newest_known
                && outlives
                && !holders.iter().any(|holder| revoked.contains(holder))
                && verified_history
                && team.keeps(holders)
                && org.keeps(holders)
        });
        let fresh = usable.is_none();
        let key = match usable {
            Some((key, _)) => key,
            None => {
                let epoch = newest_known.map_or(Ok(0), |epoch| epoch.checked_add(1).ok_or(CRYPTO))?;
                let key = e2e::ContentKey::generate(epoch);
                let locked = key.lock_for(thread, &me.id, &me.keys.encryption).map_err(|_| CRYPTO)?;
                // Stored before any copy is published, so a crash never leaves Gateway with a key this computer lost.
                self.keys.insert_for_writes(
                    thread,
                    &StoredKey {
                        epoch,
                        holder: me.id.clone(),
                        locked,
                        holders: BTreeSet::new(),
                    },
                    me,
                    &revoked,
                )?;
                key
            }
        };
        // Every allowed device and recovery key gets every epoch this computer holds: a device paired later, or one that
        // unlocks with a recovery key, reads the whole thread. A revoked device is not in `trusted`, so it gets nothing
        // new.
        for stored in self.keys.all(thread)? {
            let missing: Vec<&Holder> = copied
                .iter()
                .copied()
                .filter(|holder| !stored.holders.contains(&holder.id))
                .collect();
            if missing.is_empty() {
                continue;
            }
            if stored.epoch == key.epoch() {
                self.publish(thread, &key, me, &missing).await?;
            } else {
                self.publish(thread, &self.open(thread, &stored)?, me, &missing).await?;
            }
        }
        // After this person's own copies: Gateway takes a team copy only of a version they hold.
        if fresh && let team::TeamState::Held(team) = &team {
            self.lock_to_team(thread, &key, me, team).await?;
        }
        // Also after the person's own copies: Gateway takes an org copy only of a version they hold.
        if let org_key::OrgLock::Pinned(org) = &org {
            self.lock_to_org(thread, &key, me, org).await?;
        }
        Ok(SealingKey(key))
    }

    /// Tests skip the minute between two reads of the members and two handovers.
    #[cfg(test)]
    pub(super) async fn refresh_team_now(&self) {
        *self.members.lock().await = None;
        *self.handed_over.lock().await = None;
    }

    fn open(&self, thread: &str, stored: &StoredKey) -> std::result::Result<e2e::ContentKey, &'static str> {
        self.device
            .unlock_content_key(thread, stored.epoch, &stored.holder, &stored.locked)
            .map_err(|_| CRYPTO)
    }

    /// The body of `PUT /v1/threads/{threadId}/keys`: `key` locked for each of `holders` and signed by this device.
    fn copies(
        &self,
        thread: &str,
        key: &e2e::ContentKey,
        me: &Holder,
        holders: &[&Holder],
    ) -> std::result::Result<Value, &'static str> {
        let epoch = key.epoch();
        let mut copies = Vec::with_capacity(holders.len());
        for holder in holders {
            let locked = key
                .lock_for(thread, &holder.id, &holder.keys.encryption)
                .map_err(|_| CRYPTO)?;
            let message = e2e::thread_key_message(thread, epoch, &holder.id, &locked).map_err(|_| CRYPTO)?;
            copies.push(json!({
                "deviceId": holder.id,
                "lockedKey": e2e::b64u(&locked),
                "signature": e2e::b64u(&self.device.sign(&message)),
            }));
        }
        Ok(json!({
            "keyVersion": e2e::key_version(epoch).map_err(|_| CRYPTO)?,
            "senderDeviceId": me.id,
            "keys": copies,
        }))
    }

    /// Locks `key` for `holders`, signs each copy, and stores them in Gateway (`PUT /v1/threads/{threadId}/keys`).
    async fn publish(
        &self,
        thread: &str,
        key: &e2e::ContentKey,
        me: &Holder,
        holders: &[&Holder],
    ) -> std::result::Result<(), String> {
        let epoch = key.epoch();
        for chunk in holders.chunks(MAX_COPIES) {
            let body = self.copies(thread, key, me, chunk)?;
            let recipients: Vec<_> = chunk.iter().map(|holder| Recipient::personal(holder)).collect();
            self.keys.record_recipients(thread, epoch, &recipients)?;
            self.client
                .put(&format!("/v1/threads/{thread}/keys"), body)
                .await
                .map_err(|error| refusal(&error))?;
            let stored = chunk.iter().map(|holder| holder.id.clone()).collect();
            self.keys.add_holders(thread, epoch, &stored)?;
        }
        Ok(())
    }
}

impl Backend for GatewayBackend {
    fn computer(&self) -> Option<&dyn crate::computer::Transport> {
        Some(self)
    }
    fn device_trust(&self) -> DeviceTrust {
        if self.gateway_trust.load(Ordering::SeqCst) {
            DeviceTrust::Gateway
        } else {
            DeviceTrust::Approvals
        }
    }
    fn supports_control(&self) -> bool {
        true
    }

    fn control_lease(&self, thread: &str, enabled: bool) -> BoxFuture<'_, Result<()>> {
        let thread = thread.to_string();
        Box::pin(async move { self.publish_control(&thread, enabled).await })
    }

    fn control_lease_end<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move { self.end_control(thread).await })
    }

    fn control_commands(&self) -> BoxFuture<'_, Result<Vec<super::control::Command>>> {
        Box::pin(async move { Ok(self.read_control().await?.commands) })
    }

    fn control_inbox(&self) -> BoxFuture<'_, Result<super::control::Inbox>> {
        Box::pin(async move { self.read_control().await })
    }

    fn control_thread_commands(&self, thread: &str) -> BoxFuture<'_, Result<Vec<super::control::Command>>> {
        let thread = thread.to_string();
        Box::pin(async move { Ok(self.read_thread_control(&thread).await?.commands) })
    }

    fn control_thread_inbox(&self, thread: &str) -> BoxFuture<'_, Result<super::control::Inbox>> {
        let thread = thread.to_string();
        Box::pin(async move { self.read_thread_control(&thread).await })
    }

    fn control_now(&self) -> i64 {
        self.clock.now()
    }

    fn control_skew(&self) -> Option<i64> {
        self.clock.skew()
    }

    fn control_hindrance(&self) -> Option<super::control::Hindrance> {
        *self.hindrance.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn control_claim(&self, thread: &str, id: &str) -> BoxFuture<'_, Result<bool>> {
        let (thread, id) = (thread.to_string(), id.to_string());
        Box::pin(async move { self.claim_control(&thread, &id).await })
    }

    fn holders_gained(&self) -> u64 {
        self.holders.lock().unwrap_or_else(|p| p.into_inner()).gained
    }

    fn controllers(&self) -> Vec<String> {
        self.holders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .controllers
            .clone()
    }

    fn device_name(&self, device_id: &str) -> Option<String> {
        self.holders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .names
            .get(device_id)
            .cloned()
    }

    fn lacking_copies(&self, threads: &[String]) -> Vec<String> {
        let holders = self.holders.lock().unwrap_or_else(|p| p.into_inner()).ids.clone();
        if holders.is_empty() {
            return Vec::new();
        }
        threads
            .iter()
            .filter(|thread| {
                // A key store this computer cannot read is left to the idle wave.
                self.keys
                    .all(thread)
                    .is_ok_and(|stored| stored.iter().any(|key| !holders.is_subset(&key.holders)))
            })
            .cloned()
            .collect()
    }

    fn control_finish(&self, thread: &str, id: &str, completed: bool) -> BoxFuture<'_, Result<()>> {
        let (thread, id) = (thread.to_string(), id.to_string());
        Box::pin(async move { self.finish_control(&thread, &id, completed).await })
    }

    fn control_watch(&self, wakes: Wakes) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.watch_control(&wakes).await })
    }

    fn link_access(&self) -> Option<super::LinkAccess> {
        self.access()
    }

    fn link_sign(&self, message: &[u8]) -> Option<[u8; 64]> {
        self.sign_link(message)
    }

    fn link_device(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { self.me_cached().await })
    }

    fn remote_control_consent(&self, accept: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.record_consent(accept).await })
    }

    fn remote_control_record(&self) -> BoxFuture<'_, Result<super::ConsentRecord>> {
        Box::pin(async move { self.consent_record().await })
    }

    fn delete_served_session<'a>(&'a self, computer_id: &'a str, session_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.delete_served(computer_id, session_id))
    }

    fn link_phone<'a>(&'a self, device: &'a str, source: Option<&'a str>) -> BoxFuture<'a, Option<[u8; 32]>> {
        Box::pin(self.phone_key(device, source))
    }

    fn link_peers(&self, linked: bool) {
        self.cache.linked(linked);
    }

    fn forwardable(&self) -> BoxFuture<'_, Result<Vec<String>>> {
        Box::pin(async move { self.plan_forwarding().await })
    }

    fn forward_keys<'a>(&'a self, threads: &'a [String]) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move { self.forward(threads).await })
    }

    fn approval_keys<'a>(
        &'a self,
        device: &'a super::ApprovalDevice,
        order: &'a [String],
    ) -> BoxFuture<'a, Result<super::SealedApproval>> {
        Box::pin(async move {
            let raw = |text: &str| -> std::result::Result<[u8; 32], String> {
                trust::key32(text).ok_or_else(|| INVALID_ANSWER.to_string())
            };
            let recipient = Holder {
                id: device.id.clone(),
                keys: Keys {
                    encryption: raw(&device.encryption_key)?,
                    signing: Some(raw(&device.signing_key)?),
                },
            };
            let trusted = self.directory().await?;
            self.seal_approval(&recipient, &trusted, order).await
        })
    }

    fn approved(&self, device: &str, sent: &[(String, u64)]) {
        self.approval_stood(device, sent);
    }

    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn allow_local_cache(&self) -> bool {
        self.allow_local_cache
    }

    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        Box::pin(async move {
            let settings = self.org_settings().await?;
            Ok(Policy {
                content: content_policy(&settings)?,
            })
        })
    }

    fn head(&self, thread: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        let path = thread_path(thread).map(|thread| format!("/v1/threads/{thread}"));
        Box::pin(async move {
            match self.client.get(&path?).await {
                Ok(answer) => Ok(last_seq(&answer)?),
                Err(error) if not_found(&error) => Ok(None),
                Err(error) => Err(refusal(&error)),
            }
        })
    }

    fn key(
        &self,
        thread: &str,
        previous_epoch: Option<u64>,
        policy: ContentPolicy,
    ) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        let thread = thread_path(thread).map(str::to_string);
        Box::pin(async move {
            let thread = thread?;
            if policy == ContentPolicy::NeverLeaves {
                return Err(NO_CONTENT_KEY.to_string());
            }
            let key = self.prepare(&thread, previous_epoch, policy).await?;
            Ok(Arc::new(key) as Arc<dyn ContentKey>)
        })
    }

    fn append(&self, batch: Batch) -> BoxFuture<'_, Result<u64>> {
        Box::pin(async move {
            let thread = thread_path(&batch.thread)?;
            let events = batch
                .events
                .iter()
                .map(wire_event)
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let answer = self
                .client
                .post(&format!("/v1/threads/{thread}/events"), json!({ "events": events }))
                .await
                .map_err(|error| {
                    if batch
                        .events
                        .first()
                        .is_some_and(|event| rejects_acp_agent(&error, event.agent))
                    {
                        super::ACP_AGENT_UNSUPPORTED.to_string()
                    } else {
                        refusal(&error)
                    }
                })?;
            Ok(last_seq(&answer)?.ok_or(INVALID_ANSWER)?)
        })
    }

    fn archives(&self) -> BoxFuture<'_, Result<Option<std::collections::HashMap<String, bool>>>> {
        Box::pin(async move {
            let mut archives = std::collections::HashMap::new();
            let mut before: Option<String> = None;
            for _ in 0..MAX_THREAD_PAGES {
                let mut path = format!("/v1/threads?archived=include&limit={THREAD_PAGE}");
                if let Some(before) = &before {
                    path.push_str(&format!("&before={before}"));
                }
                let page = self.client.get(&path).await.map_err(|error| refusal(&error))?;
                let Some((threads, next)) = archive_page(&page)? else {
                    return Ok(None);
                };
                archives.extend(threads);
                match next {
                    Some(next) => before = Some(next),
                    None => break,
                }
            }
            Ok(Some(archives))
        })
    }

    fn set_archived(&self, thread: &str, archived: bool) -> BoxFuture<'_, Result<()>> {
        let path = thread_path(thread).map(|thread| format!("/v1/threads/{thread}/archived"));
        Box::pin(async move {
            self.client
                .put(&path?, json!({ "archived": archived }))
                .await
                .map_err(|error| refusal(&error))?;
            Ok(())
        })
    }

    fn set_private(&self, thread: &str) -> BoxFuture<'_, Result<()>> {
        let path = thread_path(thread).map(|thread| format!("/v1/threads/{thread}/private"));
        Box::pin(async move {
            self.client
                .put(&path?, json!({ "private": true }))
                .await
                .map_err(|error| refusal(&error))?;
            Ok(())
        })
    }

    fn deleted(&self, thread: &str) -> BoxFuture<'_, Result<bool>> {
        let path = thread_path(thread).map(|thread| format!("/v1/threads/{thread}"));
        Box::pin(async move {
            match self.client.get(&path?).await {
                Ok(_) => Ok(false),
                Err(error) if deleted_there(&error) => Ok(true),
                Err(error) if not_found(&error) => Ok(false),
                Err(error) => Err(refusal(&error)),
            }
        })
    }

    fn delete(&self, thread: &str) -> BoxFuture<'_, Result<()>> {
        let thread = thread_path(thread).map(str::to_string);
        Box::pin(async move {
            let thread = thread?;
            match self.client.delete(&format!("/v1/threads/{thread}")).await {
                Ok(_) => {}
                Err(error) if not_found(&error) => {}
                Err(error) => return Err(refusal(&error)),
            }
            self.keys.forget(&thread)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::SessionAgent;
    use crate::session_sync::{Status, Usage};
    use nexus_client::{CoreError, Transport};

    #[test]
    fn an_archive_page_reads_each_thread_and_the_next_page_and_an_older_gateway_reads_as_none() {
        let next = "0190a000-0000-7000-8000-000000000002";
        let page = json!({
            "threads": [{ "threadId": "a", "archived": true }, { "threadId": "b", "archived": false }],
            "nextBefore": next,
        });
        assert_eq!(
            archive_page(&page),
            Ok(Some((vec![("a".into(), true), ("b".into(), false)], Some(next.into()))))
        );
        let last = json!({ "threads": [], "nextBefore": null });
        assert_eq!(archive_page(&last), Ok(Some((vec![], None))));
        // A Gateway from before archives does not say: nothing is read as brought back.
        let older = json!({ "threads": [{ "threadId": "a", "archived": true }, { "threadId": "b" }] });
        assert_eq!(archive_page(&older), Ok(None));
        // A cursor that is not a thread id never goes in a path.
        let odd = json!({ "threads": [], "nextBefore": "x&scope=team" });
        assert_eq!(archive_page(&odd), Err(INVALID_THREAD));
        assert_eq!(archive_page(&json!({})), Err(INVALID_ANSWER));
    }

    fn event(epoch: Option<u64>, sealed: Option<&[u8]>) -> Event {
        Event {
            seq: 4,
            at: 1_762_000_000_000,
            agent: SessionAgent::Claude,
            usage: Some(Usage {
                model: "claude-opus".into(),
                input_tokens: 10,
                output_tokens: 2,
                cache_read_tokens: 3,
                cache_write_tokens: 0,
                cost_usd: "0.0123".into(),
            }),
            status: Some(Status::Completed),
            epoch,
            sealed: sealed.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
        }
    }

    fn core(status: u16, code: &str) -> ClientError {
        ClientError::Core(Box::new(CoreError {
            status,
            message: "a message that could name a secret title".into(),
            code: Some(code.into()),
            interval: None,
            details: None,
        }))
    }

    #[test]
    fn an_event_becomes_gateways_synced_event() {
        // Bytes whose standard base64 has `+`, `/` and padding, so the conversion shows.
        let bytes = [0xfb, 0xff, 0xbf, 0x00];
        let wire = wire_event(&event(Some(0), Some(&bytes))).expect("wire");
        assert_eq!(wire["keyVersion"], 1, "epoch 0 is key version 1");
        assert_eq!(wire["sealed"], "-_-_AA");
        assert_eq!(wire["seq"], 4);
        assert_eq!(wire["agent"], "claude");
        assert_eq!(wire["status"], "completed");
        assert_eq!(wire["usage"]["inputTokens"], 10);
        assert_eq!(wire["usage"]["costUsd"], "0.0123");
        assert_eq!(
            wire_event(&event(Some(6), Some(&bytes))).expect("wire")["keyVersion"],
            7
        );
        let open = wire_event(&event(None, None)).expect("usage only");
        assert!(open["keyVersion"].is_null() && open["sealed"].is_null());
        for half in [event(Some(0), None), event(None, Some(&bytes))] {
            assert_eq!(wire_event(&half), Err(INVALID_EVENT));
        }
        assert_eq!(wire_event(&event(Some(u64::MAX), Some(&bytes))), Err(INVALID_EVENT));
        let mut not_base64 = event(Some(0), None);
        not_base64.sealed = Some("not base64!".into());
        assert_eq!(wire_event(&not_base64), Err(INVALID_EVENT));
    }

    #[test]
    fn only_an_old_gateway_agent_refusal_pauses_acp_sync() {
        let message = "the request body is not valid: events[0].agent: unknown variant `antigravity`";
        let error = |status, message| {
            nexus_client::error::core_error(status, &json!({ "error": { "message": message } })).into()
        };
        let agent = crate::event::SessionAgent::Antigravity;
        assert!(rejects_acp_agent(&error(400, message), agent));
        assert!(!rejects_acp_agent(
            &error(400, message),
            crate::event::SessionAgent::Claude
        ));
        assert!(!rejects_acp_agent(&error(422, message), agent));
        assert!(!rejects_acp_agent(
            &error(400, "the request body is not valid: unsupported event"),
            agent
        ));
    }

    #[test]
    fn gateways_errors_map_to_the_engines_without_content() {
        assert_eq!(refusal(&core(409, "key_version_behind")), KEY_ROTATED);
        assert_eq!(refusal(&core(413, "session_store_full")), STORE_FULL);
        let other = refusal(&core(409, "seq_gap"));
        assert_eq!(other, "session sync: Gateway refused the call (409 seq_gap)");
        assert!(!refusal(&core(400, "Secret Title")).contains("Secret"));
        assert_eq!(
            refusal(&ClientError::Transport(Transport::Unreachable(
                "connection refused".into()
            ))),
            UNREACHABLE
        );
        assert!(not_found(&core(404, "thread_not_found")));
        assert!(!not_found(&core(410, "thread_deleted")));
        assert!(deleted_there(&core(410, "thread_deleted")));
        assert!(!deleted_there(&core(404, "thread_not_found")));
        assert!(!deleted_there(&core(410, "other")));
    }

    #[test]
    fn the_content_policy_maps_one_to_one_and_fails_closed() {
        let policy = |value: Value| content_policy(&json!({ "sessionContent": value }));
        assert_eq!(policy(json!("never")), Ok(ContentPolicy::NeverLeaves));
        assert_eq!(policy(json!("user")), Ok(ContentPolicy::UserOnly));
        assert_eq!(policy(json!("user_and_org")), Ok(ContentPolicy::UserAndOrgAdmins));
        for unknown in [json!("everyone"), json!(null), json!(1)] {
            assert_eq!(policy(unknown), Err(POLICY_UNKNOWN));
        }
        assert_eq!(
            content_policy(&json!({ "agentSubscriptions": true })),
            Err(POLICY_UNKNOWN)
        );
    }

    #[test]
    fn heads_and_thread_paths() {
        assert_eq!(last_seq(&json!({ "lastSeq": 7 })), Ok(Some(7)));
        assert_eq!(last_seq(&json!({ "lastSeq": null })), Ok(None));
        assert_eq!(last_seq(&json!({ "lastSeq": -1 })), Err(INVALID_ANSWER));
        let id = uuid::Uuid::now_v7().to_string();
        assert_eq!(thread_path(&id), Ok(id.as_str()));
        for bad in ["../devices", "t_local", &id.to_uppercase()] {
            assert_eq!(thread_path(bad), Err(INVALID_THREAD));
        }
    }
}

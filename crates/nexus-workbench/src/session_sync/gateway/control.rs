//! The encrypted, signed phone-command transport. The only plaintext sent back is delivery state.

use super::*;
use crate::session_sync::control::{Action, Command, Inbox, MAX_COMMAND_BYTES, Refusal, Refused, WAIT_MS};
use serde::Deserialize;

const INVALID: &str = "phone control: the command is invalid or is not from a trusted device";
/// The longest life a phone may sign on a command, as Gateway allows it.
const MAX_COMMAND_LIFE_MS: i64 = 60_000;
/// How far the phone's clock may run ahead of this one. Gateway allows the same (`CLOCK_SKEW_MS`), so the runner
/// does not drop a command that Gateway accepted.
const CLOCK_SKEW_MS: i64 = 30_000;
/// How long a lease lasts. Gateway keeps one for at most a minute, by its own clock.
const LEASE_MS: i64 = 45_000;
/// How long an ended run's last lease lasts past Gateway's clock, beyond the trip there.
const END_LEASE_MS: i64 = 1_000;
/// The same, when Gateway's clock is not known, or Gateway found the first end already past.
const END_LEASE_UNSURE_MS: i64 = 5_000;
/// The furthest this computer follows Gateway's clock to judge leases and commands. A larger offset is reported on the
/// Devices page, not followed: a Gateway that set its clock back could otherwise revive a command that expired long ago.
const MAX_OFFSET_MS: i64 = 10 * 60_000;

/// What one answer told of Gateway's clock (`serverTime`), against this computer's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// Gateway's clock minus this computer's, at the middle of the trip.
    offset: i64,
    /// How long the answer took to come back.
    trip: i64,
}

impl Reading {
    /// The reading of an answer: `sent` and `received` by this computer's clock, `serverTime` by Gateway's. None when
    /// the answer has no `serverTime` (an older Gateway).
    fn of(answer: &Value, sent: i64, received: i64) -> Option<Reading> {
        let server = answer.get("serverTime").and_then(Value::as_i64)?;
        let trip = received.saturating_sub(sent).max(0);
        Some(Reading {
            offset: server.saturating_sub(sent.saturating_add(trip / 2)),
            trip,
        })
    }
}

/// Gateway's clock, from the `serverTime` of its control answers, as the kit's `recordClockOffset` keeps it on the
/// phone. Lease, presence and command expiry are judged by it (within [`MAX_OFFSET_MS`]), so a computer whose clock is
/// off still looks online and still takes commands. An ended run's last lease uses the whole reading ([`Clock::end`]).
/// An older Gateway sends no `serverTime`: this computer's clock is used.
#[derive(Default)]
pub(super) struct Clock {
    /// The last answer that said.
    reading: std::sync::Mutex<Option<Reading>>,
    /// Gateway answered a control call since a lease it refused as malformed, so the next lease needs no read first.
    current: AtomicBool,
}

impl Clock {
    /// Gateway's clock now, for judging leases and commands.
    pub(super) fn now(&self) -> i64 {
        let followed = self.skew().filter(|offset| offset.abs() <= MAX_OFFSET_MS).unwrap_or(0);
        crate::now_ms().saturating_add(followed)
    }

    /// Gateway's clock minus this computer's, as last measured.
    pub(super) fn skew(&self) -> Option<i64> {
        self.reading().map(|reading| reading.offset)
    }

    fn reading(&self) -> Option<Reading> {
        *self.reading.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps what `answer` tells, for a call sent and answered at `sent` and `received` by this computer's clock. An
    /// answer without `serverTime` keeps the last reading.
    fn record(&self, answer: &Value, sent: i64, received: i64) {
        if let Some(reading) = Reading::of(answer, sent, received) {
            *self.reading.lock().unwrap_or_else(|p| p.into_inner()) = Some(reading);
        }
        self.current.store(true, Ordering::SeqCst);
    }

    /// When an ended run's last lease lapses, by Gateway's clock, for a lease sent `now` by this computer's: a second
    /// after it reaches Gateway. Without a reading, a little later by this computer's clock. It turns nothing on, so it
    /// may follow any offset.
    fn end(&self, now: i64) -> i64 {
        match self.reading() {
            Some(reading) => now
                .saturating_add(reading.offset)
                .saturating_add(reading.trip)
                .saturating_add(END_LEASE_MS),
            None => now.saturating_add(END_LEASE_UNSURE_MS),
        }
    }
}

/// Why [`open_command`] did not open a command.
#[derive(Debug)]
enum Unopened {
    /// Not a queued command for this computer and thread. It is dropped, and never claimed.
    Misrouted,
    /// Addressed here, and refused. `verified`: the sender's signature verified.
    Refused { reason: Refusal, verified: bool },
}

fn refuse(reason: Refusal, verified: bool) -> Unopened {
    Unopened::Refused { reason, verified }
}

/// A lease's refusal: [`THREAD_GONE`] when Gateway no longer has the thread, so the run stops publishing its lease.
/// Any 410 says so: Gone is final, whatever its code.
fn lease_refusal(error: &ClientError) -> String {
    match error {
        ClientError::Core(core)
            if core.status == 410 || (core.status, core.code.as_deref()) == (404, Some("thread_not_found")) =>
        {
            THREAD_GONE.to_string()
        }
        _ => refusal(error),
    }
}

fn receipt_target_gone(error: &ClientError) -> bool {
    matches!(error, ClientError::Core(core) if matches!((core.status, core.code.as_deref()),
        (410, Some("thread_deleted"))
            | (404, Some("thread_not_found" | "code_command_not_found"))
            | (409, Some("code_runner_changed" | "code_command_not_claimed"))))
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    id: String,
    thread_id: String,
    sender_device_id: String,
    runner_device_id: String,
    expires_at: i64,
    locked_key: String,
    sealed: String,
    signature: String,
    state: String,
    /// The sender let it wait for this computer while it slept. Absent from a v1 command.
    #[serde(default)]
    waits: bool,
}

impl Envelope {
    /// v1, or v2 with the sender's signed choice to wait. A runner from before the wait option verifies only v1, so it
    /// never runs a waiting command: the command expires.
    fn message(&self) -> String {
        let routing = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.thread_id, self.id, self.sender_device_id, self.runner_device_id, self.expires_at
        );
        if self.waits {
            format!(
                "nexus-code-command-v2\n{routing}\n{}\n{}\n{}",
                self.waits, self.locked_key, self.sealed
            )
        } else {
            format!("nexus-code-command-v1\n{routing}\n{}\n{}", self.locked_key, self.sealed)
        }
    }

    /// The latest expiry this computer accepts, as Gateway does: a minute ahead, or a day for a command that waits,
    /// plus the clock skew allowed to the phone.
    fn latest_expiry(&self, now: i64) -> i64 {
        let life = if self.waits { WAIT_MS } else { MAX_COMMAND_LIFE_MS };
        now.saturating_add(life + CLOCK_SKEW_MS)
    }
}

/// The encrypted body. Version 1 is a command for a computer that is online. Version 2 is a command that
/// may wait: it carries `sentAt`, the sender's clock when the person sent it, so this computer judges each action's age.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Payload {
    version: u8,
    thread_id: String,
    #[serde(default)]
    sent_at: Option<i64>,
    action: Action,
}

fn bytes(text: &str) -> Result<Vec<u8>> {
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| INVALID)?;
    if e2e::b64u(&decoded) != text {
        return Err(INVALID.into());
    }
    Ok(decoded)
}

/// Opens a command for `thread`, judged at `now` by Gateway's clock. The signature is checked before anything the
/// sender chose, so a refusal says whether the person's own device sent it.
fn open_command(
    thread: &str,
    envelope: Envelope,
    trusted: &Trusted,
    device: &DeviceKey,
    now: i64,
) -> std::result::Result<Command, Unopened> {
    if thread_path(&envelope.id).is_err()
        || envelope.thread_id != thread
        || envelope.runner_device_id != trusted.me.id
        || envelope.state != "queued"
    {
        return Err(Unopened::Misrouted);
    }
    if envelope.sealed.len() > (MAX_COMMAND_BYTES + 64) * 4 / 3 + 4 || envelope.locked_key.len() > 512 {
        return Err(refuse(Refusal::Unreadable, false));
    }
    let signing = trusted
        .holders
        .iter()
        .find(|holder| holder.id == envelope.sender_device_id)
        .and_then(|sender| sender.keys.signing)
        .ok_or(refuse(Refusal::UnknownSender, false))?;
    let signature = bytes(&envelope.signature).map_err(|_| refuse(Refusal::BadSignature, false))?;
    if !e2e::verify(&signing, &envelope.message(), &signature) {
        return Err(refuse(Refusal::BadSignature, false));
    }
    // One of the person's trusted devices signed everything below.
    if envelope.expires_at <= now {
        return Err(refuse(Refusal::Expired, true));
    }
    if envelope.expires_at > envelope.latest_expiry(now) {
        return Err(refuse(Refusal::ClockOff, true));
    }
    let unreadable = |_| refuse(Refusal::Unreadable, true);
    let locked = bytes(&envelope.locked_key).map_err(unreadable)?;
    let key = device
        .unlock_content_key(&envelope.id, 0, &trusted.me.id, &locked)
        .map_err(|_| refuse(Refusal::Unreadable, true))?;
    let plaintext = key
        .open_event(&envelope.id, 0, &bytes(&envelope.sealed).map_err(unreadable)?)
        .map_err(|_| refuse(Refusal::Unreadable, true))?;
    if plaintext.len() > MAX_COMMAND_BYTES {
        return Err(refuse(Refusal::Unreadable, true));
    }
    let payload: Payload = serde_json::from_slice(&plaintext).map_err(|_| refuse(Refusal::InvalidAction, true))?;
    // A waiting command is version 2 and says when it was sent; a command for an online computer is version 1.
    let sent_at = match (envelope.waits, payload.version, payload.sent_at) {
        (false, 1, None) => None,
        (true, 2, Some(sent_at)) => Some(sent_at),
        _ => return Err(refuse(Refusal::WrongVersion, true)),
    };
    if payload.thread_id != thread || !payload.action.valid() {
        return Err(refuse(Refusal::InvalidAction, true));
    }
    Ok(Command {
        id: envelope.id,
        thread_id: envelope.thread_id,
        sender_device_id: envelope.sender_device_id,
        expires_at: envelope.expires_at,
        sent_at,
        action: payload.action,
    })
}

fn query_value(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// The commands of one answer, checked against `trusted` at `now` by Gateway's clock. Gateway lists at most 20. Each
/// command that opens is returned to run. A command this computer can name and that is addressed to it, but that does
/// not open, is returned refused, with why: the loop rejects it, and the session says why. Anything else is dropped.
fn open_listed(answer: &Value, trusted: &Trusted, device: &DeviceKey, now: i64) -> Result<Inbox> {
    let commands = answer.get("commands").and_then(Value::as_array).ok_or(INVALID_ANSWER)?;
    if commands.len() > 20 {
        return Err(INVALID_ANSWER.into());
    }
    let mut inbox = Inbox::default();
    for value in commands {
        let Ok(envelope) = serde_json::from_value::<Envelope>(value.clone()) else {
            continue;
        };
        let thread = envelope.thread_id.clone();
        if thread_path(&thread).is_err() {
            continue;
        }
        let (id, expires_at) = (envelope.id.clone(), envelope.expires_at);
        match open_command(&thread, envelope, trusted, device, now) {
            Ok(command) => inbox.commands.push(command),
            Err(Unopened::Refused { reason, verified }) => inbox.refused.push(Refused {
                id,
                thread_id: thread,
                expires_at,
                reason,
                verified,
            }),
            Err(Unopened::Misrouted) => {}
        }
    }
    Ok(inbox)
}

impl GatewayBackend {
    /// Publishes this computer's lease for `thread`, its expiry by Gateway's clock ([`Clock::now`]). Before the first
    /// lease, and after one Gateway refused as malformed, Gateway's clock is read first: a lease that this computer's
    /// clock dates too far ahead is refused, and a refusal carries no clock.
    pub(super) async fn publish_control(&self, thread: &str, enabled: bool) -> Result<()> {
        thread_path(thread)?;
        if !self.clock.current.load(Ordering::SeqCst) {
            let sent = crate::now_ms();
            if let Ok(answer) = self.client.get(&format!("/v1/threads/{thread}/control")).await {
                self.clock.record(&answer, sent, crate::now_ms());
            }
        }
        self.put_lease(thread, enabled, |clock, _| clock.now() + LEASE_MS)
            .await?
            .map_err(|error| lease_refusal(&error))
    }

    /// An ended run's last lease: disabled, and it lapses a second after it reaches Gateway, so the phone reads the
    /// session offline at once instead of "Remote control off". Gateway refuses an expiry it finds already past: a
    /// slow trip gets one more try, a few seconds later.
    pub(super) async fn end_control(&self, thread: &str) -> Result<()> {
        match self.put_lease(thread, false, |clock, now| clock.end(now)).await? {
            Err(ClientError::Core(core)) if core.status == 400 => self
                .put_lease(thread, false, |clock, now| clock.end(now) + END_LEASE_UNSURE_MS)
                .await?
                .map_err(|error| lease_refusal(&error)),
            done => done.map_err(|error| lease_refusal(&error)),
        }
    }

    /// Signs and sends one lease, its expiry from `expires(clock, now)` just before it is sent, and keeps Gateway's
    /// clock from the answer. The outer error is this computer's; the inner one is Gateway's answer.
    ///
    /// A recent verification names this device (`me`), as for a claim or a result. When this computer's own trust does
    /// not verify, the lease says disabled, so the phone reads "Remote control off" and not "offline". That lease is
    /// signed by this device's own key for its listed id, and turns nothing on: an enabled lease always needs a
    /// verified directory.
    async fn put_lease(
        &self,
        thread: &str,
        enabled: bool,
        expires: impl FnOnce(&Clock, i64) -> i64,
    ) -> Result<std::result::Result<(), ClientError>> {
        thread_path(thread)?;
        let (runner, enabled) = match self.me().await {
            Ok(me) => (me, enabled),
            Err(error) => match self.own_device_id().await {
                Ok(id) => (id, false),
                Err(_) => return Err(error),
            },
        };
        let sent = crate::now_ms();
        let expires_at = expires(&self.clock, sent);
        let message = format!("nexus-code-control-v1\n{thread}\n{runner}\n{enabled}\n{expires_at}");
        let answer = self
            .client
            .put(
                &format!("/v1/threads/{thread}/control"),
                json!({
                    "runnerDeviceId":runner,"enabled":enabled,"expiresAt":expires_at,
                    "signature":e2e::b64u(&self.device.sign(&message)),
                }),
            )
            .await;
        match &answer {
            Ok(answer) => self.clock.record(answer, sent, crate::now_ms()),
            // Gateway refuses an expiry it can't accept as malformed: the next lease reads its clock again first.
            Err(ClientError::Core(core)) if core.status == 400 => self.clock.current.store(false, Ordering::SeqCst),
            Err(_) => {}
        }
        Ok(answer.map(|_| ()))
    }

    /// Reads this computer's inbox: every thread's commands, opened or refused ([`open_listed`]).
    pub(super) async fn read_control(&self) -> Result<Inbox> {
        let (trusted, answer) = self
            .directory_and(|me| format!("/v1/devices/{me}/code-commands"))
            .await?;
        open_listed(
            &answer.map_err(|error| refusal(&error))?,
            &trusted,
            &self.device,
            self.clock.now(),
        )
    }

    /// The directory, verified again, and the answer to `GET path(me)`. With this device's id known, both are read at
    /// once. The commands are still checked against the new directory, and read again if this device's id changed.
    /// Only a holder admitted here may send a command: one that waits for the person's answer, or that they refused
    /// here, is an unknown sender (`only_admitted`).
    async fn directory_and(
        &self,
        path: impl Fn(&str) -> String,
    ) -> Result<(Trusted, std::result::Result<Value, ClientError>)> {
        let Some(known) = self.known_me() else {
            let trusted = self.admitted_directory().await?;
            let answer = self.client.get(&path(&trusted.me.id)).await;
            return Ok((trusted, answer));
        };
        let early = path(&known);
        let (trusted, answer) = tokio::join!(self.admitted_directory(), self.client.get(&early));
        let trusted = trusted?;
        if trusted.me.id == known {
            return Ok((trusted, answer));
        }
        let answer = self.client.get(&path(&trusted.me.id)).await;
        Ok((trusted, answer))
    }

    /// The device inbox: every thread's commands for this computer, checked against `trusted`.
    async fn read_inbox(&self, trusted: &Trusted) -> Result<Inbox> {
        let answer = self
            .client
            .get(&format!("/v1/devices/{}/code-commands", trusted.me.id))
            .await
            .map_err(|error| refusal(&error))?;
        open_listed(&answer, trusted, &self.device, self.clock.now())
    }

    /// One thread's commands for this computer (`GET /v1/threads/{thread}/commands`), opened or refused. Other threads'
    /// commands cannot fill this read. An older Gateway that answers 404 gets the device inbox, kept to `thread`.
    pub(super) async fn read_thread_control(&self, thread: &str) -> Result<Inbox> {
        thread_path(thread)?;
        let (trusted, answer) = self
            .directory_and(|me| format!("/v1/threads/{thread}/commands?runnerDeviceId={}", query_value(me)))
            .await?;
        match answer {
            Ok(answer) => open_listed(&answer, &trusted, &self.device, self.clock.now()),
            Err(error) if not_found(&error) => {
                let mut inbox = self.read_inbox(&trusted).await?;
                inbox.commands.retain(|command| command.thread_id == thread);
                inbox.refused.retain(|refused| refused.thread_id == thread);
                Ok(inbox)
            }
            Err(error) => Err(refusal(&error)),
        }
    }

    pub(super) async fn claim_control(&self, thread: &str, id: &str) -> Result<bool> {
        thread_path(thread)?;
        thread_path(id)?;
        // The read that listed this command verified the directory a moment ago.
        let me = self.me().await?;
        let message = format!("nexus-code-command-claim-v1\n{thread}\n{id}\n{me}");
        let answer = self
            .client
            .post(
                &format!("/v1/threads/{thread}/commands/{id}/claim"),
                json!({
                    "runnerDeviceId":me,"signature":e2e::b64u(&self.device.sign(&message)),
                }),
            )
            .await
            .map_err(|error| refusal(&error))?;
        let claimed = answer.get("claimed").and_then(Value::as_bool).ok_or(INVALID_ANSWER)?;
        Ok(claimed || held_by(&answer, &me))
    }

    pub(super) async fn finish_control(&self, thread: &str, id: &str, completed: bool) -> Result<()> {
        thread_path(thread)?;
        thread_path(id)?;
        let me = self.me().await?;
        let state = if completed { "completed" } else { "rejected" };
        let message = format!("nexus-code-command-result-v1\n{thread}\n{id}\n{me}\n{state}");
        match self
            .client
            .post(
                &format!("/v1/threads/{thread}/commands/{id}/result"),
                json!({
                    "runnerDeviceId":me,"state":state,"signature":e2e::b64u(&self.device.sign(&message)),
                }),
            )
            .await
        {
            Ok(_) => Ok(()),
            // The target cannot accept this receipt again. Retire delivery only: the local command-id
            // reservation remains, and Gateway's action outcome is neither replaced nor fabricated.
            Err(error) if receipt_target_gone(&error) => Ok(()),
            Err(error) => Err(refusal(&error)),
        }
    }

    /// Follows `GET /v1/computers/stream`. Notifies `wakes.commands` when a command is queued for this computer, and
    /// `wakes.sessions` when a local session has an input for it ([`Live`]). Both once when the stream opens: what was
    /// queued while it was closed is not announced again. The event says only that a queue changed: the loops read and
    /// verify it as before.
    pub(super) async fn watch_control(&self, wakes: &Wakes) -> Result<()> {
        let trusted = self.directory().await?;
        let accept = [("accept".to_string(), "text/event-stream".to_string())];
        let (status, headers, body) = self
            .client
            .stream(nexus_client::Method::GET, "/v1/computers/stream", &accept, None)
            .await
            .map_err(|error| refusal(&error))?;
        let events = headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("content-type") && value.contains("text/event-stream"));
        if !(200..300).contains(&status) || !events {
            return Err(format!(
                "phone control: Gateway refused the live command stream ({status})"
            ));
        }
        wakes.commands.notify_one();
        wakes.sessions.notify_one();
        let mut body = std::pin::pin!(body);
        let mut buffer = Vec::new();
        while let Some(chunk) = futures::StreamExt::next(&mut body).await {
            buffer.extend_from_slice(&chunk.map_err(|error| refusal(&error))?);
            while let Some(at) = buffer.windows(2).position(|pair| pair == b"\n\n") {
                let block: Vec<u8> = buffer.drain(..at + 2).collect();
                match event_for(&String::from_utf8_lossy(&block), &trusted.me.id) {
                    Some(Live::Command) => wakes.commands.notify_one(),
                    Some(Live::Session) => wakes.sessions.notify_one(),
                    None => {}
                }
            }
            // Gateway's events are a few hundred bytes: a longer one is not Gateway's.
            if buffer.len() > MAX_EVENT_BYTES {
                return Err(INVALID_ANSWER.into());
            }
        }
        Ok(())
    }
}

/// Whether a claim answer of `claimed: false` names a command this computer already holds: claimed by `runner` with no
/// result yet. That is this computer's own earlier claim, whose answer was lost. The local reservation still keeps it
/// from running twice.
fn held_by(answer: &Value, runner: &str) -> bool {
    let command = &answer["command"];
    command["state"] == "claimed" && command["runnerDeviceId"] == runner
}

/// The longest server-sent event the live command stream may hold.
const MAX_EVENT_BYTES: usize = 16 * 1024;

/// What one server-sent event of `GET /v1/computers/stream` says for this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Live {
    /// A command was queued for it.
    Command,
    /// A local session of the person has an input that waits (`session`, `{computerId, sessionId}`). Its computer id
    /// is not the device id, so the local-children pass reads its own queue on each one.
    Session,
}

/// What one server-sent event says for computer `runner`; None for an event that is not for it.
fn event_for(block: &str, runner: &str) -> Option<Live> {
    let mut kind = None;
    let mut data = String::new();
    for line in block.lines() {
        if let Some(value) = line.strip_prefix("event:") {
            kind = Some(value.trim());
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push_str(value.trim_start());
        }
    }
    let event = serde_json::from_str::<Value>(&data).ok()?;
    match kind? {
        "command" if event["runnerDeviceId"] == runner && event["state"] == "queued" => Some(Live::Command),
        "session" if event["computerId"].is_string() => Some(Live::Session),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::trust::Holder;

    #[test]
    fn a_phone_command_sealed_by_the_typescript_kit_opens_on_the_rust_runner() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/phone-command.json")).expect("fixture");
        let secret: [u8; 64] = bytes(fixture["runnerSecret"].as_str().expect("secret"))
            .expect("base64")
            .try_into()
            .expect("64 bytes");
        let runner = DeviceKey::from_secret_bytes(&secret);
        let listed: Vec<super::super::super::trust::Listed> =
            serde_json::from_value(fixture["devices"].clone()).expect("directory");
        let me = Keys {
            encryption: runner.encryption_key(),
            signing: Some(runner.signing_key()),
        };
        let trusted =
            super::super::super::trust::verify(&listed, &me, &mut super::super::super::trust::confirmed(&listed, &me))
                .expect("approval chain");
        let mut wire = fixture["command"].clone();
        wire["threadId"] = fixture["threadId"].clone();
        wire["state"] = json!("queued");
        let envelope: Envelope = serde_json::from_value(wire).expect("envelope");
        let thread = fixture["threadId"].as_str().expect("thread");
        let now = fixture["now"].as_i64().expect("now");
        let opened = open_command(thread, envelope.clone(), &trusted, &runner, now).expect("kit command opens");
        assert!(matches!(opened.action,Action::Send{text} if text=="Fix the retry race in decoder.py"));
        let mut altered = envelope;
        altered.runner_device_id = "other".into();
        assert!(open_command(thread, altered, &trusted, &runner, now).is_err());
    }
    use super::*;

    #[test]
    fn only_a_command_queued_for_this_computer_wakes_the_loop() {
        let event = |kind: &str, runner: &str, state: &str| {
            format!(
                "event: {kind}\ndata: {}\n\n",
                json!({"threadId":"t","id":"c","runnerDeviceId":runner,"state":state})
            )
        };
        assert_eq!(
            event_for(&event("command", "dev_me", "queued"), "dev_me"),
            Some(Live::Command)
        );
        assert_eq!(event_for(&event("command", "dev_other", "queued"), "dev_me"), None);
        assert_eq!(event_for(&event("command", "dev_me", "claimed"), "dev_me"), None);
        assert_eq!(event_for(&event("request", "dev_me", "queued"), "dev_me"), None);
        assert_eq!(event_for(": keep-alive\n\n", "dev_me"), None);
        assert_eq!(event_for("event: command\ndata: not json\n\n", "dev_me"), None);
    }

    #[test]
    fn a_local_session_event_wakes_the_local_children_pass() {
        let session = format!(
            "event: session\ndata: {}\n\n",
            json!({"computerId": "6f2c0e1a-0000-4000-8000-000000000001", "sessionId": "cs_1"})
        );
        assert_eq!(event_for(&session, "dev_me"), Some(Live::Session));
        assert_eq!(event_for("event: session\ndata: {}\n\n", "dev_me"), None);
    }

    #[test]
    fn a_lost_claim_answer_is_recognised_as_this_computers_own_claim() {
        let answer = |state: &str, runner: &str| json!({"claimed":false,"command":{"threadId":"t","id":"c","runnerDeviceId":runner,"state":state}});
        assert!(held_by(&answer("claimed", "dev_me"), "dev_me"));
        assert!(
            !held_by(&answer("claimed", "dev_other"), "dev_me"),
            "another runner's claim"
        );
        for state in ["completed", "rejected", "cancelled", "expired", "queued"] {
            assert!(!held_by(&answer(state, "dev_me"), "dev_me"), "{state}");
        }
        assert!(!held_by(&json!({"claimed":false}), "dev_me"));
    }

    #[test]
    fn only_known_permanent_result_errors_abandon_receipt_delivery() {
        let error = |status, code: &str| {
            ClientError::Core(Box::new(nexus_client::CoreError {
                status,
                message: "a redacted error".into(),
                code: Some(code.into()),
                interval: None,
                details: None,
            }))
        };
        for (status, code) in [
            (410, "thread_deleted"),
            (404, "thread_not_found"),
            (404, "code_command_not_found"),
            (409, "code_runner_changed"),
            (409, "code_command_not_claimed"),
        ] {
            assert!(receipt_target_gone(&error(status, code)), "{status} {code}");
        }
        for (status, code) in [
            (404, "not_found"),
            (401, "unauthorized"),
            (503, "unavailable"),
            (500, "code_command_not_found"),
            (401, "code_runner_changed"),
            (409, "invalid_signature"),
        ] {
            assert!(!receipt_target_gone(&error(status, code)), "{status} {code} must retry");
        }
        assert!(!receipt_target_gone(&ClientError::Transport(
            nexus_client::Transport::Unreachable("offline".into())
        )));
        // A lease for a thread Gateway no longer has ends the run's control; anything else is retried later.
        for (status, code) in [(410, "thread_deleted"), (410, "gone"), (404, "thread_not_found")] {
            assert_eq!(lease_refusal(&error(status, code)), THREAD_GONE, "{status} {code}");
        }
        for (status, code) in [(404, "not_found"), (429, "rate_limited"), (409, "code_runner_changed")] {
            assert_ne!(
                lease_refusal(&error(status, code)),
                THREAD_GONE,
                "{status} {code} must retry"
            );
        }
    }

    /// A v2 command waits up to a day and says when it was sent. A runner that reads only v1 (the v1 message)
    /// cannot verify it, and a version that does not match `waits` is refused.
    #[test]
    fn a_waiting_command_opens_only_as_v2_with_its_sending_time() {
        let runner = DeviceKey::generate();
        let phone = DeviceKey::generate();
        let holder = |id: &str, device: &DeviceKey| Holder {
            id: id.into(),
            keys: Keys {
                encryption: device.encryption_key(),
                signing: Some(device.signing_key()),
            },
        };
        let trusted = Trusted {
            me: holder("dev_runner", &runner),
            holders: vec![holder("dev_runner", &runner), holder("dev_phone", &phone)],
        };
        let thread = uuid::Uuid::new_v4().to_string();
        let now = 1_000;
        let day = WAIT_MS;
        let waiting = |payload: Value, expires_at: i64| {
            let mut envelope = command(&thread, &phone, &runner, payload);
            envelope.waits = true;
            envelope.expires_at = expires_at;
            envelope.signature = e2e::b64u(&phone.sign(&envelope.message()));
            envelope
        };
        let v2 = json!({"version":2,"threadId":thread,"sentAt":now - 5,"action":{"kind":"send","text":"Later"}});
        let opened = open_command(&thread, waiting(v2.clone(), now + day), &trusted, &runner, now).expect("opens");
        assert_eq!(opened.sent_at, Some(now - 5));
        assert!(matches!(opened.action, Action::Send { text } if text == "Later"));
        // Gateway never lists a cancelled command; if one were listed, it still would not open.
        let mut cancelled = waiting(v2.clone(), now + day);
        cancelled.state = "cancelled".into();
        assert!(
            open_command(&thread, cancelled, &trusted, &runner, now).is_err(),
            "a cancelled command never runs"
        );
        assert!(
            open_command(
                &thread,
                waiting(v2.clone(), now + day + CLOCK_SKEW_MS),
                &trusted,
                &runner,
                now
            )
            .is_ok(),
            "a day ahead by a phone clock 30 s fast, as Gateway accepts"
        );
        assert!(
            open_command(
                &thread,
                waiting(v2.clone(), now + day + CLOCK_SKEW_MS + 1),
                &trusted,
                &runner,
                now
            )
            .is_err(),
            "more than a day ahead"
        );
        // A runner from before the wait option verifies the v1 message, which the phone did not sign.
        let mut old = waiting(v2.clone(), now + 30_000);
        let v1 = old
            .message()
            .replacen("nexus-code-command-v2", "nexus-code-command-v1", 1);
        assert!(!e2e::verify(
            &phone.signing_key(),
            &v1,
            &bytes(&old.signature).expect("signature")
        ));
        old.waits = false;
        assert!(
            open_command(&thread, old, &trusted, &runner, now).is_err(),
            "waits is signed"
        );
        let v1_body = json!({"version":1,"threadId":thread,"action":{"kind":"send","text":"Later"}});
        assert!(
            open_command(&thread, waiting(v1_body, now + day), &trusted, &runner, now).is_err(),
            "a waiting command says when it was sent"
        );
        assert!(
            open_command(&thread, command(&thread, &phone, &runner, v2), &trusted, &runner, now).is_err(),
            "a v1 command has no sending time"
        );
    }

    fn command(thread: &str, sender: &DeviceKey, runner: &DeviceKey, payload: Value) -> Envelope {
        let id = uuid::Uuid::new_v4().to_string();
        let key = e2e::ContentKey::generate(0);
        let mut envelope = Envelope {
            id: id.clone(),
            thread_id: thread.into(),
            sender_device_id: "dev_phone".into(),
            runner_device_id: "dev_runner".into(),
            expires_at: 2000,
            locked_key: e2e::b64u(&key.lock_for(&id, "dev_runner", &runner.encryption_key()).expect("lock")),
            sealed: e2e::b64u(
                &key.seal_event(&id, 0, &serde_json::to_vec(&payload).expect("JSON"))
                    .expect("seal"),
            ),
            signature: String::new(),
            state: "queued".into(),
            waits: false,
        };
        envelope.signature = e2e::b64u(&sender.sign(&envelope.message()));
        envelope
    }

    #[test]
    fn only_a_fresh_signed_owner_command_for_this_thread_opens() {
        let runner = DeviceKey::generate();
        let phone = DeviceKey::generate();
        let stranger = DeviceKey::generate();
        let holder = |id: &str, device: &DeviceKey| Holder {
            id: id.into(),
            keys: Keys {
                encryption: device.encryption_key(),
                signing: Some(device.signing_key()),
            },
        };
        let trusted = Trusted {
            me: holder("dev_runner", &runner),
            holders: vec![holder("dev_runner", &runner), holder("dev_phone", &phone)],
        };
        let thread = uuid::Uuid::new_v4().to_string();
        let payload = json!({"version":1,"threadId":thread,"action":{"kind":"send","text":"Continue"}});
        let original = command(&thread, &phone, &runner, payload.clone());
        assert!(
            matches!(open_command(&thread,original.clone(),&trusted,&runner,1000).expect("opens").action,Action::Send{text} if text=="Continue")
        );
        assert!(
            open_command(&thread, original.clone(), &trusted, &runner, 2000).is_err(),
            "expired"
        );
        let mut tampered = original.clone();
        tampered.expires_at = 3000;
        assert!(
            open_command(&thread, tampered, &trusted, &runner, 1000).is_err(),
            "signed metadata"
        );
        let mut missing = trusted.clone();
        missing.holders.retain(|holder| holder.id != "dev_phone");
        assert!(
            open_command(&thread, original.clone(), &missing, &runner, 1000).is_err(),
            "revoked or untrusted"
        );
        assert!(
            open_command(
                &thread,
                command(&thread, &stranger, &runner, payload),
                &trusted,
                &runner,
                1000
            )
            .is_err(),
            "another person's key"
        );
        assert!(
            open_command(
                &thread,
                command(
                    &thread,
                    &phone,
                    &runner,
                    json!({"version":1,"threadId":"other","action":{"kind":"stop"}})
                ),
                &trusted,
                &runner,
                1000
            )
            .is_err(),
            "plaintext bound to thread"
        );
        assert!(
            open_command(
                &thread,
                command(
                    &thread,
                    &phone,
                    &runner,
                    json!({"version":1,"threadId":thread,"action":{"kind":"shell","command":"rm -rf"}})
                ),
                &trusted,
                &runner,
                1000
            )
            .is_err(),
            "only allowlisted actions"
        );
    }

    /// A command addressed here that does not open is refused with why, and says whether the person's own device signed
    /// it. One for another computer is dropped: it is never claimed.
    #[test]
    fn a_refused_command_says_why_and_whether_its_sender_verified() {
        let runner = DeviceKey::generate();
        let phone = DeviceKey::generate();
        let stranger = DeviceKey::generate();
        let holder = |id: &str, device: &DeviceKey| Holder {
            id: id.into(),
            keys: Keys {
                encryption: device.encryption_key(),
                signing: Some(device.signing_key()),
            },
        };
        let trusted = Trusted {
            me: holder("dev_runner", &runner),
            holders: vec![holder("dev_runner", &runner), holder("dev_phone", &phone)],
        };
        let thread = uuid::Uuid::new_v4().to_string();
        let now = 1_000;
        let outcome = |envelope: Envelope| match open_command(&thread, envelope, &trusted, &runner, now) {
            Ok(_) => "opened".to_string(),
            Err(Unopened::Misrouted) => "dropped".to_string(),
            Err(Unopened::Refused { reason, verified }) => format!("{reason:?} {verified}"),
        };
        let signed = |mut envelope: Envelope| {
            envelope.signature = e2e::b64u(&phone.sign(&envelope.message()));
            envelope
        };
        let stop = json!({"version":1,"threadId":thread,"action":{"kind":"stop"}});
        assert_eq!(outcome(command(&thread, &phone, &runner, stop.clone())), "opened");
        assert_eq!(
            outcome(command(&thread, &stranger, &runner, stop.clone())),
            "BadSignature false"
        );
        let mut unknown = command(&thread, &phone, &runner, stop.clone());
        unknown.sender_device_id = "dev_unknown".into();
        assert_eq!(outcome(unknown), "UnknownSender false");
        let mut expired = command(&thread, &phone, &runner, stop.clone());
        expired.expires_at = now;
        assert_eq!(outcome(signed(expired)), "Expired true");
        let mut ahead = command(&thread, &phone, &runner, stop.clone());
        ahead.expires_at = now + MAX_COMMAND_LIFE_MS + CLOCK_SKEW_MS + 1;
        assert_eq!(outcome(signed(ahead)), "ClockOff true");
        let shell = json!({"version":1,"threadId":thread,"action":{"kind":"shell","command":"rm -rf"}});
        assert_eq!(outcome(command(&thread, &phone, &runner, shell)), "InvalidAction true");
        let empty = json!({"version":1,"threadId":thread,"action":{"kind":"send","text":"  "}});
        assert_eq!(outcome(command(&thread, &phone, &runner, empty)), "InvalidAction true");
        let v2 = json!({"version":2,"threadId":thread,"sentAt":now,"action":{"kind":"stop"}});
        assert_eq!(outcome(command(&thread, &phone, &runner, v2)), "WrongVersion true");
        let mut garbled = command(&thread, &phone, &runner, stop.clone());
        garbled.sealed = e2e::b64u(b"not a sealed command");
        assert_eq!(outcome(signed(garbled)), "Unreadable true");
        let mut elsewhere = command(&thread, &phone, &runner, stop.clone());
        elsewhere.runner_device_id = "dev_other".into();
        assert_eq!(outcome(signed(elsewhere)), "dropped");
        let mut claimed = command(&thread, &phone, &runner, stop);
        claimed.state = "claimed".into();
        assert_eq!(outcome(claimed), "dropped");
    }

    #[test]
    fn this_computer_follows_gateways_clock_within_ten_minutes_and_reports_any_skew() {
        let clock = Clock::default();
        let near = |expected: i64| (clock.now() - expected).abs() < 1_000;
        assert_eq!(clock.skew(), None);
        assert!(near(crate::now_ms()), "this computer's clock before Gateway says");
        assert!(!clock.current.load(Ordering::SeqCst));
        let local = crate::now_ms();
        clock.record(&json!({"enabled":true,"serverTime":local + 120_000}), local, local);
        assert_eq!(clock.skew(), Some(120_000));
        assert!(near(crate::now_ms() + 120_000), "two minutes ahead, as Gateway is");
        assert!(clock.current.load(Ordering::SeqCst));
        // Half the round trip is taken as the way there.
        clock.record(&json!({"serverTime":local + 120_000}), local - 400, local);
        assert_eq!(clock.skew(), Some(120_200));
        clock.record(&json!({"serverTime":local - 60 * 60_000}), local, local);
        assert_eq!(clock.skew(), Some(-60 * 60_000), "reported");
        assert!(near(crate::now_ms()), "an hour off is not followed");
        // An older Gateway sends no `serverTime`: the last measurement stands.
        clock.record(&json!({"enabled":true}), local, local);
        assert_eq!(clock.skew(), Some(-60 * 60_000));
    }

    #[test]
    fn a_phone_clock_up_to_the_skew_ahead_still_opens_and_a_past_expiry_does_not() {
        let runner = DeviceKey::generate();
        let phone = DeviceKey::generate();
        let holder = |id: &str, device: &DeviceKey| Holder {
            id: id.into(),
            keys: Keys {
                encryption: device.encryption_key(),
                signing: Some(device.signing_key()),
            },
        };
        let trusted = Trusted {
            me: holder("dev_runner", &runner),
            holders: vec![holder("dev_runner", &runner), holder("dev_phone", &phone)],
        };
        let thread = uuid::Uuid::new_v4().to_string();
        let payload = json!({"version":1,"threadId":thread,"action":{"kind":"stop"}});
        let now = 1_000_000;
        let expiring = |expires_at: i64| {
            let mut envelope = command(&thread, &phone, &runner, payload.clone());
            envelope.expires_at = expires_at;
            envelope.signature = e2e::b64u(&phone.sign(&envelope.message()));
            envelope
        };
        let latest = now + MAX_COMMAND_LIFE_MS + CLOCK_SKEW_MS;
        assert!(
            open_command(&thread, expiring(latest), &trusted, &runner, now).is_ok(),
            "a phone clock 30 s ahead, as Gateway accepts"
        );
        assert!(
            open_command(&thread, expiring(latest + 1), &trusted, &runner, now).is_err(),
            "past the cap and the skew"
        );
        assert!(
            open_command(&thread, expiring(now), &trusted, &runner, now).is_err(),
            "already expired"
        );
        assert!(
            open_command(&thread, expiring(now - 1), &trusted, &runner, now).is_err(),
            "expired before now"
        );
    }

    /// Gateway takes a lease that expires after its own now, and at most 90 seconds ahead.
    fn gateway_takes(expires_at: i64, gateway_now: i64) -> bool {
        expires_at > gateway_now && expires_at <= gateway_now + 90_000
    }

    #[test]
    fn an_ended_run_s_last_lease_lapses_a_second_after_it_reaches_gateway_by_gateway_s_clock() {
        // This computer's clock runs 40 seconds behind Gateway's, and a trip takes 300 ms.
        let (behind, trip) = (40_000, 300);
        let sent = 1_000_000;
        let clock = Clock::default();
        clock.record(&json!({"serverTime": sent + behind + trip / 2}), sent, sent + trip);
        assert_eq!(clock.reading(), Some(Reading { offset: behind, trip }));
        let now = sent + 10_000;
        let end = clock.end(now);
        let arrives = now + behind + trip / 2;
        assert!(gateway_takes(end, arrives), "Gateway takes it");
        assert!(end - arrives <= END_LEASE_MS + trip, "and it lapses within a moment");
        // By this computer's clock alone, the lease would already be past for Gateway.
        assert!(!gateway_takes(Clock::default().end(now), arrives));

        // A clock that runs ahead: the lease is still in Gateway's future, and short.
        let ahead = Clock::default();
        ahead.record(&json!({"serverTime": sent - 25_000}), sent, sent);
        let end = ahead.end(now);
        assert!(gateway_takes(end, now - 25_000));
        assert!(end - (now - 25_000) <= END_LEASE_MS);
    }

    /// An ended run's last lease turns nothing on, so it follows an offset past the cap; leases and commands do not.
    #[test]
    fn the_end_lease_follows_any_offset_and_command_time_stays_capped() {
        let sent = crate::now_ms();
        let clock = Clock::default();
        clock.record(&json!({"serverTime": sent + 60 * 60_000}), sent, sent);
        assert_eq!(clock.end(sent), sent + 60 * 60_000 + END_LEASE_MS);
        assert!((clock.now() - crate::now_ms()).abs() < 1_000);
    }

    #[test]
    fn an_answer_without_gateway_s_clock_tells_none() {
        assert_eq!(Reading::of(&json!({"enabled": false}), 1, 2), None);
        assert_eq!(Reading::of(&json!({"serverTime": "soon"}), 1, 2), None);
        assert_eq!(Clock::default().end(1_000), 1_000 + END_LEASE_UNSURE_MS);
    }
}

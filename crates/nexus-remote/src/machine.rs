//! One remote machine, kept connected while the app runs (a private plan doc, sections 3 and 5).
//!
//! A [`Remote`] opens its [`Link`] (over SSH: install if needed, start if needed, read the token, `nexus-host proxy`),
//! says hello, and relays: [`Remote::call`] sends a `wb_*` call, and every event the host pushes goes to the [`Sink`].
//! When the connection drops (the laptop slept, the network changed, the host restarted) it reconnects, waiting 1, 2,
//! 4 … up to 30 seconds between tries, or at once when asked ([`Remote::reconnect`]).
//! [`Remote::start_manual`] instead waits for an explicit retry after a failure or dropped connection.
//!
//! **Catching up, exactly once.** The relay remembers, per session, the last event number (`seq`) it has delivered or
//! the transcript holds. Back after a drop, it reads each of those sessions' events after that
//! number before it passes on anything pushed live (the host subscribed the connection before its hello, so nothing
//! falls between the two), and it passes on a session's event only past the last number it holds. The webview sees
//! one gapless stream, as if nothing happened (nexus-host's tests/host.rs `Log` is the same rule).
//! When a read overtakes queued pushes, the queued row still retires its draft between the surrounding deltas.
//!
//! **Versions.** The hello carries the host's version and protocol. Another protocol: [`Status::NeedsUpdate`], and
//! nothing else works until [`Remote::update`] ("Update now"). The same protocol but another version ([`replaces`]): an idle host
//! (no session working or waiting, and no cloud machine setup running) is updated at once, silently; a busy one keeps
//! serving and the status says which version is waiting ([`Status::Connected`]'s `update`). A host kept only for its
//! setup is updated when the setup ends, before the session's first turn (`machine_setup.rs`). When this app's own version is not published, the host on
//! the machine stands in for it ([`crate::install`]) and is not replaced.
//!
//! **Errors that do not heal.** A try that fails for a reason waiting cannot fix (Gateway refused the sign-in, no host
//! build for this machine) stops the tries: the status is [`Status::Unreachable`] with `retry_in_secs` 0 until
//! [`Remote::reconnect`] or [`Remote::resume`] ("Try again"). Every other failure waits and tries again ([`heals`]).
//!
//! **Through Gateway.** A link may reach the host as a WebSocket already upgraded ([`Link::reach_host`],
//! [`crate::relay::RelayLink`]). The hello is the same; both ends ping, and the setup calls run before the status says
//! connected.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

// Tokio's clock: the real one, and in a test the paused one, so a wait can be stepped through.
use tokio::time::Instant;

use futures::future::BoxFuture;
use nexus_workbench::api::{HostInfo, PROTOCOL};
use nexus_workbench::draft_boundary::{DraftBoundary, DraftTarget};
use nexus_workbench::event::StoredEvent;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use crate::client::{self, Connection, HelloError, Pushed};
use crate::install::Installer;
use crate::{CallError, Duplex, Result};

/// A stream to a running host, and what keeps it open.
pub struct Opened {
    pub stream: Box<dyn Duplex>,
    pub token: String,
    /// The version this app installs there; None when the link installs nothing (a socket in tests), or when another
    /// host stands in for this app's unpublished version ([`crate::install::Ready::exact`]).
    pub version: Option<String>,
    /// Whether the installer protects the running host on a managed SSH connection.
    pub protects_running_version: bool,
    /// The `ssh … proxy` child: the stream ends when it is dropped (killed).
    pub keep: Option<tokio::process::Child>,
    /// The app's Gateway sign-in, said in the hello: only to the app's own service ([`crate::local`]).
    pub sign_in: Option<Value>,
}

/// A host reached through Gateway's relay: the WebSocket is already upgraded ([`crate::relay`]).
pub struct SocketOpened {
    pub socket: crate::relay::Socket,
    /// The hello's token: empty through Gateway, which checked the person already.
    pub token: String,
    /// Calls made after the hello and before [`Status::Connected`] (`host_provision`), in order. One that fails fails
    /// the try.
    pub setup: Vec<(String, Value)>,
}

/// How a link reached its host: a byte stream to upgrade, or a WebSocket.
pub enum Reached {
    Stream(Opened),
    Socket(SocketOpened),
}

/// Why a link could not reach its host, and whether waiting can fix it.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenError {
    pub message: String,
    /// False when only a person can fix it: the tries stop until "Try again".
    pub heals: bool,
}

impl From<String> for OpenError {
    fn from(message: String) -> OpenError {
        OpenError {
            heals: heals(&message),
            message,
        }
    }
}

/// Whether a link's error may go away by itself. No host build for the machine (no manifest entry for its system,
/// a download not found) does not; a lost network, a host that did not start yet and the rest may.
pub fn heals(error: &str) -> bool {
    let lower = error.to_lowercase();
    let unavailable = lower.contains("the nexus host") && lower.contains("is not available");
    let missing = lower.contains("404") || lower.contains("not found") || lower.contains("is not available for");
    !(lower.contains("has no linux") || lower.contains("the nexus host runs on linux") || (unavailable && missing))
}

/// How a [`Remote`] reaches its host.
pub trait Link: Send + Sync + 'static {
    /// Makes sure a host runs there and opens a stream to it.
    fn open(&self) -> BoxFuture<'_, Result<Opened>>;
    /// Replaces the running host with this app's version; its sessions stop as when the app quits.
    fn update(&self) -> BoxFuture<'_, Result<()>>;
    /// Whether the app brings a host of its own build ([`crate::install::Source::Local`]). That host then replaces
    /// every other version, also the internal host of its release line that [`replaces`] lets a release build keep.
    fn own_host(&self) -> bool {
        false
    }
    /// What a [`Remote`] calls: [`Link::open`] unless the link reaches its host another way (through Gateway).
    fn reach_host(&self) -> BoxFuture<'_, std::result::Result<Reached, OpenError>> {
        Box::pin(async move { self.open().await.map(Reached::Stream).map_err(OpenError::from) })
    }
}

/// Over the system `ssh`: [`Installer::ensure`], then `nexus-host proxy`.
pub struct SshLink {
    pub installer: Installer,
}

impl Link for SshLink {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        Box::pin(async move {
            let ready = self.installer.ensure().await?;
            let mut child = self.installer.proxy(&ready.dir)?;
            let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
                return Err("Could not talk to ssh.".into());
            };
            Ok(Opened {
                stream: Box::new(tokio::io::join(stdout, stdin)),
                token: ready.token,
                // A host that stands in for this app's unpublished version is not replaced: there is nothing to
                // replace it with, and a silent update would only restart it and connect again.
                version: ready.exact.then_some(ready.version),
                keep: Some(child),
                protects_running_version: self.installer.protects_running_version(),
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.installer.update().await.map(|_| ()) })
    }

    fn own_host(&self) -> bool {
        self.installer.source.is_own_host()
    }
}

/// Straight to a host's socket on this computer, with its token: the tests' link, and a host started by hand.
#[cfg(unix)]
pub struct SocketLink {
    pub socket: std::path::PathBuf,
    pub token: String,
}

#[cfg(unix)]
impl Link for SocketLink {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        Box::pin(async move {
            let stream = tokio::net::UnixStream::connect(&self.socket)
                .await
                .map_err(|e| format!("Could not reach the Nexus host: {e}"))?;
            Ok(Opened {
                stream: Box::new(stream),
                token: self.token.clone(),
                version: None,
                keep: None,
                protects_running_version: false,
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err("This host is not installed by the app.".to_string()) })
    }
}

/// Where the machine's connection is, for the sidebar ("Connecting…", "Connected", "Can't reach").
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    #[serde(rename_all = "camelCase")]
    Connecting {
        attempt: u32,
    },
    #[serde(rename_all = "camelCase")]
    Connected {
        host: HostInfo,
        /// The version this app would install, when the host runs another one and is busy (same protocol).
        update: Option<String>,
    },
    /// The host speaks another protocol: nothing works until "Update now".
    #[serde(rename_all = "camelCase")]
    NeedsUpdate {
        host: HostInfo,
        error: String,
    },
    Updating,
    #[serde(rename_all = "camelCase")]
    Unreachable {
        error: String,
        retry_in_secs: u64,
    },
    Closed,
}

/// Where the relay's events go: the app tags them with the machine and emits them to the webview.
pub trait Sink: Send + Sync + 'static {
    fn push(&self, push: &Pushed);
    fn status(&self, status: &Status);
    /// The relay finished replaying durable events for this connection.
    fn caught_up(&self, _remote: &Remote) {}

    /// Apply the draft boundary of a live row already read from the transcript.
    fn retire_draft(&self, thread: &str, target: DraftTarget<'_>);
}

/// `wb_*` commands about this computer's own window and settings. A window sends them to this computer even for a
/// remote session; a machine never gets them, as a backstop.
pub const LOCAL_ONLY: [&str; 8] = [
    "wb_viewing",
    "wb_notifications",
    "wb_notifications_set",
    "wb_path_notifications",
    "wb_path_notifications_set",
    "wb_pick_folder",
    // The person's hooks (Settings › Hooks): only this computer's settings.json sets one.
    "wb_hooks",
    "wb_hooks_set",
];

/// Whether `call` may go to a machine: a workbench command that is not about this computer.
pub fn relayable(call: &str) -> Result<()> {
    if !call.starts_with("wb_") {
        return Err(format!("{call} is not a workbench command."));
    }
    if LOCAL_ONLY.contains(&call) {
        return Err(format!("{call} is about this computer, not a machine."));
    }
    Ok(())
}

/// Whether an app that installs host `wanted` replaces a running host of version `running`: when they differ, except
/// that a release build (`0.10.0+abc`) keeps an internal build of its own release line (`0.10.0-internal.42+def`).
/// A release build and an employee's internal build of the same line then share the internal host instead of replacing
/// each other's whenever the server is idle. An internal app still replaces a release host, and builds of one kind still
/// replace each other, as before.
pub fn replaces(wanted: &str, running: &str) -> bool {
    if wanted == running {
        return false;
    }
    let release = |version: &str| version.split('+').next().unwrap_or(version).to_string();
    let (wanted, running) = (release(wanted), release(running));
    let plain = !wanted.contains('-');
    !(plain && running.split_once("-internal.").is_some_and(|(line, _)| line == wanted))
}

/// The waits between tries. The wait doubles from `first` after each failed try, up to `max`.
/// The doubling stops at [`connection_state::MAX_STEP`], so `max` must be at most `first × 2^MAX_STEP`.
/// Past that range, the longest wait is `first × 2^MAX_STEP`, and the wait never reaches `max`.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
    /// A connection that lasted this long starts the waits over.
    pub healthy: Duration,
}

impl Default for Backoff {
    fn default() -> Backoff {
        Backoff {
            first: Duration::from_secs(1),
            max: Duration::from_secs(crate::retry::MACHINE_RETRY_SECONDS),
            healthy: Duration::from_secs(60),
        }
    }
}

impl Backoff {
    /// The wait at a backoff step: `first × 2^step`, at most `max`.
    fn wait(&self, step: u8) -> Duration {
        self.first.saturating_mul(1 << step).min(self.max)
    }
}

use nexus_workbench::secret_files;
mod active_secrets;
pub mod connection_state;
mod transcript;

use connection_state::{Event, Mode, Phase, State, next};

pub(crate) use active_secrets::ActiveSecrets;
use active_secrets::refresh_secrets;
use transcript::{Delivery, Source, Transcript};

struct Inner {
    link: Arc<dyn Link>,
    sink: Arc<dyn Sink>,
    backoff: Backoff,
    /// Wait for an explicit reconnect after a failure or dropped connection.
    manual_retry: bool,
    current: Mutex<Option<Arc<Connection>>>,
    /// The status, when it last changed (a wait counts down from it), and whether it is a manual remote's failure that
    /// waiting can fix: the open view tries it again ([`Remote::retry_if_due`]).
    status: Mutex<(Status, Instant, bool)>,
    transcript: Mutex<Transcript>,
    wake: Notify,
    /// Held while connecting and while updating, so the two never overlap.
    busy: tokio::sync::Mutex<()>,
    closed: AtomicBool,
    /// Not connecting until [`Remote::resume`] ([`Remote::hold`]): a cloud machine asleep.
    held: AtomicBool,
    silent: Mutex<SilentUpdate>,
    /// The connection was dropped to replace the host: connect again at once.
    replacing: AtomicBool,
    /// A test holds it to stop `run` after a drop and before it publishes the retry.
    #[cfg(test)]
    drop_gate: tokio::sync::Mutex<()>,
}

/// How many times a silent update to one version may fail.
const SILENT_TRIES: u32 = 3;

/// How long to wait after a silent update that failed.
#[cfg(not(test))]
const SILENT_RETRY: Duration = Duration::from_secs(120);
#[cfg(test)]
const SILENT_RETRY: Duration = Duration::from_millis(50);

/// The silent updates of one remote, to the version this app wants. One that worked is never repeated: two apps that
/// bring different hosts to one machine would otherwise replace each other's for ever. One that failed is tried again
/// later, [`SILENT_TRIES`] times in all.
#[derive(Debug, Default)]
struct SilentUpdate {
    version: String,
    done: bool,
    failed: u32,
    last: Option<Instant>,
}

impl SilentUpdate {
    /// How long until an update to `wanted` may be tried. None: not any more.
    fn wait(&self, wanted: &str) -> Option<Duration> {
        if self.version != wanted {
            return Some(Duration::ZERO);
        }
        if self.done || self.failed >= SILENT_TRIES {
            return None;
        }
        let since = self.last.map(|last| last.elapsed()).unwrap_or(SILENT_RETRY);
        Some(SILENT_RETRY.saturating_sub(since))
    }

    fn ended(&mut self, wanted: &str, worked: bool) {
        if self.version != wanted {
            *self = SilentUpdate {
                version: wanted.to_string(),
                ..SilentUpdate::default()
            };
        }
        self.done = worked;
        self.failed += u32::from(!worked);
        self.last = Some(Instant::now());
    }
}

/// A remote machine's connection. Dropping it does not stop it: [`Remote::close`] does.
#[derive(Clone)]
pub struct Remote {
    inner: Arc<Inner>,
}

/// Why a try did not end connected.
enum Failure {
    NeedsUpdate {
        host: Box<HostInfo>,
        error: String,
    },
    /// Updated (or tried to): connect again at once.
    Again,
    Other(String),
    /// Waiting will not fix it: no more tries until "Try again".
    Stopped(String),
}

/// A newer protocol requires a newer Desktop when the connection keeps the running host.
fn hello_failure(error: HelloError, keeps_host: bool) -> Failure {
    match error {
        HelloError::Protocol { host, .. } if keeps_host && host.protocol > PROTOCOL => {
            Failure::Stopped("The Nexus host is still running. Update Desktop to connect to it.".into())
        }
        HelloError::Protocol { error, host } => Failure::NeedsUpdate { host, error },
        HelloError::Failed(error) => Failure::Other(error),
    }
}

/// What a kept host's replacement waits for.
struct Replace {
    /// Only the machine's setup keeps the host.
    setup_held: bool,
    wait: Duration,
}

struct Session {
    connection: Arc<Connection>,
    pushed: mpsc::UnboundedReceiver<Pushed>,
    host: HostInfo,
    update: Option<String>,
    /// The host is to be replaced once it is idle ([`setup::until_replaceable`]).
    replace: Option<Replace>,
    _keep: Option<tokio::process::Child>,
}

impl Remote {
    /// Starts connecting, and keeps at it until [`Remote::close`].
    pub fn start(link: Arc<dyn Link>, sink: Arc<dyn Sink>, backoff: Backoff) -> Remote {
        Self::start_with_retry(link, sink, backoff, false)
    }

    /// Connects once, then waits for [`Remote::reconnect`] after any failure or dropped connection.
    pub fn start_manual(link: Arc<dyn Link>, sink: Arc<dyn Sink>, backoff: Backoff) -> Remote {
        Self::start_with_retry(link, sink, backoff, true)
    }

    fn start_with_retry(link: Arc<dyn Link>, sink: Arc<dyn Sink>, backoff: Backoff, manual_retry: bool) -> Remote {
        let inner = Arc::new(Inner {
            link,
            sink,
            backoff,
            manual_retry,
            current: Mutex::new(None),
            status: Mutex::new((Status::Connecting { attempt: 1 }, Instant::now(), false)),
            transcript: Mutex::default(),
            wake: Notify::new(),
            busy: tokio::sync::Mutex::new(()),
            closed: AtomicBool::new(false),
            held: AtomicBool::new(false),
            silent: Mutex::new(SilentUpdate::default()),
            replacing: AtomicBool::new(false),
            #[cfg(test)]
            drop_gate: tokio::sync::Mutex::new(()),
        });
        nexus_task::spawn(run(inner.clone()));
        Remote { inner }
    }

    pub fn status(&self) -> Status {
        self.inner.status.lock().map(|s| s.0.clone()).unwrap_or(Status::Closed)
    }

    /// Where the connection stands as [`crate::retry::Retry`], with a wait counted down to now: "Can't reach the
    /// machine. Retrying in N s" reads N here.
    pub fn retry_state(&self) -> crate::retry::Retry {
        match self.inner.status.lock() {
            Ok(status) => retry_of(&status.0, status.1.elapsed(), status.2),
            Err(_) => crate::retry::Retry::Idle,
        }
    }

    /// For a remote started with [`Remote::start_manual`]: tries again once a failure that waiting can fix is
    /// [`crate::retry::MACHINE_RETRY_SECONDS`] old. The view that shows the machine calls it while it is open, so a
    /// machine nobody looks at is not dialled. Whether it tried.
    pub fn retry_if_due(&self) -> bool {
        let due = self.inner.status.lock().is_ok_and(|mut status| {
            let due = status.2 && status.1.elapsed() >= Duration::from_secs(crate::retry::MACHINE_RETRY_SECONDS);
            // One try per wait: the next failure starts the next wait.
            status.2 &= !due;
            due
        });
        if due {
            self.inner.wake.notify_one();
        }
        due
    }
}

/// `status` as [`crate::retry::Retry`], `waited` after it arrived. `view_wait`: a manual remote's failure that the open
/// view tries again ([`Remote::retry_if_due`]).
fn retry_of(status: &Status, waited: Duration, view_wait: bool) -> crate::retry::Retry {
    use crate::retry::Retry;
    match status {
        Status::Connecting { .. } | Status::Updating => Retry::Retrying,
        Status::Connected { .. } => Retry::Connected,
        Status::Unreachable { retry_in_secs: 0, .. } if view_wait => {
            Retry::Waiting(crate::retry::MACHINE_RETRY_SECONDS.saturating_sub(waited.as_secs()))
        }
        // Waiting cannot fix it: the person updates it, or presses Try again.
        Status::NeedsUpdate { .. } | Status::Unreachable { retry_in_secs: 0, .. } => Retry::GaveUp,
        Status::Unreachable { retry_in_secs, .. } => Retry::Waiting(retry_in_secs.saturating_sub(waited.as_secs())),
        Status::Closed => Retry::Idle,
    }
}

impl Remote {
    /// Whether session `thread` is one this relay carries: the webview read its events through it, or they arrived
    /// live. No call to the host: what the relay already knows.
    pub fn holds(&self, thread: &str) -> bool {
        self.inner
            .transcript
            .lock()
            .is_ok_and(|transcript| transcript.holds(thread))
    }

    fn connection(&self) -> Option<Arc<Connection>> {
        if self.is_held() {
            return None;
        }
        self.inner
            .current
            .lock()
            .ok()?
            .clone()
            .filter(|connection| connection.is_open())
    }

    /// A `wb_*` call (or `host_status`) on the host. Fails at once while not connected ([`CallError::NotSent`]).
    pub async fn call(&self, call: &str, args: Value) -> std::result::Result<Value, CallError> {
        self.call_if_current(call, args, || true).await
    }

    /// Ask the host to resend its current drafts without marking any transcript events as read.
    pub async fn refresh_reply_if_current(
        &self,
        thread: &str,
        current: impl FnOnce() -> bool,
    ) -> std::result::Result<(), CallError> {
        let connection = self.connection_if_current(current)?;
        Self::reply_refresh_page(&connection, thread).await?;
        Ok(())
    }

    /// Rearm publication and check which drafts still exist. Unknown snapshots leave pending drafts alone.
    pub async fn refresh_and_read_drafts_if_current(
        &self,
        thread: &str,
        current: impl Fn() -> bool,
    ) -> std::result::Result<Option<Vec<nexus_workbench::stream_snapshot::Message>>, CallError> {
        let connection = self.connection_if_current(&current)?;
        let page = Self::reply_refresh_page(&connection, thread).await?;
        if !current() {
            return Ok(None);
        }
        let after = page["events"]
            .as_array()
            .and_then(|events| events.last())
            .and_then(|event| event["seq"].as_i64())
            .unwrap_or(0);
        let mut cut = connection
            .call("wb_thread_stream", json!({ "threadId": thread, "afterSeq": after }))
            .await?;
        if cut["more"].as_bool() != Some(false) {
            return Ok(None);
        }
        serde_json::from_value(cut["messages"].take())
            .map(Some)
            .map_err(|error| CallError::Refused(format!("Could not read current reply drafts: {error}")))
    }

    async fn reply_refresh_page(connection: &Connection, thread: &str) -> std::result::Result<Value, CallError> {
        connection
            .call("wb_thread_page", json!({ "threadId": thread, "limit": 1 }))
            .await
    }

    fn connection_if_current(&self, current: impl FnOnce() -> bool) -> std::result::Result<Arc<Connection>, CallError> {
        let connection = self.connection().ok_or_else(|| {
            CallError::NotSent(match self.status() {
                Status::NeedsUpdate { .. } => "This machine runs an older Nexus host: update it first.".to_string(),
                Status::Updating => "The Nexus host on this machine is updating.".to_string(),
                Status::Unreachable { error, .. } => format!("Can't reach this machine: {error}"),
                _ => "Not connected to this machine yet.".to_string(),
            })
        })?;
        if !current() {
            return Err(CallError::NotSent(
                "This command's original source authority expired.".into(),
            ));
        }
        Ok(connection)
    }

    /// Verify the caller's authority after capturing the connection the request would use.
    pub async fn call_if_current(
        &self,
        call: &str,
        args: Value,
        current: impl FnOnce() -> bool,
    ) -> std::result::Result<Value, CallError> {
        let connection = self.connection_if_current(current)?;
        if call == "host_sign_in" {
            connection.active.clear();
        }
        connection.call(call, args).await
    }

    /// Advance catch-up after applying a page. Record its first and last sequence numbers.
    pub fn note_transcript_read(&self, thread: &str, rows: Option<(i64, i64)>) {
        if let Ok(mut transcript) = self.inner.transcript.lock() {
            transcript.read_page(thread, rows);
        }
    }

    /// Whether the host runs sessions now, from its `host_status`; None when it did not say (not connected, or no
    /// answer). The app's background service is asked before an update restarts the app, and before it is replaced.
    pub async fn sessions_running(&self) -> Option<bool> {
        self.call("host_status", Value::Null)
            .await
            .ok()
            .and_then(|status| status.get("sessions").and_then(Value::as_array).map(|s| !s.is_empty()))
    }

    /// Connect again now (after the laptop wakes, or the person asks), dropping a connection that may be stale.
    pub fn reconnect(&self) {
        self.drop_connection();
        self.inner.wake.notify_one();
    }

    /// Cuts the connection as a lost network would; the relay reconnects and catches up.
    pub fn drop_connection(&self) {
        let current = self.inner.current.lock().ok().and_then(|mut c| c.take());
        if let Some(connection) = current {
            connection.abort();
        }
    }

    /// "Update now": stops the host's sessions (as quitting the app does), installs and starts this app's version,
    /// and reconnects.
    pub async fn update(&self) -> Result<()> {
        let _busy = self.inner.busy.lock().await;
        if self.is_held() {
            return Err("The connection is paused.".into());
        }
        self.inner.set_status(Status::Updating);
        self.drop_connection();
        let updated = self.inner.link.update().await;
        self.inner.wake.notify_one();
        updated
    }

    /// Stops connecting, without forgetting anything: the connection is dropped, no new one is tried, and the status is
    /// [`Status::Closed`] until [`Remote::resume`]. For a cloud machine put to sleep, whose link would otherwise wake
    /// it again on the next try. What the webview holds of each session is kept, so a resume catches up as after any
    /// drop.
    pub fn hold(&self) {
        self.inner.held.store(true, Ordering::SeqCst);
        self.drop_connection();
        self.inner.set_status(Status::Closed);
        self.inner.wake.notify_one();
    }

    /// After holding the relay, wait for any connection or update already opening the link to finish.
    pub async fn wait_for_link(&self) {
        let _busy = self.inner.busy.lock().await;
    }

    /// Connects again after [`Remote::hold`], at once.
    pub fn resume(&self) {
        if self.is_held() {
            self.inner.set_status(Status::Connecting { attempt: 1 });
        }
        self.inner.held.store(false, Ordering::SeqCst);
        self.inner.wake.notify_one();
    }

    /// Whether it is held ([`Remote::hold`]).
    pub fn is_held(&self) -> bool {
        self.inner.held.load(Ordering::SeqCst)
    }

    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// Whether both handles refer to the same relay, across connection attempts.
    pub fn same_relay(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Stops for good: the connection is dropped (the host and its sessions keep running).
    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.drop_connection();
        self.inner.wake.notify_one();
        self.inner.set_status(Status::Closed);
    }
}

impl Inner {
    fn set_status(&self, status: Status) {
        self.set_status_with(status, false);
    }

    fn set_status_with(&self, status: Status, view_wait: bool) {
        self.write_status(status, view_wait, false);
    }

    /// Writes `status` only while the status is `Connected`: a drop publishes its retry this way.
    /// Hold, update and close set their own status before they end the connection, and that status stays.
    fn replace_connected(&self, status: Status, view_wait: bool) {
        self.write_status(status, view_wait, true);
    }

    /// Checks and writes the status under one lock, then tells the sink after the lock is released.
    fn write_status(&self, status: Status, view_wait: bool, only_over_connected: bool) {
        if self.closed.load(Ordering::SeqCst) && status != Status::Closed {
            return;
        }
        if let Ok(mut current) = self.status.lock() {
            if only_over_connected && !matches!(current.0, Status::Connected { .. }) {
                return;
            }
            if current.0 == status {
                current.2 = view_wait;
                return;
            }
            *current = (status.clone(), Instant::now(), view_wait);
        }
        self.sink.status(&status);
    }

    fn hold_current(&self, connection: &Connection) -> Option<MutexGuard<'_, Option<Arc<Connection>>>> {
        let current = self.current.lock().ok()?;
        if self.held.load(Ordering::SeqCst)
            || !current
                .as_deref()
                .is_some_and(|current| std::ptr::eq(current, connection))
        {
            return None;
        }
        Some(current)
    }

    fn current_connection(&self, connection: &Connection) -> bool {
        self.hold_current(connection).is_some()
    }

    fn deliver(&self, push: Pushed, source: Source) {
        if push.event == "wb:event"
            && let (Some(thread), Some(seq)) = (
                push.payload.get("threadId").and_then(Value::as_str),
                push.payload.get("seq").and_then(Value::as_i64),
            )
        {
            let Ok(mut transcript) = self.transcript.lock() else {
                return;
            };
            let delivery = transcript.observe(thread, seq, source);
            drop(transcript);
            match delivery {
                Delivery::Push => {}
                Delivery::Retire => {
                    if let Ok(row) = serde_json::from_value::<StoredEvent>(push.payload.clone())
                        && let Some(boundary) = DraftBoundary::of(&row.event)
                    {
                        self.sink.retire_draft(thread, boundary.target);
                    }
                    return;
                }
                Delivery::Skip => return,
            }
        }
        self.sink.push(&push);
    }

    async fn connect(&self) -> std::result::Result<Session, Failure> {
        let opened = match self.link.reach_host().await {
            Ok(Reached::Stream(opened)) => opened,
            Ok(Reached::Socket(opened)) => return self.connect_socket(opened).await,
            Err(OpenError { message, heals: true }) => return Err(Failure::Other(message)),
            Err(OpenError { message, heals: false }) => return Err(Failure::Stopped(message)),
        };
        let (connection, host, pushed) = match client::open(opened.stream, &opened.token, opened.sign_in.as_ref()).await
        {
            Ok(open) => open,
            Err(error) => {
                let keeps_host = opened.protects_running_version && opened.version.is_none();
                return Err(hello_failure(error, keeps_host));
            }
        };
        let mut update = None;
        let mut replace = None;
        if let Some(wanted) = opened.version.filter(|wanted| match self.link.own_host() {
            true => *wanted != host.version,
            false => replaces(wanted, &host.version),
        }) {
            let wait = self.silent.lock().ok().and_then(|silent| silent.wait(&wanted));
            let idle = setup::idle(&connection).await;
            // The machine's own setup runs with no session open: stopping the host would cut it off.
            let setup_held = idle && setup::setup_running(&connection).await;
            if idle && !setup_held && wait == Some(Duration::ZERO) && setup::reserve(&connection, &host.features).await
            {
                drop(connection);
                self.set_status(Status::Updating);
                let updated = self.link.update().await;
                if let Err(error) = &updated {
                    eprintln!("nexus-remote: silent update to {wanted} failed: {error}");
                }
                if let Ok(mut silent) = self.silent.lock() {
                    silent.ended(&wanted, updated.is_ok());
                }
                return Err(Failure::Again);
            }
            replace = wait.map(|wait| Replace { setup_held, wait });
            update = Some(wanted);
        }
        Ok(Session {
            connection: Arc::new(connection),
            pushed,
            host,
            update,
            replace,
            _keep: opened.keep,
        })
    }

    /// A host through Gateway: the hello, then the setup calls. Its version is the machine image's, so no update.
    async fn connect_socket(&self, opened: SocketOpened) -> std::result::Result<Session, Failure> {
        let (connection, host, pushed) = match client::open_socket(opened.socket, &opened.token, None, true).await {
            Ok(open) => open,
            Err(error) => return Err(hello_failure(error, true)),
        };
        for (call, args) in opened.setup {
            if let Err(error) = connection.call(&call, args).await {
                return Err(Failure::Other(format!("The machine's setup failed: {error}")));
            }
        }
        Ok(Session {
            connection: Arc::new(connection),
            pushed,
            host,
            update: None,
            replace: None,
            _keep: None,
        })
    }

    /// Every session the webview holds, read past its last event, before anything live.
    async fn catch_up(&self, connection: &Connection) {
        let held: Vec<(String, i64)> = self
            .transcript
            .lock()
            .map(|transcript| transcript.cursors())
            .unwrap_or_default();
        for (thread, after) in held {
            let answer = connection
                .call("wb_thread_events", json!({ "threadId": thread, "afterSeq": after }))
                .await;
            if !self.current_connection(connection) {
                return;
            }
            match answer {
                Ok(Value::Array(events)) => {
                    for event in events {
                        self.deliver(
                            Pushed {
                                event: "wb:event".into(),
                                payload: event,
                            },
                            Source::CatchUp,
                        );
                    }
                }
                Ok(_) => {}
                Err(_) if !connection.is_open() => return,
                // Deleted while away, say: nothing to catch up.
                Err(_) => {
                    if let Ok(mut transcript) = self.transcript.lock() {
                        transcript.forget(&thread);
                    }
                }
            }
        }
    }
}

async fn run(inner: Arc<Inner>) {
    let mode = if inner.manual_retry {
        Mode::Manual
    } else {
        Mode::Automatic
    };
    let mut state = State::start(mode);
    let mut attempt = 0u32;
    loop {
        if inner.closed.load(Ordering::SeqCst) {
            return;
        }
        if inner.held.load(Ordering::SeqCst) {
            state = next(state, Event::Hold);
            inner.set_status(Status::Closed);
            inner.wake.notified().await;
            state = next(state, Event::Resume);
            attempt = 0;
            continue;
        }
        debug_assert_eq!(state.phase, Phase::Connecting);
        attempt += 1;
        let busy = inner.busy.lock().await;
        if inner.held.load(Ordering::SeqCst) || inner.closed.load(Ordering::SeqCst) {
            continue;
        }
        inner.set_status(Status::Connecting { attempt });
        let (tried, busy) = match inner.connect().await {
            Ok(session) => (Ok(session), Some(busy)),
            Err(error) => {
                drop(busy);
                (Err(error), None)
            }
        };
        match tried {
            Ok(mut session) => {
                let started = Instant::now();
                if let Ok(mut current) = inner.current.lock() {
                    // Reset the queue cursor before a page can use this connection.
                    if let Ok(mut transcript) = inner.transcript.lock() {
                        transcript.begin_connection();
                    }
                    *current = Some(session.connection.clone());
                }
                if inner.closed.load(Ordering::SeqCst) {
                    session.connection.abort();
                    return;
                }
                // Held while the link was opening: the connection is not used.
                if inner.held.load(Ordering::SeqCst) {
                    session.connection.abort();
                    if let Ok(mut current) = inner.current.lock() {
                        *current = None;
                    }
                    continue;
                }
                state = next(state, Event::Connected);
                inner.set_status(Status::Connected {
                    host: session.host.clone(),
                    update: session.update.clone(),
                });
                // A paused link stays busy until the old connection is installed or discarded.
                drop(busy);
                if let Some(Replace { setup_held, wait }) = session.replace {
                    let (inner, connection) = (inner.clone(), session.connection.clone());
                    nexus_task::spawn(async move {
                        if setup::until_replaceable(&connection, setup_held, wait).await {
                            inner.replacing.store(true, Ordering::SeqCst);
                            connection.abort();
                        }
                    });
                }
                let active = session.host.features.iter().any(|f| f == secret_files::ACTIVE_FEATURE);
                if active {
                    refresh_secrets(&inner, &session.connection);
                }
                inner.catch_up(&session.connection).await;
                if inner.current_connection(&session.connection) && session.connection.is_open() {
                    inner.sink.caught_up(&Remote { inner: inner.clone() });
                }
                while let Some(push) = session.pushed.recv().await {
                    if !inner.current_connection(&session.connection) {
                        break;
                    }
                    if push.event == secret_files::CHANGED {
                        if active {
                            refresh_secrets(&inner, &session.connection);
                        }
                        continue;
                    }
                    inner.deliver(push, Source::Wire);
                }
                if let Ok(mut current) = inner.current.lock()
                    && current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &session.connection))
                {
                    *current = None;
                }
                #[cfg(test)]
                drop(inner.drop_gate.lock().await);
                let ended = if inner.replacing.swap(false, Ordering::SeqCst) {
                    Event::Replaced
                } else {
                    Event::Dropped {
                        lasted: started.elapsed() >= inner.backoff.healthy,
                    }
                };
                // An early drop waits, like a failed try.
                // Otherwise a host that drops at once costs a full ensure over ssh in a tight loop.
                state = next(state, ended);
                if state.phase != Phase::Waiting {
                    attempt = 0;
                }
                let error = match state.mode {
                    Mode::Manual => "The connection to this computer closed. Click Retry to reconnect.",
                    Mode::Automatic => "The connection to this computer closed.",
                };
                show_unreachable(&inner, state, error.into(), true);
            }
            Err(Failure::Again) => {}
            Err(Failure::NeedsUpdate { host, error }) => {
                state = next(state, Event::OtherProtocol);
                inner.set_status(Status::NeedsUpdate { host: *host, error });
            }
            // Held while the link was opening (it may have failed because of it): no error to show.
            Err(Failure::Other(_) | Failure::Stopped(_)) if inner.held.load(Ordering::SeqCst) => {}
            Err(Failure::Stopped(error)) => {
                state = next(state, Event::Failed { heals: false });
                show_unreachable(&inner, state, error, false);
                attempt = 0;
            }
            Err(Failure::Other(error)) => {
                state = next(state, Event::Failed { heals: true });
                show_unreachable(&inner, state, error, false);
                if state.phase != Phase::Waiting {
                    attempt = 0;
                }
            }
        }
        state = wait_in_phase(&inner, state).await;
    }
}

/// Writes the `Unreachable` status of a phase that waits after a failure or a drop. Other phases keep their status.
/// After a drop, it replaces only `Connected`: hold, update and close set their own status before they end the
/// connection, and that status stays.
fn show_unreachable(inner: &Inner, state: State, error: String, after_drop: bool) {
    let (retry_in_secs, view_wait) = match state.phase {
        Phase::Waiting => (inner.backoff.wait(state.step).as_secs().max(1), false),
        // A manual remote's failure that waiting can fix: the open view tries again ([`Remote::retry_if_due`]).
        Phase::AskRetry => (0, true),
        Phase::GaveUp => (0, false),
        Phase::Connecting | Phase::Connected | Phase::NeedsUpdate | Phase::Updating | Phase::Held | Phase::Closed => {
            return;
        }
    };
    let status = Status::Unreachable { error, retry_in_secs };
    if after_drop {
        inner.replace_connected(status, view_wait);
    } else {
        inner.set_status_with(status, view_wait);
    }
}

/// Waits as the phase says, and gives the state after the wait.
/// `Waiting` waits for the backoff or a wake. A phase that waits for the person or the app waits for a wake.
async fn wait_in_phase(inner: &Inner, state: State) -> State {
    match state.phase {
        Phase::Waiting => {
            tokio::select! {
                _ = tokio::time::sleep(inner.backoff.wait(state.step)) => {}
                _ = inner.wake.notified() => {}
            }
            next(state, Event::WaitOver)
        }
        Phase::AskRetry | Phase::GaveUp | Phase::NeedsUpdate => {
            inner.wake.notified().await;
            next(state, Event::TryAgain)
        }
        Phase::Connecting | Phase::Connected | Phase::Updating | Phase::Held | Phase::Closed => state,
    }
}

#[path = "machine_setup.rs"]
mod setup;

#[cfg(test)]
#[path = "machine_setup_tests.rs"]
mod setup_tests;

#[cfg(test)]
#[path = "machine_drop_tests.rs"]
mod drop_tests;

#[cfg(test)]
mod tests {
    use super::*;

    mod transcript_tests;

    struct Collect(Mutex<Vec<Pushed>>);

    impl Sink for Collect {
        fn retire_draft(&self, _thread: &str, _target: DraftTarget<'_>) {}

        fn push(&self, push: &Pushed) {
            if let Ok(mut pushed) = self.0.lock() {
                pushed.push(push.clone());
            }
        }
        fn status(&self, _: &Status) {}
    }

    struct Nowhere;

    impl Link for Nowhere {
        fn open(&self) -> BoxFuture<'_, Result<Opened>> {
            Box::pin(async { Err("no route to host".to_string()) })
        }
        fn update(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn event(thread: &str, seq: i64) -> Pushed {
        Pushed {
            event: "wb:event".into(),
            payload: json!({ "threadId": thread, "seq": seq }),
        }
    }

    /// The step comes from `next`, as in `run`: a remote that fails again and again reaches the highest step.
    /// At the edge of the range, its wait is `max`. Just past the edge, the wait stops short of `max`.
    #[test]
    fn a_backoff_reaches_max_at_the_edge_of_its_range_and_stops_short_past_it() {
        let first = Duration::from_millis(1);
        let edge = first * (1 << connection_state::MAX_STEP);
        let mut state = State::start(Mode::Automatic);
        for _ in 0..2 * connection_state::MAX_STEP {
            state = next(next(state, Event::Failed { heals: true }), Event::WaitOver);
        }
        let at_edge = Backoff {
            first,
            max: edge,
            ..Backoff::default()
        };
        let past_edge = Backoff {
            first,
            max: edge + first,
            ..Backoff::default()
        };
        assert_eq!(at_edge.wait(state.step), edge);
        assert_eq!(past_edge.wait(state.step), edge);
    }

    #[test]
    fn a_kept_host_on_a_newer_protocol_tells_the_user_to_update_desktop() {
        let incompatible = |protocol| HelloError::Protocol {
            error: "incompatible protocol".into(),
            host: Box::new(HostInfo {
                version: "2.0.0".into(),
                protocol,
                machine: "cloud".into(),
                org: None,
                features: Vec::new(),
            }),
        };
        assert!(matches!(
            hello_failure(incompatible(PROTOCOL + 1), true),
            Failure::Stopped(message) if message.contains("Update Desktop")
        ));
        assert!(matches!(
            hello_failure(incompatible(PROTOCOL + 1), false),
            Failure::NeedsUpdate { .. }
        ));
        assert!(matches!(
            hello_failure(incompatible(PROTOCOL - 1), true),
            Failure::NeedsUpdate { .. }
        ));
    }

    #[tokio::test]
    async fn passes_each_sessions_event_once_and_in_order() {
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let remote = Remote::start(Arc::new(Nowhere), sink.clone(), Backoff::default());
        for push in [
            event("a", 1),
            event("a", 2),
            event("b", 1),
            event("a", 2),
            event("a", 1),
            event("a", 3),
            Pushed {
                event: "wb:projects".into(),
                payload: json!([]),
            },
        ] {
            remote.inner.deliver(push, Source::Wire);
        }
        let got: Vec<(String, Value, Value)> = sink
            .0
            .lock()
            .map(|p| {
                p.iter()
                    .map(|p| (p.event.clone(), p.payload["threadId"].clone(), p.payload["seq"].clone()))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(
            got,
            vec![
                ("wb:event".into(), json!("a"), json!(1)),
                ("wb:event".into(), json!("a"), json!(2)),
                ("wb:event".into(), json!("b"), json!(1)),
                ("wb:event".into(), json!("a"), json!(3)),
                ("wb:projects".into(), Value::Null, Value::Null),
            ]
        );
        assert!(remote.holds("a") && remote.holds("b"));
        assert!(!remote.holds("c"), "a session it never carried");
        remote.close();
    }

    /// Counts its tries; never opens.
    struct Counting(std::sync::atomic::AtomicU32);

    impl Link for Counting {
        fn open(&self) -> BoxFuture<'_, Result<Opened>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err("asleep".to_string()) })
        }
        fn update(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn manual_retry_makes_one_attempt_per_click() {
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let link = Arc::new(Counting(std::sync::atomic::AtomicU32::new(0)));
        let remote = Remote::start_manual(
            link.clone(),
            sink,
            Backoff {
                first: Duration::from_millis(5),
                max: Duration::from_millis(5),
                healthy: Duration::from_secs(60),
            },
        );
        for expected in 1..=3 {
            tokio::time::timeout(Duration::from_secs(2), async {
                while !matches!(remote.status(), Status::Unreachable { retry_in_secs: 0, .. })
                    || link.0.load(Ordering::SeqCst) != expected
                {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("one attempt finishes");
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(link.0.load(Ordering::SeqCst), expected, "retried without a click");
            if expected < 3 {
                remote.reconnect();
            }
        }
        remote.close();
    }

    #[tokio::test]
    async fn a_held_remote_stops_trying_until_resumed() {
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let link = Arc::new(Counting(std::sync::atomic::AtomicU32::new(0)));
        let backoff = Backoff {
            first: Duration::from_millis(10),
            max: Duration::from_millis(10),
            healthy: Duration::from_secs(60),
        };
        let remote = Remote::start(link.clone(), sink, backoff);
        tokio::time::sleep(Duration::from_millis(60)).await;
        remote.hold();
        assert!(remote.is_held());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(remote.status(), Status::Closed);
        let tries = link.0.load(Ordering::SeqCst);
        assert!(tries >= 1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(link.0.load(Ordering::SeqCst), tries, "a held remote kept trying");
        remote.resume();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(
            link.0.load(Ordering::SeqCst) > tries,
            "a resumed remote did not try again"
        );
        assert!(matches!(
            remote.status(),
            Status::Unreachable { .. } | Status::Connecting { .. }
        ));
        remote.close();
    }

    /// Fails with an error waiting cannot fix, counting its tries.
    struct NoBuild(std::sync::atomic::AtomicU32);

    impl Link for NoBuild {
        fn open(&self) -> BoxFuture<'_, Result<Opened>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err("The Nexus host 0.9.0 has no Linux riscv64 build.".to_string()) })
        }
        fn update(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn says_which_errors_heal() {
        assert!(heals("no route to host"));
        assert!(heals("The Nexus host on box did not start: log"));
        assert!(heals(
            "The Nexus host 0.9.0 is not available: Could not reach downloads: timed out"
        ));
        assert!(!heals("The Nexus host 0.9.0 is not available: HTTP 404"));
        assert!(!heals("The Nexus host 0.9.0 is not available: Not Found"));
        assert!(!heals("The Nexus host 0.9.0 is not available for riscv64."));
        assert!(!heals("The Nexus host 0.9.0 has no Linux x86_64 build."));
        assert!(!heals(
            "box runs Darwin on arm64: the Nexus host runs on Linux (x86-64 or arm64) for now."
        ));
    }

    #[tokio::test]
    async fn an_error_that_does_not_heal_stops_the_tries_until_try_again() {
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let link = Arc::new(NoBuild(std::sync::atomic::AtomicU32::new(0)));
        let backoff = Backoff {
            first: Duration::from_millis(5),
            max: Duration::from_millis(5),
            healthy: Duration::from_secs(60),
        };
        let remote = Remote::start(link.clone(), sink, backoff);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(link.0.load(Ordering::SeqCst), 1, "it tried again");
        assert!(
            matches!(remote.status(), Status::Unreachable { retry_in_secs: 0, ref error } if error.contains("no Linux")),
            "{:?}",
            remote.status()
        );
        remote.reconnect();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(link.0.load(Ordering::SeqCst), 2, "Try again did not try");
        remote.close();
    }

    fn host() -> HostInfo {
        HostInfo {
            version: "0.10.0".into(),
            protocol: 1,
            machine: "box".into(),
            org: None,
            features: vec![],
        }
    }

    /// Each status reads as one retry state; a wait counts down from its arrival. Connected is Retrying → Connected.
    #[test]
    fn reads_each_status_as_a_retry_state() {
        use crate::retry::Retry;
        let off = |retry_in_secs| Status::Unreachable {
            error: "no route to host".into(),
            retry_in_secs,
        };
        let cases = [
            (Status::Closed, Retry::Idle),
            (Status::Connecting { attempt: 2 }, Retry::Retrying),
            (Status::Updating, Retry::Retrying),
            (
                Status::Connected {
                    host: host(),
                    update: None,
                },
                Retry::Connected,
            ),
            (
                Status::NeedsUpdate {
                    host: host(),
                    error: "protocol".into(),
                },
                Retry::GaveUp,
            ),
            (off(0), Retry::GaveUp),
            (off(30), Retry::Waiting(18)),
            (off(5), Retry::Waiting(0)),
        ];
        for (status, want) in cases {
            assert_eq!(retry_of(&status, Duration::from_secs(12), false), want, "{status:?}");
        }
        // A manual remote's failure that waiting can fix: the open view's 30 s wait.
        assert_eq!(retry_of(&off(0), Duration::from_secs(12), true), Retry::Waiting(18));
        assert_eq!(retry_of(&off(0), Duration::from_secs(45), true), Retry::Waiting(0));
        assert_eq!(MACHINE_MAX, Backoff::default().max);
    }

    const MACHINE_MAX: Duration = Duration::from_secs(crate::retry::MACHINE_RETRY_SECONDS);

    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    /// Idle → Retrying (start), Retrying → Waiting (a failure), Waiting → Retrying (its timer), Waiting → Retrying (Try
    /// now), with the steady wait at 30 s and no give-up.
    #[tokio::test(start_paused = true)]
    async fn an_unreachable_machine_waits_then_tries_again_without_a_cap() {
        use crate::retry::Retry;
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let link = Arc::new(Counting(std::sync::atomic::AtomicU32::new(0)));
        let remote = Remote::start(link.clone(), sink, Backoff::default());
        settle().await;
        assert_eq!(link.0.load(Ordering::SeqCst), 1);
        assert_eq!(remote.retry_state(), Retry::Waiting(1), "Retrying → Waiting");
        // The ramp reaches 30 s and stays there: 1+2+4+8+16 s, then 30 s waits, ten minutes on.
        tokio::time::sleep(Duration::from_secs(600)).await;
        settle().await;
        let tries = link.0.load(Ordering::SeqCst);
        assert_eq!(tries, 5 + (600 - 31) / 30 + 1, "Waiting → Retrying on its timer");
        assert!(matches!(remote.retry_state(), Retry::Waiting(n) if n <= 30));
        remote.reconnect();
        settle().await;
        assert_eq!(
            link.0.load(Ordering::SeqCst),
            tries + 1,
            "Waiting → Retrying on Try now"
        );
        assert_eq!(remote.retry_state(), Retry::Waiting(30));
        remote.hold();
        settle().await;
        assert_eq!(remote.retry_state(), Retry::Idle);
        remote.close();
    }

    /// Retrying → GaveUp on an error waiting cannot fix; GaveUp → Retrying on Try again.
    #[tokio::test(start_paused = true)]
    async fn an_error_that_does_not_heal_gives_up_until_try_again() {
        use crate::retry::Retry;
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let link = Arc::new(NoBuild(std::sync::atomic::AtomicU32::new(0)));
        let remote = Remote::start(link.clone(), sink, Backoff::default());
        settle().await;
        assert_eq!(remote.retry_state(), Retry::GaveUp);
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert_eq!(link.0.load(Ordering::SeqCst), 1, "it tried again by itself");
        remote.reconnect();
        settle().await;
        assert_eq!(link.0.load(Ordering::SeqCst), 2, "GaveUp → Retrying on Try again");
        remote.close();
    }

    /// A manual remote (a saved server): Retrying → Waiting(30) on a failure that heals; Waiting → Retrying only when the
    /// open view asks at 30 s, with no cap; nothing while no view asks. A failure that does not heal is GaveUp.
    #[tokio::test(start_paused = true)]
    async fn a_saved_server_retries_every_30_s_while_its_view_asks() {
        use crate::retry::Retry;
        let link = Arc::new(Counting(std::sync::atomic::AtomicU32::new(0)));
        let remote = Remote::start_manual(
            link.clone(),
            Arc::new(Collect(Mutex::new(Vec::new()))),
            Backoff::default(),
        );
        settle().await;
        assert_eq!(remote.retry_state(), Retry::Waiting(30), "Retrying → Waiting");
        tokio::time::sleep(Duration::from_secs(29)).await;
        assert!(!remote.retry_if_due(), "early");
        tokio::time::sleep(Duration::from_secs(1)).await;
        for tries in 2..=12 {
            assert!(remote.retry_if_due());
            assert!(!remote.retry_if_due(), "one try per wait");
            settle().await;
            assert_eq!(link.0.load(Ordering::SeqCst), tries, "Waiting → Retrying at 30 s");
            assert_eq!(remote.retry_state(), Retry::Waiting(30));
            tokio::time::sleep(MACHINE_MAX).await;
        }
        // No view asks: no tries, however long.
        tokio::time::sleep(Duration::from_secs(600)).await;
        settle().await;
        assert_eq!(link.0.load(Ordering::SeqCst), 12);
        remote.close();
        let stopped = Arc::new(NoBuild(std::sync::atomic::AtomicU32::new(0)));
        let remote = Remote::start_manual(
            stopped.clone(),
            Arc::new(Collect(Mutex::new(Vec::new()))),
            Backoff::default(),
        );
        settle().await;
        assert_eq!(remote.retry_state(), Retry::GaveUp, "Retrying → GaveUp");
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(
            !remote.retry_if_due(),
            "a failure that does not heal waits for Try again"
        );
        assert_eq!(stopped.0.load(Ordering::SeqCst), 1);
        remote.close();
    }

    #[test]
    fn a_release_app_keeps_an_internal_host_of_its_line() {
        assert!(!replaces("0.10.0+abc", "0.10.0+abc"));
        // A release build meets an employee's internal host of the same line: it keeps it.
        assert!(!replaces("0.10.0+abc", "0.10.0-internal.42+def"));
        // The internal app meets the release host: it installs its own, once, and the release app keeps that.
        assert!(replaces("0.10.0-internal.42+def", "0.10.0+abc"));
        // Builds of one kind, and other lines, still replace each other.
        assert!(replaces("0.10.0-internal.43+aaa", "0.10.0-internal.42+def"));
        assert!(replaces("0.10.0+abc", "0.10.0+fed"));
        assert!(replaces("0.10.0+abc", "0.9.0-internal.7+def"));
        assert!(replaces("0.10.0+abc", "0.10.1-internal.1+def"));
    }

    #[test]
    fn this_computers_own_commands_are_not_relayed() {
        for call in LOCAL_ONLY {
            assert!(call.starts_with("wb_"));
            assert!(relayable(call).is_err());
        }
        assert!(LOCAL_ONLY.contains(&"wb_viewing"));
        assert_eq!(relayable("wb_send"), Ok(()));
        assert_eq!(relayable("wb_thread_stream"), Ok(()));
        assert_eq!(
            relayable("host_status"),
            Err("host_status is not a workbench command.".into())
        );
    }

    #[tokio::test]
    async fn waits_longer_after_each_failure_and_says_why() {
        let sink = Arc::new(Collect(Mutex::new(Vec::new())));
        let backoff = Backoff {
            first: Duration::from_millis(20),
            max: Duration::from_millis(40),
            healthy: Duration::from_secs(60),
        };
        let remote = Remote::start(Arc::new(Nowhere), sink, backoff);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            matches!(remote.status(), Status::Unreachable { ref error, .. } if error == "no route to host"),
            "{:?}",
            remote.status()
        );
        let refused = remote.call("wb_overview", json!({})).await;
        assert_eq!(
            refused,
            Err(CallError::NotSent("Can't reach this machine: no route to host".into()))
        );
        remote.close();
        assert_eq!(remote.status(), Status::Closed);
        let status = serde_json::to_value(Status::Unreachable {
            error: "x".into(),
            retry_in_secs: 2,
        })
        .unwrap_or_default();
        assert_eq!(
            status,
            json!({ "state": "unreachable", "error": "x", "retryInSecs": 2 })
        );
    }
}

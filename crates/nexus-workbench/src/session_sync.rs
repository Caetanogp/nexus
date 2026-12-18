//! Durable runner-side session sync. SQLite remains authoritative. A host supplies the enrolled
//! account's transport and trusted crypto; this module defines no speculative Gateway routes or replacement crypto.
//! The default Host supplies neither, so shipping this engine does not enable content uploads.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use base64::Engine;
use futures::future::BoxFuture;
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};

use crate::{Result, Workbench};

pub const INTERVAL: Duration = Duration::from_millis(250);
/// The phone control loop's poll of this computer's inbox; a live command wakes it sooner.
const CONTROL_INTERVAL: Duration = Duration::from_secs(2);
/// The command pass's backstop while a live command stream is open here. The stream wakes the pass for each command
/// queued for this computer, so the poll only catches a stream that went quiet without ending. The pass runs at the
/// first 2 s tick past this, so 15 seconds bounds that case's delay to 16, and cuts an idle run's inbox reads
/// (`GET /v1/devices` and its commands) from 60 a minute to about 8.
pub(crate) const LIVE_BACKSTOP: Duration = Duration::from_secs(15);
/// How long a live command stream stays open before the command passes count on it. One that cannot open fails well
/// within this.
pub(crate) const STREAM_SETTLED: Duration = Duration::from_secs(5);
/// A live command stream open this long was healthy when it ended: it is reopened without a growing wait.
const WATCH_HEALTHY: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// A thread that keeps failing waits at most this long between attempts. 32 s let ten stuck threads poll the Gateway
/// every few seconds for days.
const MAX_RETRY: Duration = Duration::from_secs(300);
/// While this device waits for its person to confirm its approver, the whole pass waits this long between tries:
/// every thread fails the same way, so one directory read stands for all of them.
const APPROVER_WAIT: Duration = Duration::from_secs(60);
pub(crate) const MAX_EVENTS: usize = 32;
pub(crate) const MAX_PLAINTEXT: usize = 256 * 1024;
pub(crate) const MAX_BATCH_BYTES: usize = 512 * 1024;
const MAX_THREADS: usize = 16;
/// The run loop uploads a thread whose agent is in a turn at most this often. Each batch reads the thread and this
/// device's key copy, and posts the events: a busy session upload on every pass sent Gateway about 180 of each a
/// minute. The first events after a quiet spell, a full batch and a deletion go at once. So do a thread's events once
/// its agent stops (a turn's end, an approval, a question), and a CLI run's notices and approvals: the person may be
/// waiting for them.
pub(crate) const UPLOAD_GAP: Duration = Duration::from_secs(10);
const KEY_REFRESH_INTERVAL: Duration = Duration::from_secs(15);
pub(crate) const MAX_IDLE_THREADS: usize = 2;

mod approval;
pub use approval::ApprovalKeys;
pub mod approver;
pub(crate) mod archive;
mod contract;
pub use contract::*;
pub mod control;
pub mod control_loop;
pub mod control_records;
mod explain;
mod forwarding;
pub(crate) use forwarding::Forwarding;
pub use forwarding::forwarding_by_env;
mod gateway;
mod keystore;
pub mod org_key;
pub mod slot;
pub(crate) mod too_large;
mod trust;
pub use explain::explain;
pub use gateway::GatewayBackend;
pub use keystore::KeyStore;

/// No free-form errors or content enter reports, logs, or plaintext metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Unavailable,
    LocalStore,
    InvalidAcknowledgement,
    IdentityChanged,
    PolicyChanged,
    InvalidEpoch,
    TooLarge,
    InvalidMetadata,
    AcpAgentUnsupported,
    /// Gateway refused events sealed with an older key ([`KEY_ROTATED`]); the next pass seals them again.
    KeyRotated,
    /// The person's synced threads are full ([`STORE_FULL`]).
    StoreFull,
    /// This device has an approver the person has not confirmed on this computer. Nothing syncs until they confirm it
    /// (Settings › Devices, or `nexus devices pair`).
    ApproverUnconfirmed,
    /// Gateway no longer has the thread ([`THREAD_GONE`]): its lease is not published again.
    ThreadGone,
}

#[derive(Debug, Default)]
pub struct Report {
    pub confirmed_events: usize,
    pub deleted_threads: usize,
    pub failures: Vec<(String, FailureKind)>,
}

#[derive(Default)]
pub(crate) struct Coordinator {
    retry: HashMap<String, (u32, Instant)>,
    /// Bindings the current Gateway refuses. A fresh launch can try again after an upgrade.
    unsupported_agents: HashSet<String>,
    next_keys: Option<Instant>,
    /// Set when a pass met [`FailureKind::ApproverUnconfirmed`]: no pass runs before it, and any success clears it.
    approver_wait: Option<Instant>,
    /// The backend's [`Backend::holders_gained`] at the last look, and the threads whose keys a device that joined since
    /// still lacks, the most recently updated first. Each pass takes as many as it has room for.
    holders_seen: Option<(Identity, u64)>,
    backfill: std::collections::VecDeque<String>,
    /// The synced side chats this process made private in Gateway. One uploaded before side chats turned private
    /// first turns private once here (`sync_archives_once`).
    made_private: HashSet<String>,
    /// When each thread last uploaded events, for [`UPLOAD_GAP`].
    uploaded: HashMap<String, Instant>,
}

#[derive(Clone)]
pub(crate) struct Target {
    pub local: String,
    pub identity: Identity,
    pub sync_id: String,
    pub confirmed: i64,
    pub epoch: Option<u64>,
    pub deleted: bool,
}

pub(crate) struct RawEvent {
    pub seq: i64,
    pub at: i64,
    pub body: String,
}

/// Kept inside each sealed event so reading a page from the tail also recovers the thread's private metadata.
/// An idle rename appears with the next stored event; metadata-only updates require the final viewer contract.
#[derive(Serialize, Deserialize)]
pub(crate) struct PrivateThread {
    pub local_id: String,
    pub title: String,
    pub project_name: String,
    pub project_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::computer::Origin>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Plaintext {
    pub version: u8,
    pub at: i64,
    pub thread: PrivateThread,
    /// Exact SQLite JSON, including fields this runner does not understand. Deltas never enter SQLite.
    pub event_json: String,
}

/// Whether Gateway's session store takes this agent's sessions: the agents its `SyncedAgent` names, as each agent's
/// harness says ([`crate::harness::Harness::syncs`]).
pub(crate) fn syncs(agent: crate::event::SessionAgent) -> bool {
    crate::harness::harness(agent).syncs()
}

type SyncResult<T> = std::result::Result<T, FailureKind>;

async fn remote<T>(call: BoxFuture<'_, Result<T>>) -> SyncResult<T> {
    tokio::time::timeout(REQUEST_TIMEOUT, call)
        .await
        .map_err(|_| FailureKind::Unavailable)?
        .map_err(|error| match error.as_str() {
            ACP_AGENT_UNSUPPORTED => FailureKind::AcpAgentUnsupported,
            KEY_ROTATED => FailureKind::KeyRotated,
            STORE_FULL => FailureKind::StoreFull,
            THREAD_GONE => FailureKind::ThreadGone,
            trust::APPROVER_UNCONFIRMED => FailureKind::ApproverUnconfirmed,
            _ => FailureKind::Unavailable,
        })
}

fn local<T>(value: Result<T>) -> SyncResult<T> {
    value.map_err(|_| FailureKind::LocalStore)
}

impl Workbench {
    /// Desktop and headless hosts run this once after opening their workbench. Shutdown cancels an in-flight pass;
    /// an uncertain upload remains staged and resumes on the next launch.
    pub async fn run_session_sync_until_shutdown(&self) {
        self.run_session_sync(self.inner.session_sync_stop.subscribe()).await;
    }
    /// Bind only a newly inserted thread, before it has events. Legacy logs have no verified owner and stay local.
    pub(crate) fn session_sync_identity(&self, scope: &str) -> Option<Identity> {
        let backend = self.inner.host.session_sync()?;
        (self.persistent() && backend.identity().scope == scope && self.sync_current(backend.as_ref()))
            .then(|| backend.identity().clone())
    }

    pub(crate) fn inherited_sync_identity(&self, source: &crate::store::ThreadRecord) -> Option<Identity> {
        let target = {
            let store = self.store();
            let current = store.thread(&source.summary.id).ok()??;
            if current.native_id != source.native_id {
                return None;
            }
            store.sync_target(&source.summary.id).ok()??
        };
        (self.session_sync_identity(&target.identity.scope).as_ref() == Some(&target.identity))
            .then_some(target.identity)
    }

    pub(crate) fn session_sync_lock(&self, thread: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .inner
            .session_sync_threads
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(thread).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(thread.to_string(), std::sync::Arc::downgrade(&lock));
        lock
    }

    pub(crate) fn register_session_sync(&self, thread: &str, identity: Option<&Identity>) {
        let Some(identity) = identity else {
            return;
        };
        let Some(backend) = self.inner.host.session_sync() else {
            return;
        };
        if self.persistent() && backend.identity() == identity && self.sync_current(backend.as_ref()) {
            // Failure leaves the local session usable and unowned; no later pass adopts it implicitly.
            let _ = self.store().sync_register(thread, backend.identity());
        }
    }

    pub(crate) fn sync_current(&self, backend: &dyn Backend) -> bool {
        backend.allow_local_cache()
            && self.config().scope == backend.identity().scope
            && self
                .inner
                .host
                .session_sync()
                .is_some_and(|current| current.allow_local_cache() && current.identity() == backend.identity())
    }

    pub(crate) async fn sync_policy(&self, backend: &dyn Backend) -> SyncResult<ContentPolicy> {
        if !self.sync_current(backend) {
            return Err(FailureKind::IdentityChanged);
        }
        let policy = remote(backend.policy()).await?.content;
        if !self.sync_current(backend) {
            return Err(FailureKind::IdentityChanged);
        }
        Ok(policy)
    }

    /// Whether session sync waits for the person to confirm this device's approver, so the host can say
    /// why nothing syncs. It stays true until a thread uploads again.
    pub async fn session_sync_waits_for_approver(&self) -> bool {
        self.inner.session_sync.lock().await.approver_wait.is_some()
    }

    /// One pass with bounded batches. Per-thread locks order deletion; independent threads progress concurrently.
    /// Hosts may drive this explicitly or call `run_session_sync`. No network runs for an in-memory store.
    pub async fn sync_sessions_once(&self) -> Report {
        self.sync_sessions(false).await
    }

    /// [`Workbench::sync_sessions_once`]. `paced`: the run loop's pass, where a thread whose agent is in a turn waits
    /// [`UPLOAD_GAP`] after its last upload, unless that batch was full.
    async fn sync_sessions(&self, paced: bool) -> Report {
        let mut report = Report::default();
        if !self.persistent() {
            return report;
        }
        let Some(backend) = self.inner.host.session_sync() else {
            return report;
        };
        if !self.sync_current(backend.as_ref()) {
            return report;
        }
        // Before the targets are read: a session given back to sealed sync may bind again under a new id.
        let held = self.held_sessions(backend.as_ref());
        let mut coordinator = self.inner.session_sync.lock().await;
        let mut targets = match self.store().sync_targets(backend.identity()) {
            Ok(targets) => targets,
            Err(_) => {
                report.failures.push((String::new(), FailureKind::LocalStore));
                return report;
            }
        };
        let now = Instant::now();
        if coordinator.approver_wait.is_some_and(|due| due > now) {
            report.failures.push((String::new(), FailureKind::ApproverUnconfirmed));
            return report;
        }
        let gained = Some((backend.identity().clone(), backend.holders_gained()));
        if gained != coordinator.holders_seen {
            // A trusted device joined: it gets every synced thread's keys now, not a few idle threads at a time.
            coordinator.holders_seen = gained;
            match self.store().sync_keyed_targets(backend.identity()) {
                Ok(keyed) => {
                    let ids: Vec<String> = keyed.iter().map(|target| target.sync_id.clone()).collect();
                    let lacking: HashSet<String> = backend.lacking_copies(&ids).into_iter().collect();
                    coordinator.backfill = keyed
                        .into_iter()
                        .filter(|target| lacking.contains(&target.sync_id))
                        .map(|target| target.local)
                        .collect();
                }
                Err(_) => report.failures.push((String::new(), FailureKind::LocalStore)),
            }
        }
        while targets.len() < MAX_THREADS
            && let Some(local) = coordinator.backfill.pop_front()
        {
            // Read again: the thread may have been deleted, or bound again, since the list was made.
            if let Ok(Some(target)) = self.store().sync_target(&local)
                && target.identity == *backend.identity()
                && target.epoch.is_some()
                && !held.contains(&target.sync_id)
                && !targets.iter().any(|queued| queued.sync_id == target.sync_id)
            {
                targets.push(target);
            }
        }
        if targets.len() < MAX_THREADS && coordinator.next_keys.is_none_or(|due| due <= now) {
            // Uploads and deletions keep priority. Idle history advances in a bounded, oldest-attempt-first wave.
            match self.store().sync_idle_targets(backend.identity()) {
                Ok(idle) => {
                    let room = (MAX_THREADS - targets.len()).min(MAX_IDLE_THREADS);
                    let idle: Vec<Target> = idle
                        .into_iter()
                        .filter(|target| !targets.iter().any(|queued| queued.sync_id == target.sync_id))
                        .take(room)
                        .collect();
                    targets.extend(idle);
                }
                Err(_) => report.failures.push((String::new(), FailureKind::LocalStore)),
            }
            coordinator.next_keys = Some(now + KEY_REFRESH_INTERVAL);
        }
        // A session the session server holds uploads there; its deletion still removes any sealed copy.
        targets.retain(|target| {
            target.deleted
                || !(coordinator.unsupported_agents.contains(&target.sync_id) || held.contains(&target.sync_id))
        });
        {
            let active: HashSet<_> = targets.iter().map(|target| target.sync_id.as_str()).collect();
            coordinator.retry.retain(|sync_id, _| active.contains(sync_id.as_str()));
        }
        coordinator
            .uploaded
            .retain(|_, at| now.duration_since(*at) < UPLOAD_GAP);
        let targets = targets
            .into_iter()
            .filter(|target| {
                coordinator
                    .retry
                    .get(&target.sync_id)
                    .is_none_or(|(_, due)| *due <= now)
            })
            .filter(|target| {
                !paced
                    || target.deleted
                    || !coordinator.uploaded.contains_key(&target.sync_id)
                    || !self.mid_turn(&target.local)
            })
            .take(MAX_THREADS)
            .collect::<Vec<_>>();
        let mut completed = stream::iter(targets.into_iter().map(|target| {
            let backend = backend.clone();
            async move {
                let outcome = self.sync_thread(backend.as_ref(), &target).await;
                (target, outcome)
            }
        }))
        .buffer_unordered(4);
        while let Some((target, outcome)) = completed.next().await {
            match outcome {
                Ok(confirmed) => {
                    coordinator.retry.remove(&target.sync_id);
                    // A full batch may leave more behind: the next pass takes it at once.
                    if confirmed > 0 && confirmed < MAX_EVENTS {
                        coordinator.uploaded.insert(target.sync_id.clone(), Instant::now());
                    } else {
                        coordinator.uploaded.remove(&target.sync_id);
                    }
                    // Only an upload proves the key step works again; a deletion or an empty pass needs no key.
                    if confirmed > 0 {
                        coordinator.approver_wait = None;
                    }
                    report.confirmed_events += confirmed;
                    report.deleted_threads += usize::from(target.deleted);
                }
                Err(kind) => {
                    if kind == FailureKind::AcpAgentUnsupported && !target.deleted {
                        coordinator.unsupported_agents.insert(target.sync_id.clone());
                        coordinator.retry.remove(&target.sync_id);
                        report.failures.push((target.local, kind));
                        continue;
                    }
                    if kind == FailureKind::ApproverUnconfirmed {
                        // The pass-wide wait is the only throttle: no per-thread backoff builds up behind it, so the
                        // first pass after the person confirms syncs every thread.
                        coordinator.approver_wait = Some(Instant::now() + APPROVER_WAIT);
                        coordinator.retry.remove(&target.sync_id);
                        report.failures.push((target.local, kind));
                        continue;
                    }
                    let failures = coordinator.retry.get(&target.sync_id).map_or(0, |(count, _)| *count);
                    let delay = INTERVAL.saturating_mul(1 << failures.min(20)).min(MAX_RETRY);
                    coordinator.retry.insert(
                        target.sync_id.clone(),
                        (failures.saturating_add(1), Instant::now() + delay),
                    );
                    report.failures.push((target.local, kind));
                }
            }
        }
        report
    }

    /// Run until the host asks it to stop. Final events remain in SQLite if quit happens while offline.
    /// The host owns this task; `stop` must be sent before its runtime shuts down.
    pub async fn run_session_sync(&self, stop: tokio::sync::watch::Receiver<bool>) {
        self.run_sync(stop, true).await;
    }

    /// Uploads only. A host that answers phone commands for its own thread only, as a CLI run does, runs
    /// `run_thread_control` itself: this computer's other threads belong to other runs.
    pub async fn run_session_uploads(&self, stop: tokio::sync::watch::Receiver<bool>) {
        self.run_sync(stop, false).await;
    }

    async fn run_sync(&self, mut stop: tokio::sync::watch::Receiver<bool>, control: bool) {
        if *stop.borrow() {
            return;
        }
        let uploads = async {
            let mut ticks = tokio::time::interval(INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                // Events a CLI run just logged wake the loop at once (`cli_append`). The tick stays the backstop.
                tokio::select! {
                    _ = ticks.tick() => {},
                    () = self.inner.session_sync_wake.notified() => {},
                }
                // A CLI run's notice or approval goes up at once, whatever the gap.
                let urgent = self
                    .inner
                    .session_sync_urgent
                    .swap(false, std::sync::atomic::Ordering::SeqCst);
                self.sync_sessions(!urgent).await;
            }
        };
        let wakes = Wakes::default();
        let wake = wakes.commands.clone();
        let controls = async {
            if !control {
                return std::future::pending::<()>().await;
            }
            let mut ticks = tokio::time::interval(CONTROL_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last = tokio::time::Instant::now();
            loop {
                // A command queued for this computer wakes the loop at once. The tick stays the backstop, slower while
                // the live stream is open.
                let ticked = tokio::select! {
                    _ = ticks.tick() => true,
                    () = wake.notified() => false,
                };
                if ticked && self.command_backstop_waits(last) {
                    continue;
                }
                last = tokio::time::Instant::now();
                // Without the mailbox, the device link's host reads the inbox only at start, on wake and on connect.
                if self.legacy_mailbox() {
                    self.control_desktop_commands_once().await;
                }
            }
        };
        // Local children Gateway queued for this computer ([`crate::linked::local_child`]): read on each `session` event of
        // the live stream, and on a poll. The poll waits longer while the stream is open.
        let sessions = wakes.sessions.clone();
        let local_children = async {
            if !control {
                return std::future::pending::<()>().await;
            }
            let mut last = crate::linked::local_child::Pass::Offered;
            loop {
                let pass = self.local_children_once().await;
                if pass != last && pass == crate::linked::local_child::Pass::NotOffered {
                    crate::linked::local_child::log("Gateway does not offer them; reading again every 5 minutes");
                }
                last = pass;
                let live = self.inner.control_streams.load(std::sync::atomic::Ordering::SeqCst) > 0;
                tokio::select! {
                    () = tokio::time::sleep(pass.wait(live)) => {},
                    () = sessions.notified(), if pass == crate::linked::local_child::Pass::Offered => {},
                }
            }
        };
        // Leases renew on their own: a phone command can run for minutes (a Send waits for the worktree's setup).
        let leases = async {
            if !control {
                return std::future::pending::<()>().await;
            }
            let mut ticks = tokio::time::interval(CONTROL_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                // The link's `control` messages replace leases.
                if self.legacy_mailbox() {
                    self.control_leases_once().await;
                }
            }
        };
        // One archive on every device: the desktop app only, as it shows the person's sessions (`archive`).
        let archives = async {
            if !control {
                return std::future::pending::<()>().await;
            }
            let mut ticks = tokio::time::interval(archive::ARCHIVE_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                self.sync_archives_once().await;
            }
        };
        // Forwarding runs beside the uploads, never inside their pass (`forwarding.rs`).
        let forwards = async {
            if !control {
                return std::future::pending::<()>().await;
            }
            let mut ticks = tokio::time::interval(forwarding::TICK);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                self.forward_keys_once().await;
            }
        };
        // Each worker keeps progressing when another's Gateway request is slow. Dropping the futures on
        // shutdown cancels in-flight requests; durable outboxes and command receipts survive the next launch.
        tokio::select! {
            biased;
            _ = stop.changed() => {},
            _ = uploads => {},
            _ = leases => {},
            _ = archives => {},
            _ = forwards => {},
            _ = controls => {},
            _ = local_children => {},
            () = self.watch_control(wakes.clone()) => {},
        }
    }

    /// Phone control's wake-up: while this computer takes phone commands, follow the person's live command
    /// states and local sessions, and wake the control loop when one is queued here. The stream is reopened after it ends, with a growing
    /// wait while it fails; a Gateway without it leaves the loop on its poll. The account or the local opt-in changing
    /// closes it within [`CONTROL_INTERVAL`].
    async fn watch_control(&self, wakes: Wakes) {
        let mut failures: u32 = 0;
        loop {
            let Some(backend) = self
                .inner
                .host
                .session_sync()
                .filter(|backend| self.control_watched(backend.as_ref()))
            else {
                failures = 0;
                tokio::time::sleep(CONTROL_INTERVAL).await;
                continue;
            };
            let opened = Instant::now();
            let changed = async {
                loop {
                    tokio::time::sleep(CONTROL_INTERVAL).await;
                    if !self.control_watched(backend.as_ref()) {
                        return;
                    }
                }
            };
            // Counted live once it settles, and no longer as soon as it ends (the guard drops with this future).
            let live = async {
                tokio::time::sleep(STREAM_SETTLED).await;
                let _live = LiveStream::open(&self.inner.control_streams);
                std::future::pending::<()>().await
            };
            // A stream that ran a while was healthy, even when it ended on the client's own time limit.
            let healthy = tokio::select! {
                _ = backend.control_watch(wakes.clone()) => opened.elapsed() >= WATCH_HEALTHY,
                () = changed => true,
                () = live => true,
            };
            failures = if healthy { 0 } else { failures.saturating_add(1) };
            tokio::time::sleep(CONTROL_INTERVAL * (1 << failures.min(5))).await;
        }
    }

    /// Whether a command pass's tick can be skipped: a live command stream is open here, and the last pass ran within
    /// [`LIVE_BACKSTOP`]. A pass the stream wakes always runs.
    pub(crate) fn command_backstop_waits(&self, last: tokio::time::Instant) -> bool {
        self.inner.control_streams.load(std::sync::atomic::Ordering::SeqCst) > 0 && last.elapsed() < LIVE_BACKSTOP
    }

    /// Whether `backend` is the current account's and this computer takes phone commands, as the control loop checks.
    /// The stream also wakes local sessions (`session`), so it runs without the legacy mailbox too.
    fn control_watched(&self, backend: &dyn Backend) -> bool {
        self.persistent()
            && backend.supports_control()
            && self.sync_current(backend)
            && self
                .store()
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false)
    }

    /// Whether `thread`'s agent is in a turn: more of its events come soon, and the person waits for none of them yet.
    fn mid_turn(&self, thread: &str) -> bool {
        self.record(thread)
            .is_ok_and(|record| record.summary.status == crate::event::ThreadStatus::Running)
    }

    async fn sync_thread(&self, backend: &dyn Backend, target: &Target) -> SyncResult<usize> {
        let lock = self.session_sync_lock(&target.local);
        let _running = lock.lock().await;
        if !target.deleted {
            let current = local(self.store().sync_target(&target.local))?;
            // A delete or keyed recreation while queued cannot upload this stale incarnation.
            if current.as_ref().is_none_or(|current| current.sync_id != target.sync_id) {
                return Ok(0);
            }
            // The session server took the session while it was queued: its sealed copy is gone for good.
            if self.sealed_copy_gone(backend.identity(), &target.sync_id) {
                return Ok(0);
            }
        }
        local(self.store().sync_touch(target))?;
        if target.deleted {
            if !self.sync_current(backend) {
                return Err(FailureKind::IdentityChanged);
            }
            remote(backend.delete(&target.sync_id)).await?;
            local(self.store().sync_forget(target))?;
            return Ok(0);
        }
        let mut policy = self.sync_policy(backend).await?;
        // Resolve an uncertain commit before using a new key. A lost response must not change a retried payload.
        let head = remote(backend.head(&target.sync_id)).await?;
        if !self.sync_current(backend) {
            return Err(FailureKind::IdentityChanged);
        }
        let confirmed = self.store().sync_reconcile(target, head)?;
        let target = local(self.store().sync_target(&target.local))?.ok_or(FailureKind::LocalStore)?;
        let pending = local(self.store().sync_pending(&target.local))?;
        let batch = match pending {
            Some(batch) => {
                if batch.policy != policy {
                    // Do not replace uncertain ciphertext with usage-only rows, or silently wrap it for new readers.
                    return Err(FailureKind::PolicyChanged);
                }
                batch
            }
            None => {
                let (header, agent, rows) = self.store().sync_raw(&target)?;
                let rows: Vec<RawEvent> = rows.into_iter().map(|row| sealable(&header, row)).collect();
                if rows.is_empty() {
                    if target.epoch.is_some() && policy != ContentPolicy::NeverLeaves {
                        // Pairing can happen after the final event. Reuse the verified key path without an append.
                        let key = remote(backend.key(&target.sync_id, target.epoch, policy)).await?;
                        validate_epoch(&target, key.epoch())?;
                        if self.sync_policy(backend).await? != policy {
                            return Err(FailureKind::PolicyChanged);
                        }
                        self.store().sync_epoch(&target, key.epoch())?;
                    }
                    return Ok(confirmed);
                }
                // Refuse invalid observations and an oversized first payload before publishing locked keys.
                for row in &rows {
                    metadata(&row.body)?;
                }
                if policy != ContentPolicy::NeverLeaves {
                    plaintext(&header, &rows[0])?;
                }
                let key = if policy == ContentPolicy::NeverLeaves {
                    None
                } else {
                    let key = remote(backend.key(&target.sync_id, target.epoch, policy)).await?;
                    validate_epoch(&target, key.epoch())?;
                    Some(key)
                };
                let batch = seal_batch(&target, header, agent, rows, policy, key.as_deref())?;
                local(self.store().sync_stage(&target, &batch))?;
                batch
            }
        };
        // Policy and identity may change during key preparation or a long offline recovery.
        policy = self.sync_policy(backend).await?;
        if policy != batch.policy {
            return Err(FailureKind::PolicyChanged);
        }
        // A side chat is only its opener's: Gateway stores it private before any of its content. Under `NeverLeaves`
        // no key was stored, so Gateway knows the thread only after its first append; it turns private right after.
        let side_chat = local(self.record(&target.local))?.summary.side_chat;
        if side_chat && batch.policy != ContentPolicy::NeverLeaves {
            remote(backend.set_private(&target.sync_id)).await?;
        }
        let through = match remote(backend.append(batch.clone())).await {
            Err(FailureKind::AcpAgentUnsupported) => {
                // Gateway rejected the body before append. Keep the binding and local events for the next launch.
                local(self.store().sync_unstage(&target))?;
                return Err(FailureKind::AcpAgentUnsupported);
            }
            Err(FailureKind::KeyRotated) => {
                // Gateway refuses a whole upload and stores none of it, so its new events are certainly not stored.
                // Only this definite refusal replaces staged ciphertext; an uncertain failure still retries it unchanged.
                let head = remote(backend.head(&target.sync_id)).await?;
                if !self.sync_current(backend) {
                    return Err(FailureKind::IdentityChanged);
                }
                self.store().sync_reconcile(&target, head)?;
                let target = local(self.store().sync_target(&target.local))?.ok_or(FailureKind::LocalStore)?;
                local(self.store().sync_unstage(&target))?;
                return Err(FailureKind::KeyRotated);
            }
            other => other?,
        };
        if side_chat && batch.policy == ContentPolicy::NeverLeaves {
            remote(backend.set_private(&target.sync_id)).await?;
        }
        if !self.sync_current(backend) {
            return Err(FailureKind::IdentityChanged);
        }
        let advanced = self.store().sync_ack(&target, through)?;
        Ok(confirmed + advanced)
    }
}

fn validate_epoch(target: &Target, epoch: u64) -> SyncResult<()> {
    if epoch > i64::MAX as u64
        || target.epoch.is_none() && epoch != 0
        || target.epoch.is_some_and(|previous| epoch < previous)
    {
        return Err(FailureKind::InvalidEpoch);
    }
    Ok(())
}

fn seal_batch(
    target: &Target,
    header: PrivateThread,
    agent: crate::event::SessionAgent,
    rows: Vec<RawEvent>,
    policy: ContentPolicy,
    key: Option<&dyn ContentKey>,
) -> SyncResult<Batch> {
    let mut batch = Batch {
        thread: target.sync_id.clone(),
        policy,
        events: Vec::new(),
    };
    let mut size = 256;
    for row in rows {
        let seq = u64::try_from(row.seq - 1).map_err(|_| FailureKind::LocalStore)?;
        let (usage, status) = metadata(&row.body)?;
        let sealed = match key {
            Some(key) => {
                let bytes = match plaintext(&header, &row) {
                    Ok(bytes) => bytes,
                    Err(FailureKind::TooLarge) if !batch.events.is_empty() => break,
                    Err(error) => return Err(error),
                };
                let sealed = key
                    .seal(&target.sync_id, seq, &bytes)
                    .map_err(|_| FailureKind::Unavailable)?;
                if sealed.len() > MAX_PLAINTEXT + 1024 {
                    return Err(FailureKind::TooLarge);
                }
                Some(base64::engine::general_purpose::STANDARD.encode(sealed))
            }
            None => None,
        };
        let event = Event {
            seq,
            at: row.at,
            agent,
            usage,
            status,
            epoch: key.map(ContentKey::epoch),
            sealed,
        };
        let bytes = serde_json::to_vec(&event).map_err(|_| FailureKind::LocalStore)?.len();
        if size + bytes > MAX_BATCH_BYTES {
            if batch.events.is_empty() {
                return Err(FailureKind::TooLarge);
            }
            break;
        }
        size += bytes;
        batch.events.push(event);
    }
    Ok(batch)
}

/// `row`, or its placeholder when its plaintext is too large to seal ([`too_large`]): the thread goes on past it.
pub(crate) fn sealable(header: &PrivateThread, row: RawEvent) -> RawEvent {
    match plaintext(header, &row) {
        Err(FailureKind::TooLarge) => {
            let body = too_large::placeholder_of(&row.body);
            RawEvent { body, ..row }
        }
        _ => row,
    }
}

fn plaintext(header: &PrivateThread, row: &RawEvent) -> SyncResult<Vec<u8>> {
    let plaintext = Plaintext {
        version: 1,
        at: row.at,
        thread: PrivateThread {
            origin: header.origin.clone(),
            local_id: header.local_id.clone(),
            title: header.title.clone(),
            project_name: header.project_name.clone(),
            project_path: header.project_path.clone(),
        },
        event_json: row.body.clone(),
    };
    let bytes = serde_json::to_vec(&plaintext).map_err(|_| FailureKind::LocalStore)?;
    if bytes.len() > MAX_PLAINTEXT {
        return Err(FailureKind::TooLarge);
    }
    Ok(bytes)
}

fn metadata(body: &str) -> SyncResult<(Option<Usage>, Option<Status>)> {
    let event: serde_json::Value = serde_json::from_str(body).map_err(|_| FailureKind::InvalidMetadata)?;
    let usage = if event["kind"] == "usage" {
        let count = |name: &str| event[name].as_u64().ok_or(FailureKind::InvalidMetadata);
        let model = event["model"]
            .as_str()
            .filter(|model| !model.is_empty() && model.len() <= 256)
            .ok_or(FailureKind::InvalidMetadata)?
            .to_string();
        let cost = event["costUsd"]
            .as_number()
            .filter(|number| number.as_f64().is_some_and(|n| n >= 0.0))
            .ok_or(FailureKind::InvalidMetadata)?;
        Some(Usage {
            model,
            input_tokens: count("inputTokens")?,
            output_tokens: count("outputTokens")?,
            cache_read_tokens: count("cacheReadTokens")?,
            cache_write_tokens: count("cacheWriteTokens")?,
            cost_usd: decimal(&cost.to_string())?,
        })
    } else {
        None
    };
    let status = match event["kind"].as_str() {
        Some("turnStart") => Some(Status::Running),
        Some("turnEnd") => match event["status"].as_str() {
            Some("completed") => Some(Status::Completed),
            Some("interrupted") => Some(Status::Interrupted),
            Some("error") => Some(Status::Error),
            _ => None,
        },
        _ => None,
    };
    Ok((usage, status))
}

/// Preserve JSON's decimal value without introducing exponent notation or an additional floating-point rounding.
fn decimal(number: &str) -> SyncResult<String> {
    let Some((mantissa, exponent)) = number.split_once(['e', 'E']) else {
        return Ok(number.to_string());
    };
    let exponent: i32 = exponent.parse().map_err(|_| FailureKind::InvalidMetadata)?;
    let point = mantissa.find('.').unwrap_or(mantissa.len()) as i32 + exponent;
    let digits = mantissa.replace('.', "");
    if point <= 0 {
        Ok(format!("0.{}{}", "0".repeat((-point) as usize), digits))
    } else if point as usize >= digits.len() {
        Ok(format!("{}{}", digits, "0".repeat(point as usize - digits.len())))
    } else {
        let (left, right) = digits.split_at(point as usize);
        Ok(format!("{left}.{right}"))
    }
}

/// One live command stream counted in [`Workbench::command_backstop_waits`] while this is held.
struct LiveStream<'a>(&'a std::sync::atomic::AtomicUsize);

impl<'a> LiveStream<'a> {
    fn open(count: &'a std::sync::atomic::AtomicUsize) -> Self {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        LiveStream(count)
    }
}

impl Drop for LiveStream<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
#[path = "session_sync/tests.rs"]
mod tests;

#[cfg(test)]
mod gateway_e2e;

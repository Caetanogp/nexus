//! The loop that keeps one project's cache synced while the app runs: a pass at start, after each wake signal or
//! nudge, and on a slow timer, with the wake signal reconnected while memory syncs.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
use gpui_kit::{App, Task};
use nexus_agent_memory::project::{Access, ProjectCache};
use nexus_client::Client;
use nexus_task::SpawnBoxed;

use tokio::task::AbortHandle;

use super::{Call, Gateway, Reply, Status, cleanup, events, gate, sync_once};

/// The pass between wake signals while memory syncs, paced down while no window has the focus.
const POLL: Duration = Duration::from_secs(60);
/// The longest wait after failed passes.
pub(super) const MOST: Duration = Duration::from_secs(300);

/// The sign-in a sync runs under: the app's account handle, which ends at a sign-out or at another sign-in, even to
/// the same account with the same token.
pub trait SignIn: Send + Sync {
    /// The account this sign-in is in (`projects_mode::scope`), as the app recorded it for this sign-in.
    fn account(&self) -> Option<String>;
    /// Whether this sign-in is still the app's.
    fn current(&self) -> bool;
    /// The client, while this sign-in is the app's.
    fn client(&self) -> Option<Client>;
}

/// Which project to sync, into which cache file, under which sign-in.
#[derive(Clone)]
pub struct Target {
    pub project_id: String,
    pub cache: PathBuf,
    /// The cache folder whose gate the cache opens under (`linked::root`).
    pub root: PathBuf,
    /// A pass runs, each request goes out and each answer is used only while this is the app's sign-in.
    pub sign_in: Arc<dyn SignIn>,
    /// The cache gate's epoch the sync started in ([`gate`]): the cache opens only while it is current.
    pub epoch: u64,
}

impl Target {
    /// Open the cache, making it if need be, while the sync's epoch is current; None once a sign-out or another
    /// sign-in moved it, and while a sign-out's cleanup is unfinished ([`cleanup::cleared`]).
    pub(super) fn open(&self) -> Option<std::io::Result<ProjectCache>> {
        gate::within(&self.root, self.epoch, || {
            cleanup::cleared(&self.root).then(|| ProjectCache::open(&self.cache))
        })
        .flatten()
    }

    /// Open the cache only if it exists, while the sync's epoch is current. None once the epoch moved, or while a
    /// sign-out's cleanup is unfinished; `Ok(None)` when there is no cache; an error when it exists but did not open
    /// (busy, for one), which a caller may try again.
    pub(super) fn open_existing(&self) -> Option<std::io::Result<Option<ProjectCache>>> {
        gate::within(&self.root, self.epoch, || {
            cleanup::cleared(&self.root).then(|| ProjectCache::open_existing(&self.cache))
        })
        .flatten()
    }
}

/// A running sync. Dropping it stops it, its pass and its wake signal included.
pub struct Engine {
    _task: Task<()>,
    nudge: UnboundedSender<()>,
    running: Arc<Running>,
}

/// The sync's work on the runtime, cancelled with the engine.
#[derive(Default)]
struct Running {
    pass: Mutex<Option<AbortHandle>>,
    watch: Mutex<Option<AbortHandle>>,
}

impl Running {
    fn hold(slot: &Mutex<Option<AbortHandle>>, handle: AbortHandle) {
        *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(handle);
    }

    fn abort(slot: &Mutex<Option<AbortHandle>>) {
        if let Some(handle) = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
            handle.abort();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        Running::abort(&self.running.pass);
        Running::abort(&self.running.watch);
    }
}

impl Engine {
    /// Sync now: the person changed a note here.
    pub fn nudge(&self) {
        let _ = self.nudge.unbounded_send(());
    }
}

/// Start syncing `target`. `on_status` hears each pass's result on the app's thread, with the cache's instance after
/// a synced pass, while the sync's sign-in is still the app's. A cache that finished a sync before, with access kept,
/// is reported synced at once, so sessions use its notes while offline.
pub fn start(target: Target, on_status: impl Fn(Status, Option<String>, &mut App) + 'static, cx: &mut App) -> Engine {
    let (nudge, mut nudged) = unbounded::<()>();
    let waker = nudge.clone();
    let running = Arc::new(Running::default());
    let held = running.clone();
    let task = cx.spawn(async move |cx| {
        let restoring = target.clone();
        let restore = crate::runtime::runtime().spawn_blocking_boxed(move || restored(&restoring));
        Running::hold(&held.pass, restore.abort_handle());
        if let Ok(Some(instance)) = restore.await
            && target.sign_in.current()
        {
            cx.update(|cx| on_status(Status::Synced, Some(instance), cx));
        }
        let watching = Arc::new(AtomicBool::new(false));
        let stream_failures = Arc::new(AtomicU32::new(0));
        let mut failures = 0u32;
        loop {
            let (status, instance) = match target.sign_in.client() {
                Some(client) => {
                    let gateway = Fenced::new(client.clone(), target.sign_in.clone());
                    let pass = crate::runtime::runtime().spawn_boxed(once(gateway, target.clone()));
                    Running::hold(&held.pass, pass.abort_handle());
                    let (status, instance) = pass.await.unwrap_or((Status::Retry, None));
                    if status == Status::Synced && !watching.swap(true, Ordering::SeqCst) {
                        let stream = Stream {
                            project: target.project_id.clone(),
                            nudge: waker.clone(),
                            watching: watching.clone(),
                            failures: stream_failures.clone(),
                        };
                        Running::hold(&held.watch, watch(client, stream));
                    }
                    (status, instance)
                }
                // Signed out, or signed in again: this cache's edits never go out under another sign-in.
                None => (Status::Retry, None),
            };
            // A pass that ended after its sign-in did tells nothing about the sign-in now.
            if !target.sign_in.current() {
                return;
            }
            failures = if status == Status::Retry { failures + 1 } else { 0 };
            cx.update(|cx| on_status(status, instance, cx));
            let wait = crate::wakeups::pace(next_wait(status, failures), cx);
            let timer = cx.background_executor().timer(wait).fuse();
            futures::pin_mut!(timer);
            futures::select! {
                _ = timer => {}
                _ = nudged.next() => {}
            }
        }
    });
    Engine {
        _task: task,
        nudge,
        running,
    }
}

/// The instance of a cache that finished a sync at some time, while it keeps read access or memory is off; None for
/// a first sync. A cursor that expired since, with its new snapshot not read yet, still leaves the notes it brought.
fn restored(target: &Target) -> Option<String> {
    let cache = target.open_existing()?.ok()??;
    let open = cache.access().ok()? != Access::None || cache.memory_off().ok()?;
    open.then(|| synced_instance(&cache)).flatten()
}

/// The cache's instance once it finished a sync at some time.
fn synced_instance(cache: &ProjectCache) -> Option<String> {
    cache
        .finished_a_sync()
        .ok()?
        .then(|| cache.instance().ok().flatten())
        .flatten()
}

/// The client, refusing each request while the sync's sign-in is not the app's, and each answer that arrives after it
/// ended: a pass that began before a sign-out or a new sign-in sends and uses nothing after it.
pub(super) struct Fenced<G> {
    inner: G,
    current: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Fenced<Client> {
    pub(super) fn new(client: Client, sign_in: Arc<dyn SignIn>) -> Self {
        Fenced {
            inner: client,
            current: Box::new(move || sign_in.current()),
        }
    }
}

const SIGN_IN_ENDED: &str = "the sign-in changed";

impl<G: Gateway> Gateway for Fenced<G> {
    fn call(&self, call: Call) -> BoxFuture<'_, Result<Reply, String>> {
        Box::pin(async move {
            if !(self.current)() {
                return Err(SIGN_IN_ENDED.to_owned());
            }
            let reply = Gateway::call(&self.inner, call).await;
            if !(self.current)() {
                return Err(SIGN_IN_ENDED.to_owned());
            }
            reply
        })
    }
}

/// One pass on a freshly opened cache, so a removed or replaced file is followed at once. A synced pass also gives
/// the cache's instance, which binds the sessions launched on it.
async fn once(gateway: Fenced<Client>, target: Target) -> (Status, Option<String>) {
    let mut cache = match target.open() {
        Some(Ok(cache)) => cache,
        // A sign-out or another sign-in since the sync started: its cache is not this pass's to make.
        None => return (Status::Retry, None),
        Some(Err(error)) => {
            log::warn!("project memory: the cache did not open: {}", error.kind());
            return (Status::Retry, None);
        }
    };
    match sync_once(&mut cache, &gateway, &target.project_id, now).await {
        Ok(Status::Synced) => match cache.instance() {
            Ok(Some(instance)) => (Status::Synced, Some(instance)),
            _ => (Status::Retry, None),
        },
        // Off keeps a synced cache's notes: its sessions keep their tools, which say memory is off.
        Ok(Status::Off) => (Status::Off, synced_instance(&cache)),
        Ok(status) => (status, None),
        Err(error) => {
            log::warn!("project memory: a sync pass failed: {}", error.kind());
            (Status::Retry, None)
        }
    }
}

/// A wake signal's state, shared by the watches one engine makes in turn.
struct Stream {
    project: String,
    nudge: UnboundedSender<()>,
    watching: Arc<AtomicBool>,
    /// Watches in a row that ended within [`STREAM_LIVED`].
    failures: Arc<AtomicU32>,
}

/// A watch that lasted this long was working; one that ended sooner backs off before the next.
const STREAM_LIVED: Duration = Duration::from_secs(60);

/// Watch the wake signal until it ends; each event nudges the loop. When it ends the loop is nudged too, since a
/// reconnect pulls, and the next synced pass watches again. A stream that keeps failing waits longer each time first.
fn watch(client: Client, stream: Stream) -> AbortHandle {
    let wake = stream.nudge.clone();
    let task = crate::runtime::runtime().spawn_boxed(async move {
        let began = std::time::Instant::now();
        let ended = events::watch(client, stream.project, move || {
            let _ = wake.unbounded_send(());
        })
        .await;
        log::debug!("project memory: the wake signal ended: {ended:?}");
        let failures = if began.elapsed() >= STREAM_LIVED {
            stream.failures.store(0, Ordering::SeqCst);
            0
        } else {
            stream.failures.fetch_add(1, Ordering::SeqCst) + 1
        };
        if let Some(wait) = backoff(failures) {
            tokio::time::sleep(wait).await;
        }
        stream.watching.store(false, Ordering::SeqCst);
        let _ = stream.nudge.unbounded_send(());
    });
    task.abort_handle()
}

/// How long to wait before trying again after `failures` failures in a row: 5 s, doubling, at most [`MOST`].
pub(super) fn backoff(failures: u32) -> Option<Duration> {
    (failures > 0).then(|| (Duration::from_secs(5) * 2u32.saturating_pow((failures - 1).min(6))).min(MOST))
}

/// How long to wait before the next pass.
fn next_wait(status: Status, failures: u32) -> Duration {
    match status {
        Status::Synced => POLL,
        Status::Off | Status::NoAccess => MOST,
        Status::NotOn => MOST * 6,
        Status::Retry => backoff(failures).unwrap_or(Duration::from_secs(5)),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

//! A cloud machine's own browser for its agents. On a cloud machine the host serves `nexus_browser` itself
//! ([`crate::app_relay::AppRelay::browse_here`]), on a headless Chromium on the machine, instead of relaying each call
//! to the person's app. The tools, their names and their answers are the app's
//! (`nexus_workbench::browser_routing::server`).
//!
//! - One browser per session, started on its first browser call ([`launch`]), with an empty profile of its own under
//!   the host's folder. It closes after [`IDLE`] without a call, and at most [`MAX_BROWSERS`] run at once: the one idle
//!   longest closes for a new one. When an action runs on each of them, the new one waits for the first to end, up to
//!   [`WAIT`].
//! - One action runs on a session's browser at a time; another call waits for it, up to [`WAIT`], as in the app.
//! - After each action, the host pushes the session's tabs to the app (`machine::EVENT`), with no image. The app asks
//!   for a frame (`machine::FRAME_CALL`, [`Browsers::frame`]) only while it shows that session's Browser tab.
//!
//! See [#1433](https://github.com/nexus-xyz/nexus/issues/1433) for the design.

mod devtools;
pub(crate) mod launch;
mod machine;

use nexus_task::SpawnBoxed;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use nexus_workbench::browser_routing::machine::{EVENT, Frame, FrameAsk, Tabs};
use nexus_workbench::browser_routing::server;
use serde_json::{Value, json};

use crate::server::Hub;
use launch::{Chromium, Launch};
use machine::Machine;

/// How long a session's browser stays open without a call.
pub const IDLE: Duration = Duration::from_secs(15 * 60);
/// The most browsers that run on the machine at once.
pub const MAX_BROWSERS: usize = 3;
/// How often idle browsers are looked for.
const SWEEP: Duration = Duration::from_secs(60);

/// How long a call waits for the session's action in progress (`nexus_browser::control::WAIT`), and for a browser to
/// become idle when [`MAX_BROWSERS`] run.
pub const WAIT: Duration = Duration::from_secs(30);
const BUSY: &str = "Another browser action still runs after 30 seconds. Try again when it ends.";
const FULL: &str = "The cloud machine runs as many browsers as it can, and none came free within 30 seconds. Try again \
                    when another session's browser is idle.";
/// How often a call that waits for a browser to become idle looks again.
const LOOK: Duration = Duration::from_millis(100);

/// A session's place: its browser, once started, and when it was last used.
#[derive(Default)]
struct Slot {
    /// Held while an action runs.
    acting: tokio::sync::Mutex<()>,
    machine: Mutex<Option<Arc<Machine>>>,
    used: Mutex<Option<Instant>>,
}

/// The machine's browsers, by session.
pub struct Browsers {
    hub: Hub,
    dir: PathBuf,
    runtime: tokio::runtime::Handle,
    launcher: Arc<dyn Launch>,
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    /// Held from making room until the new browser runs, so two calls never take the same room.
    starting: tokio::sync::Mutex<()>,
    seq: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Browsers {
    /// The machine's browsers, with their profiles under `dir`. A profile left there by a host that stopped goes now.
    /// Called on the host's runtime.
    pub fn new(hub: Hub, dir: PathBuf) -> Arc<Browsers> {
        Self::with_launcher(hub, dir, Arc::new(Chromium))
    }

    pub(crate) fn with_launcher(hub: Hub, dir: PathBuf, launcher: Arc<dyn Launch>) -> Arc<Browsers> {
        let _ = std::fs::remove_dir_all(&dir);
        let browsers = Arc::new(Browsers {
            hub,
            dir,
            runtime: tokio::runtime::Handle::current(),
            launcher,
            slots: Mutex::default(),
            starting: tokio::sync::Mutex::default(),
            seq: AtomicU64::new(first_seq()),
        });
        let weak: Weak<Browsers> = Arc::downgrade(&browsers);
        browsers.runtime.spawn_boxed(async move {
            loop {
                tokio::time::sleep(SWEEP).await;
                let Some(browsers) = weak.upgrade() else { break };
                browsers.close_idle(IDLE).await;
            }
        });
        browsers
    }

    /// The answer to one `nexus_browser` message of session `thread`'s agent. Runs on the app socket's own thread.
    pub fn answer(&self, thread: &str, message: &Value) -> Value {
        self.runtime.block_on(self.answer_async(thread, message))
    }

    pub(crate) async fn answer_async(&self, thread: &str, message: &Value) -> Value {
        server::handle(message, env!("CARGO_PKG_VERSION"), |name, args| async move {
            self.perform(thread, &name, &args).await
        })
        .await
        .unwrap_or(Value::Null)
    }

    async fn perform(&self, thread: &str, name: &str, args: &Value) -> Result<Value, String> {
        let slot = self.slot(thread);
        let Ok(_acting) = tokio::time::timeout(WAIT, slot.acting.lock()).await else {
            return Err(BUSY.into());
        };
        *lock(&slot.used) = Some(Instant::now());
        let machine = self.machine(thread, &slot).await?;
        let result = machine.perform(name, args).await;
        *lock(&slot.used) = Some(Instant::now());
        self.push(thread, Some(&machine));
        result
    }

    /// A frame of session `thread`'s browser for the app (`machine::FRAME_CALL`).
    pub async fn frame(&self, args: Value) -> Result<Value, String> {
        let ask: FrameAsk = serde_json::from_value(args).map_err(|error| format!("Not a frame request: {error}."))?;
        let machine = lock(&self.slots)
            .get(&ask.thread)
            .and_then(|slot| lock(&slot.machine).clone())
            .ok_or("No browser runs for this session on the machine.")?;
        // Read before the capture: an action that ends meanwhile makes this frame old, and the app asks again.
        let seq = self.seq.load(Ordering::SeqCst);
        let (tab, data) = machine.frame(ask.tab.as_deref()).await?;
        let frame = Frame {
            tab,
            media_type: "image/jpeg".into(),
            data,
            seq,
        };
        serde_json::to_value(frame).map_err(|error| error.to_string())
    }

    fn slot(&self, thread: &str) -> Arc<Slot> {
        lock(&self.slots).entry(thread.to_string()).or_default().clone()
    }

    /// Session `thread`'s browser, started when it has none or it closed. Called with its slot's action held.
    async fn machine(&self, thread: &str, slot: &Slot) -> Result<Arc<Machine>, String> {
        if let Some(machine) = lock(&slot.machine).clone().filter(|machine| machine.open()) {
            return Ok(machine);
        }
        let Ok(_starting) = tokio::time::timeout(WAIT, async {
            let starting = self.starting.lock().await;
            while !self.make_room(thread).await {
                tokio::time::sleep(LOOK).await;
            }
            starting
        })
        .await
        else {
            return Err(FULL.into());
        };
        std::fs::create_dir_all(&self.dir).map_err(|error| format!("The browser has no profile folder: {error}"))?;
        restrict(&self.dir);
        let profile = tempfile::Builder::new()
            .prefix("profile-")
            .tempdir_in(&self.dir)
            .map_err(|error| format!("The browser has no profile folder: {error}"))?;
        let launched = self.launcher.launch(profile.path().to_path_buf()).await?;
        let machine = Arc::new(Machine::start(launched, Some(profile)).await?);
        *lock(&slot.machine) = Some(machine.clone());
        Ok(machine)
    }

    /// Closes the browser idle longest when [`MAX_BROWSERS`] already run, other than `thread`'s. Whether there is room
    /// now: there is none while an action runs on each of them.
    async fn make_room(&self, thread: &str) -> bool {
        let others: Vec<(String, Arc<Slot>)> = lock(&self.slots)
            .iter()
            .filter(|(of, slot)| of.as_str() != thread && lock(&slot.machine).is_some())
            .map(|(of, slot)| (of.clone(), slot.clone()))
            .collect();
        if others.len() < MAX_BROWSERS {
            return true;
        }
        let mut idle: Vec<_> = others
            .into_iter()
            .map(|(of, slot)| {
                let used = *lock(&slot.used);
                (used, of, slot)
            })
            .collect();
        idle.sort_by_key(|(used, ..)| *used);
        for (_, of, slot) in idle {
            if self.close_slot(&of, &slot).await {
                return true;
            }
        }
        false
    }

    /// Closes session `thread`'s browser when no action runs on it. Whether it closed.
    async fn close_slot(&self, thread: &str, slot: &Slot) -> bool {
        let Ok(_acting) = slot.acting.try_lock() else {
            return false;
        };
        let machine = lock(&slot.machine).take();
        if let Some(machine) = machine {
            machine.close().await;
            self.push(thread, None);
        }
        true
    }

    /// Closes every browser idle for `idle` or longer.
    pub(crate) async fn close_idle(&self, idle: Duration) {
        let slots: Vec<(String, Arc<Slot>)> = lock(&self.slots)
            .iter()
            .map(|(of, slot)| (of.clone(), slot.clone()))
            .collect();
        for (thread, slot) in slots {
            let stale = lock(&slot.used).is_some_and(|used| used.elapsed() >= idle);
            if stale && lock(&slot.machine).is_some() {
                self.close_slot(&thread, &slot).await;
            }
        }
    }

    /// Tells the app session `thread`'s tabs: `machine`'s, or none when its browser closed.
    fn push(&self, thread: &str, machine: Option<&Machine>) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let tabs = match machine {
            Some(machine) => machine.snapshot(thread, seq),
            None => Tabs {
                thread: thread.into(),
                seq,
                active: None,
                tabs: Vec::new(),
            },
        };
        self.hub
            .push(EVENT, &serde_json::to_value(tabs).unwrap_or_else(|_| json!({})));
    }
}

/// Where the pushes' numbers start: the time in milliseconds. A restarted host then numbers above the one before it,
/// and the app, which drops an older number, keeps its pushes.
fn first_seq() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Only the machine's user reads the profiles.
fn restrict(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

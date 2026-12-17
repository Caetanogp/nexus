//! One OS inhibitor for the app, independent of windows, focus and the selected organization.
//! Each activity that holds the computer awake ([`awake::Hold`]) is read here: turns, background tasks, owed parent
//! turns, linked sessions and wake-ups. Settings › Keep awake chooses which count and for how long ([`gate`]). An
//! unknown service state never declares work finished.
//!
//! Remote control has its own rule (LINK.md, Reliability): while it is on, any agent turn here holds the computer, even
//! with the switch above off, so a phone's turn is not cut by idle sleep. "Keep this computer awake while Remote control
//! is on" holds it the whole time Remote control is on; on a laptop, only while on power. Only idle sleep is blocked:
//! a sleep the person asks for still happens.

use nexus_desktop_ui::format::duration_hours_minutes;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use nexus_desktop_core::keep_awake::KeepAwake;
use nexus_desktop_core::settings::Settings;
use nexus_remote::engine::Engine;
use nexus_workbench::awake::{self, Activity, Hold};
use nexus_workbench::event::ThreadSummary;

mod gate;
pub use gate::Kept;

const POLL: Duration = Duration::from_secs(2);
const GRACE: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(30);
/// How often the worker reads whether Remote control is on and whether the computer runs on power.
const REMOTE_READ: Duration = Duration::from_secs(15);

static WORKER: OnceLock<mpsc::Sender<Command>> = OnceLock::new();
static STATUS: Mutex<Status> = Mutex::new(Status {
    on: false,
    kept: Vec::new(),
    error: None,
    sessions: std::collections::BTreeMap::new(),
    remote_control: false,
});
/// Counts the changes of what holds the computer, for the views that show it (`version`).
static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REQUESTS: AtomicUsize = AtomicUsize::new(0);
/// What holds the computer on connected servers, which the app hands to `start`.
static SERVER_HOLDS: OnceLock<fn() -> Vec<Hold>> = OnceLock::new();

enum Command {
    Check,
    Configure(Choices),
    Runner(Engine),
    Sleep,
    Quit,
}

/// What the worker last decided, for Settings › Keep awake and the sidebar.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The master switch is on.
    pub on: bool,
    /// The holds that keep the computer awake now: empty while it may sleep.
    pub kept: Vec<Kept>,
    /// Why the operating system refused the last time.
    pub error: Option<String>,
    /// The sessions with their own choice, as the worker applies them.
    pub sessions: gate::Sessions,
    /// Remote control's rule holds the computer awake now.
    pub remote_control: bool,
}

pub fn status() -> Status {
    STATUS.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Changes when the switch, what holds the computer, or a session's choice changes: a view redraws then.
pub fn version() -> u64 {
    VERSION.load(Ordering::SeqCst)
}

/// Let it sleep: what holds the computer now holds it no more. New work holds again.
pub fn let_it_sleep() {
    if let Some(worker) = WORKER.get() {
        let _ = worker.send(Command::Sleep);
    }
}

/// A chat or agent API request, including queued startup. Cancellation drops it with its future.
pub struct Request;

impl Request {
    pub fn start() -> Self {
        REQUESTS.fetch_add(1, Ordering::SeqCst);
        wake();
        Self
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        REQUESTS.fetch_sub(1, Ordering::SeqCst);
        wake();
    }
}

fn wake() {
    if let Some(worker) = WORKER.get() {
        let _ = worker.send(Command::Check);
    }
}

/// What Settings › Keep awake and the sessions' menus chose.
#[derive(Debug, Clone, PartialEq)]
struct Choices {
    enabled: bool,
    options: KeepAwake,
    sessions: gate::Sessions,
    /// "Keep this computer awake while Remote control is on".
    remote_control: bool,
}

impl Choices {
    fn of(settings: &Settings) -> Self {
        Choices {
            enabled: settings.keeps_awake(),
            options: settings.keep_awake_options(),
            sessions: settings.keep_awake_sessions.clone(),
            remote_control: settings.keeps_awake_for_remote_control(),
        }
    }
}

/// Whether Remote control is on, and whether the computer runs on power, as last read.
#[derive(Debug, Clone, Copy, Default)]
struct Remote {
    on: bool,
    on_power: bool,
}

impl Remote {
    fn read(engine: Option<&Engine>) -> Remote {
        let on = engine.is_some_and(|engine| {
            nexus_desktop_services::runtime::runtime().block_on(async {
                tokio::time::timeout(Duration::from_secs(3), engine.code_control())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .is_some_and(|settings| settings.available && settings.enabled)
            })
        });
        Remote {
            on,
            on_power: on && on_power(),
        }
    }
}

/// Remote control's rule: Some(true) when it holds the computer now. While Remote control is on, any agent turn here
/// holds it; with the setting on, Remote control itself does, on a laptop only while on power. None: no turn could be
/// read, and nothing else says.
fn remote_holds(remote: Remote, setting: bool, reads: Option<&[gate::Read]>) -> Option<bool> {
    if !remote.on {
        return Some(false);
    }
    if setting && remote.on_power {
        return Some(true);
    }
    reads.map(|reads| {
        reads
            .iter()
            .any(|read| !read.remote && read.hold.activity == Activity::Turn)
    })
}

/// Whether the computer runs on power: a desktop always does; a laptop while plugged in. Unknown counts as on power.
fn on_power() -> bool {
    #[cfg(target_os = "macos")]
    {
        // `pmset -g batt`: "Now drawing from 'AC Power'" or "'Battery Power'".
        std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .ok()
            .map(|output| !String::from_utf8_lossy(&output.stdout).contains("'Battery Power'"))
            .unwrap_or(true)
    }
    #[cfg(target_os = "linux")]
    {
        linux_on_power(std::path::Path::new("/sys/class/power_supply"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        true
    }
}

/// Linux: on power unless a battery discharges and no mains supply is online.
#[cfg(any(target_os = "linux", test))]
fn linux_on_power(dir: &std::path::Path) -> bool {
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap_or_default().trim().to_string();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    let mut mains_online = false;
    let mut discharging = false;
    for entry in entries.flatten() {
        let path = entry.path();
        match read(path.join("type")).as_str() {
            "Mains" if read(path.join("online")) == "1" => mains_online = true,
            "Battery" if read(path.join("status")) == "Discharging" => discharging = true,
            _ => {}
        }
    }
    mains_online || !discharging
}

pub fn configure(settings: &Settings) {
    if let Some(worker) = WORKER.get() {
        let _ = worker.send(Command::Configure(Choices::of(settings)));
    }
}

/// One line for a hold that keeps the computer awake now: what it is, its session, and when it stops by itself.
pub fn describe(kept: &Kept, now: i64) -> String {
    let hold = &kept.hold;
    let what = match (hold.activity, hold.title.trim()) {
        (Activity::Turn, "") => "A turn".to_string(),
        (Activity::Turn, title) => title.to_string(),
        (Activity::Command, "") => "A background command".into(),
        (Activity::Command, title) => format!("Background command {title}"),
        (Activity::Wakeup, _) => "A wake-up".into(),
        (Activity::Subagent, "") => "A background sub-agent".into(),
        (Activity::Subagent, title) => format!("Sub-agent {title}"),
        (Activity::Linked, _) => "Waiting on subsessions".into(),
    };
    let session = match hold.session.trim() {
        "" => String::new(),
        session => format!(" in {session}"),
    };
    let left = kept
        .ends_at
        .map(|ends| format!(" · {} left", duration_hours_minutes((ends - now).max(0))))
        .unwrap_or_default();
    format!("{what}{session}{left}")
}

pub fn runner(engine: Engine) {
    if let Some(worker) = WORKER.get() {
        let _ = worker.send(Command::Runner(engine));
    }
}

/// Why the operating system refused to keep the computer awake, for the page; None while nothing went wrong.
pub fn problem() -> Option<String> {
    status()
        .error
        .map(|error| format!("Could not keep this computer awake: {error}. Retrying automatically."))
}

/// Start the worker. `server_holds` reads what holds the computer on connected servers (`machines` in the app).
pub fn start(cx: &mut gpui_kit::App, server_holds: fn() -> Vec<Hold>) {
    let (tx, rx) = mpsc::channel();
    if WORKER.set(tx).is_err() {
        return;
    }
    let _ = SERVER_HOLDS.set(server_holds);
    let choices = Choices::of(&nexus_desktop_services::desktop_settings::load());
    // Keep creation and destruction on this thread: Windows execution state belongs to its calling thread.
    std::thread::Builder::new()
        .name("nexus-keep-awake".into())
        .spawn(move || run(rx, choices))
        .expect("the keep-awake worker starts");
    cx.on_app_quit(|_| {
        if let Some(worker) = WORKER.get() {
            let _ = worker.send(Command::Quit);
        }
        async {}
    })
    .detach();
}

/// A server session's holds: a turn, an approval, anything its agent left running (background sub-agents and commands,
/// an owed turn), linked sessions it waits on, and a wake-up it set.
pub fn summary_holds(summary: &ThreadSummary) -> Vec<Hold> {
    awake::of_summary(summary, nexus_workbench::now_ms(), awake::default_grace())
}

/// Work no session owns, or work whose kind an older service does not say.
fn unattributed(title: &str) -> Hold {
    Hold {
        thread: String::new(),
        session: String::new(),
        activity: Activity::Turn,
        title: title.into(),
        since: None,
        until: None,
    }
}

/// The background service's holds. Older services send only activeWork, and older still only their running sessions:
/// they still give a conservative answer.
fn service_holds(value: &serde_json::Value) -> Option<Vec<Hold>> {
    if let Some(holds) = value.get("holds").cloned() {
        return serde_json::from_value(holds).ok();
    }
    let active = value
        .get("activeWork")
        .and_then(serde_json::Value::as_bool)
        .or_else(|| {
            value
                .get("sessions")
                .and_then(serde_json::Value::as_array)
                .map(|sessions| !sessions.is_empty())
        })?;
    Some(if active {
        vec![unattributed("Agents are working")]
    } else {
        Vec::new()
    })
}

/// Everything that holds the computer awake now, before Settings › Keep awake. None: the background service did not
/// answer, and nothing else holds.
fn holds(engine: Option<&Engine>) -> Option<Vec<gate::Read>> {
    let remote = |hold| gate::Read { hold, remote: true };
    let here = |hold| gate::Read { hold, remote: false };
    let mut holds: Vec<gate::Read> = SERVER_HOLDS
        .get()
        .map(|read| read())
        .unwrap_or_default()
        .into_iter()
        .map(remote)
        .collect();
    if REQUESTS.load(Ordering::SeqCst) > 0 {
        holds.push(here(unattributed("A chat request")));
    }
    let Some(engine) = engine else { return Some(holds) };
    let Some(remote) = engine.remote() else {
        holds.extend(engine.workbench().holds().into_iter().map(here));
        return Some(holds);
    };
    let service = nexus_desktop_services::runtime::runtime().block_on(async {
        tokio::time::timeout(
            Duration::from_secs(3),
            remote.call("host_status", serde_json::Value::Null),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .as_ref()
        .and_then(service_holds)
    });
    match service {
        Some(service) => holds.extend(service.into_iter().map(here)),
        // Unknown: work seen elsewhere still holds, and an unknown state never declares work finished.
        None if holds.is_empty() => return None,
        None => {}
    }
    Some(holds)
}

fn run(rx: mpsc::Receiver<Command>, mut choices: Choices) {
    let mut engine = None;
    let mut controller = Controller::default();
    let mut gate = gate::Gate::default();
    let mut kept: Vec<Kept> = Vec::new();
    let mut remote = Remote::default();
    let mut remote_read: Option<Instant> = None;
    loop {
        let command = rx.recv_timeout(POLL);
        match command {
            Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Check) => {}
            Ok(Command::Configure(next)) => {
                // The display choice is part of the inhibitor: take a new one with it.
                if next.options.display != choices.options.display {
                    controller.guard = None;
                }
                choices = next;
            }
            Ok(Command::Runner(runner)) => engine = Some(runner),
            Ok(Command::Sleep) => gate.sleep(&kept),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if remote_read.is_none_or(|at| at.elapsed() >= REMOTE_READ) {
            remote = Remote::read(engine.as_ref());
            remote_read = Some(Instant::now());
        }
        let enabled = choices.enabled;
        let reads = if enabled || remote.on {
            holds(engine.as_ref())
        } else {
            Some(Vec::new())
        };
        let remote_busy = remote_holds(remote, choices.remote_control, reads.as_deref());
        let busy = if enabled {
            reads.map(|reads| {
                kept = gate.apply(reads, &choices.options, &choices.sessions, nexus_workbench::now_ms());
                !kept.is_empty()
            })
        } else {
            kept.clear();
            Some(false)
        };
        let busy = match (busy, remote_busy) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        };
        let display = choices.options.display;
        let result = controller.update(Instant::now(), enabled || remote.on, busy, || {
            NativeGuard::acquire(display)
        });
        let mut status = STATUS.lock().unwrap_or_else(|p| p.into_inner());
        let shown = if controller.guard.is_some() {
            kept.clone()
        } else {
            Vec::new()
        };
        let keys = |kept: &[Kept]| kept.iter().map(|kept| kept.hold.key()).collect::<Vec<_>>();
        let for_remote = controller.guard.is_some() && remote_busy == Some(true);
        if status.on != enabled
            || keys(&status.kept) != keys(&shown)
            || status.sessions != choices.sessions
            || status.remote_control != for_remote
        {
            VERSION.fetch_add(1, Ordering::SeqCst);
        }
        status.on = enabled;
        status.kept = shown;
        status.sessions = choices.sessions.clone();
        status.remote_control = for_remote;
        if let Err(error) = result {
            log::warn!("keep awake: {error}");
            status.error = Some(error);
        } else if controller.guard.is_some() || !(enabled || remote.on) || busy == Some(false) {
            status.error = None;
        }
    }
    // Dropping the controller releases the OS inhibitor on the thread that acquired it.
}

/// keepawake's Linux destructor unwraps the D-Bus release. A desktop bus restart must not kill our worker.
struct NativeGuard(Option<keepawake::KeepAwake>);

impl NativeGuard {
    fn acquire(display: bool) -> Result<Self, String> {
        std::panic::catch_unwind(|| {
            keepawake::Builder::default()
                .display(display)
                .idle(true)
                .app_name("Nexus")
                .app_reverse_domain("xyz.nexus.desktop")
                .reason("Agents are working in Nexus")
                .create()
                .map(|guard| Self(Some(guard)))
                .map_err(|error| error.to_string())
        })
        .unwrap_or_else(|_| Err("The operating system's inhibition service failed".into()))
    }
}

impl Drop for NativeGuard {
    fn drop(&mut self) {
        if let Some(guard) = self.0.take() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(guard)));
        }
    }
}

struct Controller<G> {
    guard: Option<G>,
    idle_since: Option<Instant>,
    retry_at: Option<Instant>,
}

impl<G> Default for Controller<G> {
    fn default() -> Self {
        Self {
            guard: None,
            idle_since: None,
            retry_at: None,
        }
    }
}

impl<G> Controller<G> {
    fn update(
        &mut self,
        now: Instant,
        enabled: bool,
        busy: Option<bool>,
        acquire: impl FnOnce() -> Result<G, String>,
    ) -> Result<(), String> {
        if !enabled {
            self.guard = None;
            self.idle_since = None;
            self.retry_at = None;
            return Ok(());
        }
        match busy {
            None => {
                // No confirmed idle period spans a disconnect.
                self.idle_since = None;
                return Ok(());
            }
            Some(false) => {
                if now.duration_since(*self.idle_since.get_or_insert(now)) >= GRACE {
                    self.guard = None;
                    self.retry_at = None;
                }
                return Ok(());
            }
            Some(true) => self.idle_since = None,
        }
        if self.guard.is_none() && self.retry_at.is_none_or(|retry| now >= retry) {
            match acquire() {
                Ok(guard) => {
                    self.guard = Some(guard);
                    self.retry_at = None;
                }
                Err(error) => {
                    self.retry_at = Some(now + RETRY);
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct Guard(Arc<AtomicUsize>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn overlapping_work_disconnect_and_parent_handoff_keep_one_guard() {
        let count = Arc::new(AtomicUsize::new(0));
        let acquire = || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Guard(count.clone()))
        };
        let mut controller = Controller::default();
        let now = Instant::now();
        for (seconds, busy) in [
            (0, Some(true)),
            (1, Some(true)),
            (2, Some(false)),
            (4, Some(true)),
            (5, None),
        ] {
            controller
                .update(now + Duration::from_secs(seconds), true, busy, acquire)
                .unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 1);
        }
        controller
            .update(now + Duration::from_secs(30), true, Some(false), acquire)
            .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        controller
            .update(now + Duration::from_secs(35), true, Some(false), acquire)
            .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 0);
        controller
            .update(now + Duration::from_secs(36), true, Some(true), acquire)
            .unwrap();
        controller
            .update(now + Duration::from_secs(36), false, None, acquire)
            .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn failed_acquisition_retries_and_quit_releases() {
        let mut controller = Controller::<()>::default();
        let now = Instant::now();
        assert!(
            controller
                .update(now, true, Some(true), || Err("unavailable".into()))
                .is_err()
        );
        controller
            .update(now + POLL, true, Some(true), || panic!("must back off"))
            .unwrap();
        controller.update(now + RETRY, true, Some(true), || Ok(())).unwrap();
        assert!(controller.guard.is_some());
        let count = Arc::new(AtomicUsize::new(1));
        let controller = Controller {
            guard: Some(Guard(count.clone())),
            idle_since: None,
            retry_at: None,
        };
        drop(controller);
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn idle_parent_background_tasks_hidden_children_and_wake_ups_count_as_work() {
        use nexus_workbench::event::{ThreadStatus, Wake};
        use serde_json::json;
        let active = |summary: &ThreadSummary| !summary_holds(summary).is_empty();
        let mut summary: ThreadSummary = serde_json::from_value(json!({
            "id": "child", "projectId": "project", "title": "child", "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
            "nexusSessions": [], "contextTokens": null, "contextWindow": null,
            "createdAt": 0, "updatedAt": 0, "archived": false
        }))
        .unwrap();
        assert!(!active(&summary));
        summary.in_background = true;
        assert!(active(&summary));
        summary.in_background = false;
        summary.waits_on.push("hidden-child".into());
        assert!(active(&summary));
        summary.waits_on.clear();
        // A server session whose only work is a background command keeps the computer awake.
        summary.background = vec![nexus_workbench::event::BackgroundWork {
            kind: nexus_workbench::event::BackgroundKind::Shell,
            title: "cargo test".into(),
            started_at: None,
            waits: true,
        }];
        assert!(active(&summary));
        summary.background.clear();
        // So does an idle session waiting on the wake-up its agent set, until its grace past its time.
        let now = nexus_workbench::now_ms();
        summary.wake = Some(Wake {
            at: now + 600_000,
            set_at: now,
            reason: "watching CI run".into(),
        });
        assert_eq!(
            summary_holds(&summary)
                .iter()
                .map(|hold| hold.activity)
                .collect::<Vec<_>>(),
            vec![Activity::Wakeup]
        );
        summary.wake = Some(Wake {
            at: now - 600_000,
            set_at: now - 1_200_000,
            reason: String::new(),
        });
        assert!(!active(&summary), "a missed wake-up holds no more");
        summary.wake = None;
        summary.parent_thread_id = Some("idle-parent".into());
        summary.archived = true;
        summary.status = ThreadStatus::Running;
        assert!(active(&summary));
        summary.status = ThreadStatus::Idle;
        assert!(!active(&summary));
    }

    #[test]
    fn remote_control_holds_for_a_turn_and_by_its_setting_on_power() {
        let read = |activity, remote| gate::Read {
            hold: Hold {
                thread: "t".into(),
                session: String::new(),
                activity,
                title: String::new(),
                since: None,
                until: None,
            },
            remote,
        };
        let on = Remote {
            on: true,
            on_power: true,
        };
        let battery = Remote {
            on: true,
            on_power: false,
        };
        let turn = [read(Activity::Turn, false)];
        let command = [read(Activity::Command, false)];
        let elsewhere = [read(Activity::Turn, true)];
        assert_eq!(
            remote_holds(Remote::default(), true, Some(&turn)),
            Some(false),
            "Remote control off"
        );
        assert_eq!(remote_holds(battery, false, Some(&turn)), Some(true), "a turn holds");
        assert_eq!(remote_holds(battery, false, Some(&command)), Some(false), "only turns");
        assert_eq!(remote_holds(battery, false, Some(&elsewhere)), Some(false), "only here");
        assert_eq!(remote_holds(battery, false, None), None, "unknown");
        assert_eq!(remote_holds(on, true, Some(&[])), Some(true), "the setting, on power");
        assert_eq!(remote_holds(battery, true, Some(&[])), Some(false), "not on battery");
    }

    #[test]
    fn linux_power_reads_its_supplies() {
        let dir = std::env::temp_dir().join(format!("nexus-power-{}", std::process::id()));
        let supply = |name: &str, files: &[(&str, &str)]| {
            let path = dir.join(name);
            std::fs::create_dir_all(&path).unwrap();
            for (file, text) in files {
                std::fs::write(path.join(file), text).unwrap();
            }
        };
        assert!(linux_on_power(&dir), "no supplies: a desktop");
        supply("BAT0", &[("type", "Battery\n"), ("status", "Discharging\n")]);
        assert!(!linux_on_power(&dir));
        supply("AC", &[("type", "Mains\n"), ("online", "1\n")]);
        assert!(linux_on_power(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn service_reports_its_holds_and_supports_older_hosts() {
        use serde_json::json;
        let count = |value: serde_json::Value| service_holds(&value).map(|holds| holds.len());
        assert_eq!(
            count(json!({"activeWork": true, "holds": [{"thread": "t", "activity": "wakeup", "until": 9}]})),
            Some(1)
        );
        assert_eq!(count(json!({"activeWork": false, "holds": []})), Some(0));
        // Older hosts: activeWork, then their running sessions.
        assert_eq!(count(json!({"activeWork": true, "sessions": []})), Some(1));
        assert_eq!(
            count(json!({"activeWork": false, "sessions": [{"id": "idle"}]})),
            Some(0)
        );
        assert_eq!(count(json!({"sessions": [{"id": "working"}]})), Some(1));
        assert_eq!(count(json!({"sessions": []})), Some(0));
        assert_eq!(count(json!({})), None);
    }
}

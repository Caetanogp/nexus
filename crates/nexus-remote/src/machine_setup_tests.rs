//! A silent update never stops a host while the machine's own setup runs. The host clones and runs the project's setup
//! script with no session open, so its session list is empty, yet stopping it then would cut the setup off.

use std::sync::PoisonError;
use std::sync::atomic::AtomicU32;

use futures::{SinkExt as _, StreamExt as _};
use tokio_tungstenite::tungstenite::Message;

use super::*;

/// A machine that runs the host `running`, for an app that wants `wanted`. Its setup is in `setup` (`None`: a host with
/// no `wb_cloud_setup`).
struct Behind {
    setup: Option<&'static str>,
    running: &'static str,
    wanted: &'static str,
    own_host: bool,
    updates: AtomicU32,
}

impl Link for Behind {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (setup, running, wanted) = (self.setup, self.running, self.wanted);
        nexus_task::spawn(async move {
            let Ok(mut ws) = tokio_tungstenite::accept_async(theirs).await else {
                return;
            };
            let _ = ws.next().await;
            let hello =
                json!({ "hello": { "version": running, "protocol": PROTOCOL, "machine": "cloud", "org": null } });
            let _ = ws.send(Message::text(hello.to_string())).await;
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap_or_default();
                let id = request["id"].clone();
                let answer = match (request["call"].as_str(), setup) {
                    (Some("host_status"), _) => json!({ "id": id, "ok": { "sessions": [] } }),
                    (Some("wb_cloud_setup"), Some(state)) => json!({ "id": id, "ok": { "state": state } }),
                    (Some("wb_cloud_setup"), None) => json!({ "id": id, "error": "unknown call wb_cloud_setup" }),
                    _ => json!({ "id": id, "ok": null }),
                };
                let _ = ws.send(Message::text(answer.to_string())).await;
            }
        });
        Box::pin(async move {
            Ok(Opened {
                stream: Box::new(ours),
                token: "t".into(),
                version: Some(wanted.into()),
                protects_running_version: false,
                keep: None,
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        self.updates.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn own_host(&self) -> bool {
        self.own_host
    }
}

struct Quiet;

impl Sink for Quiet {
    fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

    fn push(&self, _: &Pushed) {}
    fn status(&self, _: &Status) {}
}

/// Connects to a host whose setup is in `setup`; answers how many silent updates it got before it settled.
async fn updates(setup: Option<&'static str>) -> u32 {
    updates_of(Behind {
        setup,
        running: "0.9.0",
        wanted: "0.10.0",
        own_host: false,
        updates: AtomicU32::new(0),
    })
    .await
}

/// How many silent updates the host of `link` got before the connection settled.
async fn updates_of(link: Behind) -> u32 {
    let link = Arc::new(link);
    let backoff = Backoff {
        first: Duration::from_millis(5),
        max: Duration::from_millis(5),
        healthy: Duration::from_secs(60),
    };
    let remote = Remote::start(link.clone(), Arc::new(Quiet), backoff);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(remote.status(), Status::Connected { .. }) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("connected");
    remote.close();
    link.updates.load(Ordering::SeqCst)
}

#[tokio::test]
async fn a_host_that_runs_the_machines_setup_is_not_updated() {
    for running in ["cloning", "setup"] {
        assert_eq!(updates(Some(running)).await, 0, "updated while the setup was {running}");
    }
}

#[tokio::test]
async fn an_idle_host_is_updated_once_its_setup_is_over() {
    for over in ["idle", "ready", "failed"] {
        assert_eq!(updates(Some(over)).await, 1, "{over}");
    }
    assert_eq!(updates(None).await, 1, "a host with no machine setup");
}

/// The cloud image's host is an internal build of the app's release line. A build that brings its own host must run it
/// there; a published release keeps the internal host, as both share it.
#[tokio::test]
async fn an_apps_own_host_replaces_the_images_internal_host() {
    for (wanted, own_host, want) in [("0.15.2+hst-e50dd91a", true, 1), ("0.15.2+933e3f2", false, 0)] {
        for running in ["0.15.2-internal.541+933e3f2", "0.15.2-internal.542+10091e5"] {
            let got = updates_of(Behind {
                setup: Some("ready"),
                running,
                wanted,
                own_host,
                updates: AtomicU32::new(0),
            });
            assert_eq!(got.await, want, "{wanted} over {running}");
        }
    }
}

#[tokio::test]
async fn an_apps_own_host_waits_for_the_setup_and_is_installed_once() {
    let image = |setup, running| Behind {
        setup: Some(setup),
        running,
        wanted: "0.15.2+hst-e50dd91a",
        own_host: true,
        updates: AtomicU32::new(0),
    };
    assert_eq!(updates_of(image("setup", "0.15.2-internal.541+933e3f2")).await, 0);
    assert_eq!(updates_of(image("ready", "0.15.2+hst-e50dd91a")).await, 0);
}

/// A new cloud machine: the image's host is older than this app's and runs the setup at the first connect. Gateway
/// holds the first turn until the host is this app's, so the host must be updated when the setup ends, with the
/// connection that held it still open, not at some later connect.
struct NewMachine {
    state: Arc<MachineState>,
    updates: AtomicU32,
}

/// What the machine's host answers, read again at every call.
struct MachineState {
    setup: Mutex<&'static str>,
    sessions: Mutex<Vec<Value>>,
    /// The host's version: the image's until the update installs this app's.
    version: Mutex<&'static str>,
    /// A command left running, which no session's turn shows.
    command: AtomicBool,
    /// When the person last used the machine.
    used: AtomicU32,
    /// How many updates fail before one works.
    failing: AtomicU32,
    /// Work holds the machine that `host_status` does not show yet: `host_reserve` refuses.
    held: AtomicBool,
    /// The reservations the host granted.
    reserved: AtomicU32,
}

impl MachineState {
    fn new(setup: &'static str) -> Arc<MachineState> {
        Arc::new(MachineState {
            setup: Mutex::new(setup),
            sessions: Mutex::new(Vec::new()),
            version: Mutex::new(IMAGE_HOST),
            command: AtomicBool::new(false),
            used: AtomicU32::new(1),
            failing: AtomicU32::new(0),
            held: AtomicBool::new(false),
            reserved: AtomicU32::new(0),
        })
    }
}

const IMAGE_HOST: &str = "0.9.0+image";
const APP_HOST: &str = "0.10.0+app";

impl Link for NewMachine {
    fn open(&self) -> BoxFuture<'_, Result<Opened>> {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let machine = self.state.clone();
        nexus_task::spawn(async move {
            let Ok(mut ws) = tokio_tungstenite::accept_async(theirs).await else {
                return;
            };
            let _ = ws.next().await;
            let version = *machine.version.lock().unwrap_or_else(PoisonError::into_inner);
            let hello = json!({ "hello": {
                "version": version, "protocol": PROTOCOL, "machine": "cloud", "org": null,
                "features": [nexus_workbench::lease::RESERVE_FEATURE],
            } });
            let _ = ws.send(Message::text(hello.to_string())).await;
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap_or_default();
                let id = request["id"].clone();
                let answer = match request["call"].as_str() {
                    Some(nexus_workbench::lease::RESERVE_CALL) if machine.held.load(Ordering::SeqCst) => {
                        json!({ "id": id, "error": "busy: Work still holds this machine (approval)." })
                    }
                    Some(nexus_workbench::lease::RESERVE_CALL) => {
                        machine.reserved.fetch_add(1, Ordering::SeqCst);
                        json!({ "id": id, "ok": { "reservedMs": 120000 } })
                    }
                    Some("host_status") => {
                        let sessions = machine.sessions.lock().unwrap_or_else(PoisonError::into_inner).clone();
                        let active = !sessions.is_empty() || machine.command.load(Ordering::SeqCst);
                        let used = machine.used.load(Ordering::SeqCst);
                        json!({ "id": id, "ok": { "sessions": sessions, "activeWork": active, "interactedAt": used } })
                    }
                    Some("wb_cloud_setup") => {
                        let state = *machine.setup.lock().unwrap_or_else(PoisonError::into_inner);
                        json!({ "id": id, "ok": { "state": state } })
                    }
                    _ => json!({ "id": id, "ok": null }),
                };
                let _ = ws.send(Message::text(answer.to_string())).await;
            }
        });
        Box::pin(async move {
            Ok(Opened {
                stream: Box::new(ours),
                token: "t".into(),
                version: Some(APP_HOST.into()),
                protects_running_version: false,
                keep: None,
                sign_in: None,
            })
        })
    }

    fn update(&self) -> BoxFuture<'_, Result<()>> {
        self.updates.fetch_add(1, Ordering::SeqCst);
        let failed = self
            .state
            .failing
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
            .is_ok();
        if failed {
            return Box::pin(async { Err("the new host did not start".to_string()) });
        }
        *self.state.version.lock().unwrap_or_else(PoisonError::into_inner) = APP_HOST;
        Box::pin(async { Ok(()) })
    }
}

/// Connects to a new machine whose setup runs, ends the setup (with `session` open by then, if any), and answers the
/// host version the remote is connected to once it settles.
async fn first_turn_host(session: Option<Value>) -> (String, u32) {
    let link = Arc::new(NewMachine {
        state: MachineState::new("setup"),
        updates: AtomicU32::new(0),
    });
    let backoff = Backoff {
        first: Duration::from_millis(5),
        max: Duration::from_millis(5),
        healthy: Duration::from_secs(60),
    };
    let remote = Remote::start(link.clone(), Arc::new(Quiet), backoff);
    let connected_to = |remote: &Remote| match remote.status() {
        Status::Connected { host, .. } => Some(host.version),
        _ => None,
    };
    let wait_for = |want: &'static str| {
        let remote = remote.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(10), async {
                while connected_to(&remote).as_deref() != Some(want) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("never connected to {want}"));
        }
    };
    // The setup runs: the image's host serves, and is not stopped.
    wait_for(IMAGE_HOST).await;
    assert_eq!(link.updates.load(Ordering::SeqCst), 0, "updated during the setup");
    let busy = session.is_some();
    if let Some(session) = session {
        link.state
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(session);
    }
    *link.state.setup.lock().unwrap_or_else(PoisonError::into_inner) = "ready";
    if busy {
        // Twenty of the watcher's polls: time enough to act, had it wrongly wanted to.
        tokio::time::sleep(Duration::from_millis(400)).await;
    } else {
        wait_for(APP_HOST).await;
    }
    let settled = connected_to(&remote).unwrap_or_default();
    remote.close();
    (settled, link.updates.load(Ordering::SeqCst))
}

#[tokio::test]
async fn a_new_machine_runs_the_apps_host_before_its_first_turn() {
    // Gateway holds the first turn, so no session is open when the setup ends: the app's host takes over.
    assert_eq!(first_turn_host(None).await, (APP_HOST.to_string(), 1));
}

#[tokio::test]
async fn a_session_open_when_the_setup_ends_keeps_its_host() {
    // An older Gateway started the turn at once: the host is busy, and stopping it would cut the turn off.
    let session = json!({ "id": "s1", "status": "working" });
    assert_eq!(first_turn_host(Some(session)).await, (IMAGE_HOST.to_string(), 0));
}

/// A connected remote of a machine whose setup is over.
fn connected(state: Arc<MachineState>, manual: bool) -> (Arc<NewMachine>, Remote) {
    let link = Arc::new(NewMachine {
        state,
        updates: AtomicU32::new(0),
    });
    let backoff = Backoff {
        first: Duration::from_millis(5),
        max: Duration::from_millis(5),
        healthy: Duration::from_secs(60),
    };
    let remote = match manual {
        true => Remote::start_manual(link.clone(), Arc::new(Quiet), backoff),
        false => Remote::start(link.clone(), Arc::new(Quiet), backoff),
    };
    (link, remote)
}

async fn runs(remote: &Remote, want: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(remote.status(), Status::Connected { host, .. } if host.version == want) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never connected to {want}: {:?}", remote.status()));
}

/// The image's host had a turn at every connect, so it served for good. It goes once the turn and the command the
/// turn left are over, on the connection that found it busy.
#[tokio::test]
async fn a_busy_host_is_replaced_once_nothing_runs_on_it() {
    for manual in [false, true] {
        let state = MachineState::new("ready");
        let sessions = |list: Vec<Value>| *state.sessions.lock().unwrap_or_else(PoisonError::into_inner) = list;
        sessions(vec![json!({ "id": "s1", "status": "working" })]);
        state.command.store(true, Ordering::SeqCst);
        let (link, remote) = connected(state.clone(), manual);
        runs(&remote, IMAGE_HOST).await;
        sessions(Vec::new());
        // The turn is over, its server still runs: replacing the host would end it.
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(link.updates.load(Ordering::SeqCst), 0, "a command still runs");
        state.command.store(false, Ordering::SeqCst);
        runs(&remote, APP_HOST).await;
        assert_eq!(link.updates.load(Ordering::SeqCst), 1);
        remote.close();
    }
}

/// A command left running keeps the host at a connect too.
#[tokio::test]
async fn a_connect_does_not_end_a_command_left_running() {
    let state = MachineState::new("ready");
    state.command.store(true, Ordering::SeqCst);
    let (link, remote) = connected(state, false);
    runs(&remote, IMAGE_HOST).await;
    assert_eq!(link.updates.load(Ordering::SeqCst), 0);
    remote.close();
}

#[tokio::test]
async fn a_host_the_person_uses_is_not_replaced_under_them() {
    let state = MachineState::new("ready");
    state.command.store(true, Ordering::SeqCst);
    let (link, remote) = connected(state.clone(), false);
    runs(&remote, IMAGE_HOST).await;
    state.command.store(false, Ordering::SeqCst);
    // Keys typed in a terminal, for longer than the quiet time.
    for used in 2..40 {
        state.used.store(used, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(link.updates.load(Ordering::SeqCst), 0);
    runs(&remote, APP_HOST).await;
    remote.close();
}

#[tokio::test]
async fn a_failed_update_is_tried_again_and_not_for_ever() {
    for (failing, host, tries) in [(1, APP_HOST, 2), (10, IMAGE_HOST, 3)] {
        let state = MachineState::new("ready");
        state.failing.store(failing, Ordering::SeqCst);
        let (link, remote) = connected(state, false);
        tokio::time::timeout(Duration::from_secs(10), async {
            while link.updates.load(Ordering::SeqCst) < tries {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{failing} failing: no more tries"));
        runs(&remote, host).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(link.updates.load(Ordering::SeqCst), tries, "{failing} failing");
        remote.close();
    }
}

/// Work can start between the idle `host_status` and the stop: a turn, or one that waits for an approval. The host
/// refuses the reservation then, and the app waits as for a busy host. Each update follows a granted reservation.
#[tokio::test]
async fn a_host_that_refuses_the_reservation_is_not_replaced() {
    let state = MachineState::new("ready");
    state.held.store(true, Ordering::SeqCst);
    let (link, remote) = connected(state.clone(), false);
    runs(&remote, IMAGE_HOST).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        link.updates.load(Ordering::SeqCst),
        0,
        "replaced while work held the machine"
    );
    state.held.store(false, Ordering::SeqCst);
    runs(&remote, APP_HOST).await;
    assert_eq!(link.updates.load(Ordering::SeqCst), 1);
    assert_eq!(state.reserved.load(Ordering::SeqCst), 1);
    remote.close();
}

/// Two apps bring different hosts to one machine: each installs its own once, then keeps the other's.
#[tokio::test]
async fn another_apps_host_is_not_replaced_again() {
    let state = MachineState::new("ready");
    let (link, remote) = connected(state.clone(), false);
    runs(&remote, APP_HOST).await;
    *state.version.lock().unwrap_or_else(PoisonError::into_inner) = "0.11.0+other";
    remote.drop_connection();
    runs(&remote, "0.11.0+other").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(link.updates.load(Ordering::SeqCst), 1);
    remote.close();
}

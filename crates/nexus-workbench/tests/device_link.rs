//! The device link's run side over a real workbench: a run attaches to its computer's link host, which hands it a
//! phone's `command` and `watch` for its thread. The command runs once through the control loop's checks; the watch
//! sends the control state and the session's events.

use crate::support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_client::e2e::DeviceKey;
use nexus_link::local::Hub;
use nexus_link::message::{Command, Message, Watch};
use nexus_workbench::Result;
use nexus_workbench::session_sync::control::Action;
use nexus_workbench::session_sync::control_loop::Performer;
use nexus_workbench::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, LinkAccess, Policy};
use support::*;

mod away;

struct Phone {
    identity: Identity,
    heads: Mutex<std::collections::HashMap<String, u64>>,
    /// The leases the run published, in order: `on`, `off` or `end`, and the thread.
    leases: Mutex<Vec<(&'static str, String)>>,
    /// Who the run's device is on the link, when the test gives it one.
    link: Option<Linked>,
}

/// The run's device on the link: its access to a fake Gateway, its id and its key.
struct Linked {
    access: LinkAccess,
    device: String,
    key: DeviceKey,
}

struct Key;
impl ContentKey for Key {
    fn epoch(&self) -> u64 {
        0
    }
    fn seal(&self, _: &str, _: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
        Ok(plaintext.to_vec())
    }
}

impl Backend for Phone {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn allow_local_cache(&self) -> bool {
        true
    }
    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        Box::pin(async {
            Ok(Policy {
                content: ContentPolicy::UserOnly,
            })
        })
    }
    fn head(&self, thread: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        let head = self.heads.lock().expect("heads").get(thread).copied();
        Box::pin(async move { Ok(head) })
    }
    fn key(&self, _: &str, _: Option<u64>, _: ContentPolicy) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        Box::pin(async { Ok(Arc::new(Key) as Arc<dyn ContentKey>) })
    }
    fn append(&self, batch: Batch) -> BoxFuture<'_, Result<u64>> {
        let last = batch.events.last().expect("events").seq;
        self.heads.lock().expect("heads").insert(batch.thread, last);
        Box::pin(async move { Ok(last) })
    }
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    fn supports_control(&self) -> bool {
        true
    }
    fn control_lease(&self, thread: &str, enabled: bool) -> BoxFuture<'_, Result<()>> {
        let kind = if enabled { "on" } else { "off" };
        self.leases.lock().expect("leases").push((kind, thread.to_string()));
        Box::pin(async { Ok(()) })
    }
    fn control_lease_end<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, Result<()>> {
        self.leases.lock().expect("leases").push(("end", thread.to_string()));
        Box::pin(async { Ok(()) })
    }
    fn link_access(&self) -> Option<LinkAccess> {
        self.link.as_ref().map(|link| link.access.clone())
    }
    fn link_device(&self) -> BoxFuture<'_, Result<String>> {
        let device = self.link.as_ref().map(|link| link.device.clone());
        Box::pin(async move { device.ok_or_else(|| "no link".to_string()) })
    }
    fn link_sign(&self, message: &[u8]) -> Option<[u8; 64]> {
        Some(self.link.as_ref()?.key.sign(std::str::from_utf8(message).ok()?))
    }
}

/// A run's agent: it counts what it is asked to do.
#[derive(Default)]
struct Agent {
    sent: AtomicUsize,
}

impl Performer for Agent {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, action: Action) -> BoxFuture<'a, Result<()>> {
        if matches!(action, Action::Send { .. }) {
            self.sent.fetch_add(1, Ordering::SeqCst);
        }
        Box::pin(async { Ok(()) })
    }
}

async fn next(replies: &mut tokio::sync::mpsc::UnboundedReceiver<(u64, Message)>) -> Message {
    let (peer, message) = tokio::time::timeout(Duration::from_secs(10), replies.recv())
        .await
        .expect("an answer in time")
        .expect("the host is up");
    assert_eq!(peer, 7, "answers go back to the phone's link");
    message
}

async fn attached(hub: &Hub, thread: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !hub.owns(thread) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the run attaches");
}

fn sync_id(backend: &Phone) -> String {
    backend
        .heads
        .lock()
        .expect("heads")
        .keys()
        .next()
        .expect("the thread is synced")
        .clone()
}

#[tokio::test]
async fn a_run_answers_its_threads_command_once_and_its_watch() {
    let s = setup("device-link-run", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    s.workbench
        .answer_controller(
            "dev_phone",
            nexus_workbench::session_sync::control_ask::ControllerAnswer::Allow,
        )
        .expect("the person allowed the phone here");
    let sync = sync_id(&backend);

    // This test is the link host: it holds the lock and serves the socket.
    let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lock = nexus_link::local::try_lock(&dir).expect("lock").expect("held");
    let hub = Arc::new(Hub::default());
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let (replied, mut replies) = tokio::sync::mpsc::unbounded_channel();
    let reply: nexus_link::local::Reply = Arc::new(move |peer, message| {
        let _ = replied.send((peer, message));
        Box::pin(async {})
    });
    let serving = nexus_task::spawn({
        let (hub, dir, stop) = (hub.clone(), dir.clone(), stop.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let agent = Arc::new(Agent::default());
    let run = nexus_task::spawn({
        let (workbench, local, agent, dir, stop) = (
            s.workbench.clone(),
            thread.id.clone(),
            agent.clone(),
            dir.clone(),
            stop.clone(),
        );
        async move {
            workbench
                .run_thread_link(local, agent, dir.clone(), dir.join("computer.sqlite3"), None, stop)
                .await
        }
    });
    attached(&hub, &sync).await;

    let id = uuid::Uuid::new_v4().to_string();
    let command = Message::Command(Command {
        id: id.clone(),
        thread_id: sync.clone(),
        action: serde_json::json!({"kind": "send", "text": "from the phone"}),
    });
    assert!(hub.forward(&sync, 7, "dev_phone", command.clone()).await);
    let states = [next(&mut replies).await, next(&mut replies).await];
    let states: Vec<(String, String)> = states
        .iter()
        .map(|message| match message {
            Message::CommandState(state) => (state.id.clone(), state.state.clone()),
            other => panic!("a command state: {other:?}"),
        })
        .collect();
    assert_eq!(
        states,
        [(id.clone(), "claimed".into()), (id.clone(), "completed".into())]
    );
    assert_eq!(agent.sent.load(Ordering::SeqCst), 1);
    assert!(hub.forward(&sync, 7, "dev_phone", command).await);
    match next(&mut replies).await {
        Message::CommandState(state) => assert_eq!(
            (state.state.as_str(), state.reason.as_deref()),
            ("completed", None),
            "a repeat says how it ended"
        ),
        other => panic!("a command state: {other:?}"),
    }
    assert_eq!(agent.sent.load(Ordering::SeqCst), 1, "and runs nothing again");

    let watch = Message::Watch(Watch {
        thread_id: sync.clone(),
        after: None,
    });
    assert!(hub.forward(&sync, 7, "dev_phone", watch).await);
    let mut control = None;
    let mut events = Vec::new();
    while control.is_none() || events.is_empty() {
        match next(&mut replies).await {
            Message::Control(state) => control = Some(state),
            Message::Events(batch) => events.extend(batch.events),
            Message::Thread(_) => {}
            other => panic!("a watch's message: {other:?}"),
        }
    }
    let control = control.expect("control");
    assert!(control.enabled, "{control:?}");
    assert_eq!(events[0]["seq"], 0, "numbered as the history numbers them");
    assert!(events[0]["event_json"].is_string());

    let _ = stop_tx.send(true);
    let _ = run.await;
    let _ = serving.await;
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A watch whose backlog is far larger than everything between the run and the phone can hold (the run's socket, the
/// host's queue, the link's outbox): the host passes each message on before the run sends the next, so every event
/// arrives, in order, with no gap the phone would never ask for again.
#[tokio::test]
async fn a_watch_backlog_larger_than_the_outbox_arrives_whole() {
    let s = setup("device-link-backlog", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    let sync = sync_id(&backend);

    // A long session: far more events than 256 messages of 100.
    const MORE: i64 = 40_000;
    let first = {
        let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("store");
        let last: i64 = db
            .query_row(
                "select coalesce(max(seq), 0) from events where thread_id = ?1",
                [&thread.id],
                |row| row.get(0),
            )
            .expect("last");
        let tx = db.unchecked_transaction().expect("tx");
        for seq in last + 1..=last + MORE {
            tx.execute(
                "insert into events(thread_id, seq, at, body) values(?1, ?2, ?3, ?4)",
                rusqlite::params![
                    thread.id,
                    seq,
                    seq,
                    serde_json::json!({"kind": "text", "text": "x"}).to_string()
                ],
            )
            .expect("event");
        }
        tx.commit().expect("commit");
        last
    };

    let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-backlog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lock = nexus_link::local::try_lock(&dir).expect("lock").expect("held");
    let hub = Arc::new(Hub::default());
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let (replied, mut replies) = tokio::sync::mpsc::channel(1);
    // A phone's link that reads slowly: each message waits a moment for room.
    let reply: nexus_link::local::Reply = Arc::new(move |peer, message| {
        let replied = replied.clone();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(1)).await;
            let _ = replied.send((peer, message)).await;
        })
    });
    let serving = nexus_task::spawn({
        let (hub, dir, stop) = (hub.clone(), dir.clone(), stop.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let run = nexus_task::spawn({
        let (workbench, local, dir, stop) = (s.workbench.clone(), thread.id.clone(), dir.clone(), stop.clone());
        async move {
            workbench
                .run_thread_link(
                    local,
                    Arc::new(Agent::default()),
                    dir.clone(),
                    dir.join("computer.sqlite3"),
                    None,
                    stop,
                )
                .await
        }
    });
    attached(&hub, &sync).await;
    let watch = Message::Watch(Watch {
        thread_id: sync.clone(),
        after: None,
    });
    assert!(hub.forward(&sync, 7, "dev_phone", watch).await);
    let mut seqs = Vec::new();
    while seqs.len() < (first + MORE) as usize {
        match tokio::time::timeout(Duration::from_secs(30), replies.recv())
            .await
            .expect("the backlog keeps coming")
            .expect("the host is up")
        {
            (7, Message::Events(batch)) => {
                seqs.extend(batch.events.iter().map(|event| event["seq"].as_i64().expect("seq")));
            }
            (7, Message::Control(_) | Message::Thread(_)) => {}
            other => panic!("a watch's message: {other:?}"),
        }
    }
    let expected: Vec<i64> = (0..first + MORE).collect();
    assert_eq!(seqs.len(), expected.len());
    assert!(seqs == expected, "every event, in order, with no gap");

    let _ = stop_tx.send(true);
    let _ = run.await;
    let _ = serving.await;
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} in time"));
}

/// The desktop app wins: a run hosting the CLI's link moves to the desktop app's host once that host carries the
/// run's account, stays there while it does, and hosts the CLI's link again when the desktop's socket closes. A
/// desktop signed in as another person never draws the run.
#[tokio::test]
async fn a_run_moves_to_the_desktops_host_while_it_carries_the_runs_account() {
    let s = setup("device-link-desktop", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = sync_id(&backend);

    let cli = std::path::PathBuf::from("/tmp").join(format!("nxl-cli-{}", std::process::id()));
    let desktop = std::path::PathBuf::from("/tmp").join(format!("nxl-dsk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cli);
    let _ = std::fs::remove_dir_all(&desktop);
    // The desktop app's host runs, its `serve` socket not yet open.
    let desktop_lock = nexus_link::local::try_lock(&desktop).expect("lock").expect("held");
    let hub = Arc::new(Hub::default());
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
    let serving = nexus_task::spawn({
        let (hub, desktop, stop) = (hub.clone(), desktop.clone(), stop.clone());
        async move { hub.serve(&desktop, reply, stop).await }
    });
    let run = nexus_task::spawn({
        let (workbench, local, cli, desktop, stop) = (
            s.workbench.clone(),
            thread.id.clone(),
            cli.clone(),
            desktop.clone(),
            stop.clone(),
        );
        async move {
            workbench
                .run_thread_link(
                    local,
                    Arc::new(Agent::default()),
                    cli.clone(),
                    cli.join("computer.sqlite3"),
                    Some(desktop),
                    stop,
                )
                .await
        }
    });
    let hosts_cli = || nexus_link::local::held(&cli);
    until("the run hosts the CLI's link", hosts_cli).await;

    // Another person's desktop: the run stays on the CLI's link.
    let hello = nexus_link::serve_message::Down::Viewers { ready: true };
    let other = hub.carry("gw|org\nperson-b".into(), hello.clone());
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        hosts_cli() && !hub.owns(&sync),
        "a stranger's desktop never carries the run"
    );
    hub.uncarry();
    drop(other);

    // The person's own desktop: the run hands the CLI's link over and attaches there, and stays.
    let carried = hub.carry("gw|org\nperson-a".into(), hello);
    until("the run attaches to the desktop's host", || hub.owns(&sync)).await;
    assert!(!hosts_cli(), "the CLI's link is free");
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        hub.owns(&sync) && !hosts_cli(),
        "no flapping while the desktop carries it"
    );

    // The desktop's socket closes: the run hosts the CLI's link again.
    hub.uncarry();
    drop(carried);
    until("the run hosts the CLI's link again", hosts_cli).await;
    assert!(!hub.owns(&sync));

    let _ = stop_tx.send(true);
    let _ = run.await;
    let _ = serving.await;
    drop(desktop_lock);
    let _ = std::fs::remove_dir_all(&cli);
    let _ = std::fs::remove_dir_all(&desktop);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A `nexus claude` run that hosts the link hands it over when `nexus devices serve` wants it, and attaches to the new
/// host as a run: the phone's requests then reach a computer that can start sessions.
#[tokio::test]
async fn a_run_hosting_the_link_hands_it_over_and_attaches() {
    let s = setup("device-link-handover", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = sync_id(&backend);

    // No host runs: the run hosts the link itself.
    let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-hand-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let run = nexus_task::spawn({
        let (workbench, local, dir, stop) = (s.workbench.clone(), thread.id.clone(), dir.clone(), stop.clone());
        async move {
            workbench
                .run_thread_link(
                    local,
                    Arc::new(Agent::default()),
                    dir.clone(),
                    dir.join("computer.sqlite3"),
                    None,
                    stop,
                )
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while !nexus_link::local::held(&dir) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the run takes the lock");
    assert!(
        nexus_link::local::try_lock(&dir).expect("lock").is_none(),
        "the run holds it"
    );

    // `nexus devices serve` asks for it, and gets it.
    nexus_link::local::want(&dir)
        .await
        .expect("the run's host takes the notice");
    let lock = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Some(lock)) = nexus_link::local::try_lock(&dir) {
                return lock;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the run hands the lock over");

    // The new host serves the socket; the run attaches to it as a run.
    let hub = Arc::new(Hub::default());
    let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
    let serving = nexus_task::spawn({
        let (hub, dir, stop) = (hub.clone(), dir.clone(), stop.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    attached(&hub, &sync).await;

    let _ = stop_tx.send(true);
    let _ = run.await;
    let _ = serving.await;
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A run that published its thread's lease ends it when the run stops, so the phone reads the session offline at once.
/// A run that never leased publishes no end: another run's lease on the same computer stays.
#[tokio::test]
async fn a_stopped_run_ends_the_lease_it_published() {
    let s = setup("device-link-lease-end", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = sync_id(&backend);
    let leases = || backend.leases.lock().expect("leases").clone();

    let run_until_drained = |control: bool, name: &'static str| {
        let (workbench, local, backend) = (s.workbench.clone(), thread.id.clone(), backend.clone());
        async move {
            workbench.set_code_control(control).expect("switch");
            // No host runs: the run hosts the link itself, and drains at start.
            let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let (stop_tx, stop) = tokio::sync::watch::channel(false);
            let run = nexus_task::spawn({
                let (workbench, dir) = (workbench.clone(), dir.clone());
                async move {
                    workbench
                        .run_thread_link(
                            local,
                            Arc::new(Agent::default()),
                            dir.clone(),
                            dir.join("computer.sqlite3"),
                            None,
                            stop,
                        )
                        .await
                }
            });
            until("the run hosts the link", || nexus_link::local::held(&dir)).await;
            if control {
                until("the drain leases the thread", || {
                    !backend.leases.lock().expect("leases").is_empty()
                })
                .await;
            } else {
                // The drain runs at start; give it the time it would take to lease.
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let _ = stop_tx.send(true);
            tokio::time::timeout(Duration::from_secs(10), run)
                .await
                .expect("the run stops in time")
                .expect("the run");
            let _ = std::fs::remove_dir_all(&dir);
        }
    };

    run_until_drained(true, "lease-end").await;
    assert_eq!(
        leases(),
        [("on", sync.clone()), ("end", sync.clone())],
        "the drain's lease, then its end as the run stops"
    );

    backend.leases.lock().expect("leases").clear();
    run_until_drained(false, "lease-none").await;
    assert_eq!(leases(), [], "Phone control off: no lease, so no end");

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Gateway keeps one lease for each computer. Two runs on one computer: the first that stops leaves the lease on, so
/// the other run's session still reads online. The last one ends it, though only the first run published it.
#[tokio::test]
async fn only_the_last_run_on_a_computer_ends_its_lease() {
    let s = setup("device-link-lease-two", bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: None,
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let first = root(&s, new_root(&s.project, "First")).await;
    let second = root(&s, new_root(&s.project, "Second")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    let ends = || {
        backend
            .leases
            .lock()
            .expect("leases")
            .iter()
            .filter(|(kind, _)| *kind == "end")
            .count()
    };

    let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-two-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let start = |local: String| {
        let (workbench, dir) = (s.workbench.clone(), dir.clone());
        let (stop_tx, stop) = tokio::sync::watch::channel(false);
        let run = nexus_task::spawn(async move {
            workbench
                .run_thread_link(
                    local,
                    Arc::new(Agent::default()),
                    dir.clone(),
                    dir.join("computer.sqlite3"),
                    None,
                    stop,
                )
                .await
        });
        (stop_tx, run)
    };
    let stopped = |(stop_tx, run): (tokio::sync::watch::Sender<bool>, tokio::task::JoinHandle<()>)| async move {
        let _ = stop_tx.send(true);
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .expect("the run stops in time")
            .expect("the run");
    };

    // The first run hosts the link and leases; the second attaches to it.
    let one = start(first.id.clone());
    until("the first run hosts the link", || nexus_link::local::held(&dir)).await;
    until("the first run leases", || {
        !backend.leases.lock().expect("leases").is_empty()
    })
    .await;
    let two = start(second.id.clone());
    let live = || {
        std::fs::read_dir(dir.join("leasing"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().starts_with("run-"))
                    .count()
            })
            .unwrap_or(0)
    };
    until("both runs live", || live() == 2).await;

    stopped(one).await;
    assert_eq!(ends(), 0, "the second run still lives: its session still reads online");

    stopped(two).await;
    assert_eq!(ends(), 1, "the last run ends the computer's lease");
    let leases = backend.leases.lock().expect("leases").clone();
    assert_eq!(leases.last().map(|(kind, _)| *kind), Some("end"), "{leases:?}");

    let _ = std::fs::remove_dir_all(&dir);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A fake Gateway's host route: it keeps the path of each host dial, and refuses the computers in `refused` with a
/// 404. Any other dial gets a 503, so the host dials again a moment later.
struct FakeGateway {
    url: String,
    dials: Arc<Mutex<Vec<String>>>,
    refused: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeGateway {
    async fn start() -> FakeGateway {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let dials: Arc<Mutex<Vec<String>>> = Arc::default();
        let refused: Arc<Mutex<Vec<String>>> = Arc::default();
        let task = nexus_task::spawn({
            let (dials, refused) = (dials.clone(), refused.clone());
            async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 1024];
                    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                        match stream.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(read) => request.extend_from_slice(&buffer[..read]),
                        }
                    }
                    let text = String::from_utf8_lossy(&request);
                    let path = text.split_whitespace().nth(1).unwrap_or_default().to_string();
                    let refuse = refused
                        .lock()
                        .expect("refused")
                        .iter()
                        .any(|computer| path.starts_with(&format!("/v1/computers/{computer}/")));
                    dials.lock().expect("dials").push(path);
                    let status = if refuse {
                        "404 Not Found"
                    } else {
                        "503 Service Unavailable"
                    };
                    let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                    let _ = stream.write_all(answer.as_bytes()).await;
                }
            }
        });
        FakeGateway {
            url,
            dials,
            refused,
            task,
        }
    }

    /// How many host dials named `computer`.
    fn dials_of(&self, computer: &str) -> usize {
        let path = format!("/v1/computers/{computer}/link/host");
        self.dials
            .lock()
            .expect("dials")
            .iter()
            .filter(|dial| **dial == path)
            .count()
    }

    /// How many host dials named another computer than `computer`.
    fn other_dials(&self, computer: &str) -> usize {
        let path = format!("/v1/computers/{computer}/link/host");
        let dials = self.dials.lock().expect("dials");
        dials
            .iter()
            .filter(|dial| dial.ends_with("/link/host") && **dial != path)
            .count()
    }

    /// Gateway refuses this device `computer` from now on: the row that vouched for it is void.
    fn refuse(&self, computer: &str) {
        self.refused.lock().expect("refused").push(computer.into());
    }
}

/// The desktop app's computer, as its host offers it.
fn desktop_computer() -> nexus_link::local::Offer {
    nexus_link::local::Offer {
        computer_id: "c_desk".into(),
        runner_device_id: "dev_desk".into(),
        name: "Mac".into(),
        generation: 1,
    }
}

/// The desktop app's link host, as the test plays it: its lock and runs' socket in its link folder.
struct Desktop {
    lock: nexus_link::local::Lock,
    hub: Arc<Hub>,
    stop: tokio::sync::watch::Sender<bool>,
    serving: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Desktop {
    /// Serves the runs' socket in `dir`, and returns once it listens: the host knows its folder then, for `serving`.
    async fn serve(dir: &std::path::Path, lock: nexus_link::local::Lock) -> Desktop {
        let hub = Arc::new(Hub::default());
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
        let _ = std::fs::remove_file(dir.join(nexus_link::local::SOCKET_FILE));
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.to_path_buf());
            async move { hub.serve(&dir, reply, stopped).await }
        });
        until("the desktop's host listens", || {
            dir.join(nexus_link::local::SOCKET_FILE).exists()
        })
        .await;
        Desktop {
            lock,
            hub,
            stop,
            serving,
        }
    }

    /// Starts while no host holds the desktop's lock.
    async fn up(dir: &std::path::Path) -> Desktop {
        let lock = nexus_link::local::try_lock(dir).expect("lock").expect("free");
        Desktop::serve(dir, lock).await
    }

    /// Starts as the desktop app does when a run hosts its computer: it asks for the lock, and gets it within 5 s.
    async fn take(dir: &std::path::Path) -> Desktop {
        nexus_link::local::want(dir).await.expect("a host takes the notice");
        let lock = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(Some(lock)) = nexus_link::local::try_lock(dir) {
                    return lock;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the run hands the lock over");
        Desktop::serve(dir, lock).await
    }

    /// Its `serve` socket opens for `account`, its computer offered to the runs it carries.
    fn carry(&self, account: &str) -> tokio::sync::mpsc::UnboundedReceiver<nexus_link::local::Carried> {
        self.hub.offer(Some(desktop_computer()));
        self.hub
            .carry(account.into(), nexus_link::serve_message::Down::Viewers { ready: true })
    }

    async fn quit(self) {
        self.hub.uncarry();
        let _ = self.stop.send(true);
        let _ = self.serving.await;
        drop(self.lock);
    }
}

/// The next vouch a run sends the desktop's host.
async fn vouch_of(
    carried: &mut tokio::sync::mpsc::UnboundedReceiver<nexus_link::local::Carried>,
) -> (u64, nexus_link::local::Vouch) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match carried.recv().await {
                Some(nexus_link::local::Carried::Vouch { run, proof }) => return (run, proof),
                Some(_) => {}
                None => panic!("the desktop's socket closed"),
            }
        }
    })
    .await
    .expect("the run vouches in time")
}

/// One machine: a CLI run of `person` whose device signs, the CLI's and the desktop's link folders, and a fake Gateway.
struct Machine {
    s: Setup,
    backend: Arc<Phone>,
    local: String,
    sync: String,
    cli: std::path::PathBuf,
    desktop: std::path::PathBuf,
}

async fn machine(name: &str, person: &str, gateway: &str) -> Machine {
    let s = setup(name, bounded());
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: person.into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: Some(Linked {
            access: LinkAccess {
                gateway: gateway.into(),
                tenant_id: "org".into(),
                person_id: person.into(),
                token: "token".into(),
                client: "test".into(),
            },
            device: "dev_cli".into(),
            key: DeviceKey::generate(),
        }),
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    let sync = sync_id(&backend);
    // Short: a Unix socket's path is limited to about 100 bytes.
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let cli = std::path::PathBuf::from("/tmp").join(format!("nxl-c-{tag}"));
    let desktop = std::path::PathBuf::from("/tmp").join(format!("nxl-d-{tag}"));
    Machine {
        s,
        backend,
        local: thread.id,
        sync,
        cli,
        desktop,
    }
}

impl Machine {
    /// The run's device link, until the returned sender says stop.
    fn run(&self) -> (tokio::sync::watch::Sender<bool>, tokio::task::JoinHandle<()>) {
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let (workbench, local, cli, desktop) = (
            self.s.workbench.clone(),
            self.local.clone(),
            self.cli.clone(),
            self.desktop.clone(),
        );
        let run = nexus_task::spawn(async move {
            workbench
                .run_thread_link(
                    local,
                    Arc::new(Agent::default()),
                    cli.clone(),
                    cli.join("computer.sqlite3"),
                    Some(desktop),
                    stopped,
                )
                .await
        });
        (stop, run)
    }

    fn signing_key(&self) -> [u8; 32] {
        self.backend.link.as_ref().expect("linked").key.signing_key()
    }

    /// Writes the desktop's computer into the CLI computer store as vouched for `person`'s account.
    fn keep_desktop_computer(&self, person: &str) {
        let path = self.cli.join("computer.sqlite3");
        drop(nexus_workbench::store::Store::open(&path).expect("store"));
        let db = rusqlite::Connection::open(path).expect("store");
        let json = serde_json::to_string(&desktop_computer()).expect("json");
        db.execute(
            "insert into link_settings(key,value) values('desktop_computer',?1)
             on conflict(key) do update set value=excluded.value",
            [format!("gw|org\n{person}\n{json}")],
        )
        .expect("kept");
    }

    async fn end(self) {
        let _ = std::fs::remove_dir_all(&self.cli);
        let _ = std::fs::remove_dir_all(&self.desktop);
        self.s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.s.root);
    }
}

async fn until_within(what: &str, wait: Duration, done: impl Fn() -> bool) {
    tokio::time::timeout(wait, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} in time"));
}

/// One computer per machine. A run attached to the person's desktop app vouches for its device there, with a
/// signature Gateway can check. With the desktop app gone, the run hosts the link under the desktop's computer, in the
/// desktop's link folder. When the desktop app starts, it gets the lock within 5 s, the run attaches to it and stays,
/// and the run's host dials Gateway no more. When the desktop app quits, the run hosts the computer again, not sooner
/// than 5 s.
#[tokio::test]
async fn a_vouched_run_hosts_the_desktops_computer_while_the_desktop_app_is_away() {
    let gateway = FakeGateway::start().await;
    let m = machine("device-link-vouched", "person-a", &gateway.url).await;
    let held = nexus_link::local::held;
    let desktop = Desktop::up(&m.desktop).await;
    let mut carried = desktop.carry("gw|org\nperson-a");
    let (stop, run) = m.run();

    let (id, proof) = vouch_of(&mut carried).await;
    assert_eq!(proof.device_id, "dev_cli");
    let text = nexus_link::auth::same_machine_proof(
        &nexus_link::auth::origin(&gateway.url),
        "org",
        "person-a",
        "c_desk",
        "dev_desk",
        "dev_cli",
        &proof.issued_at,
    );
    assert!(
        nexus_link::auth::verify(&m.signing_key(), text.as_bytes(), &proof.device_signature),
        "the run's device signed for the desktop's computer"
    );
    desktop.hub.vouched(id, "c_desk".into(), None);
    desktop.quit().await;

    until("the run hosts the desktop's computer", || {
        held(&m.desktop) && gateway.dials_of("c_desk") > 0
    })
    .await;
    assert!(!held(&m.cli), "not the CLI's own link");
    assert_eq!(gateway.other_dials("c_desk"), 0, "the phone sees one computer");

    // The desktop app starts: the run hands the lock over and attaches to it.
    let desktop = Desktop::take(&m.desktop).await;
    until("the run attaches to the desktop's host", || desktop.hub.owns(&m.sync)).await;
    let dialled = gateway.dials_of("c_desk");
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        desktop.hub.owns(&m.sync) && !held(&m.cli),
        "no flapping while the desktop app runs"
    );
    assert_eq!(gateway.dials_of("c_desk"), dialled, "the run's host is gone");
    assert_eq!(gateway.other_dials("c_desk"), 0);

    // The desktop app quits: the run hosts its computer again.
    let quit = std::time::Instant::now();
    desktop.quit().await;
    until_within(
        "the run hosts the desktop's computer again",
        Duration::from_secs(45),
        || held(&m.desktop),
    )
    .await;
    assert!(quit.elapsed() >= Duration::from_secs(5), "waits at least 5 s");

    let _ = stop.send(true);
    let _ = run.await;
    gateway.task.abort();
    m.end().await;
}

/// A vouch Gateway refused leaves the run on the CLI's own computer. A vouch Gateway took but voided since (a re-keyed
/// desktop): the run tries the desktop's computer once, is refused, forgets it, and hosts the CLI's own.
#[tokio::test]
async fn a_refused_vouch_or_a_void_row_falls_back_to_the_clis_own_computer() {
    let gateway = FakeGateway::start().await;
    let m = machine("device-link-void", "person-a", &gateway.url).await;
    m.keep_desktop_computer("person-a");
    let held = nexus_link::local::held;
    let desktop = Desktop::up(&m.desktop).await;
    let mut carried = desktop.carry("gw|org\nperson-a");
    let (stop, run) = m.run();
    let (id, _) = vouch_of(&mut carried).await;
    desktop
        .hub
        .vouched(id, "c_desk".into(), Some("device_not_trusted".into()));
    desktop.quit().await;
    until("the run hosts the CLI's own computer", || {
        held(&m.cli) && gateway.other_dials("c_desk") > 0
    })
    .await;
    assert!(
        !held(&m.desktop) && gateway.dials_of("c_desk") == 0,
        "nothing of the desktop's"
    );

    // Vouched this time, and the row goes void before the run hosts the desktop's computer.
    gateway.refuse("c_desk");
    let desktop = Desktop::up(&m.desktop).await;
    let mut carried = desktop.carry("gw|org\nperson-a");
    let (id, _) = vouch_of(&mut carried).await;
    assert!(!held(&m.cli), "the run has left its own link");
    let own_dials = gateway.other_dials("c_desk");
    desktop.hub.vouched(id, "c_desk".into(), None);
    desktop.quit().await;
    // The run's attachment closes, it waits 5 s, and its host dials: allow for a slow machine.
    until_within(
        "Gateway refuses the run the desktop's computer",
        Duration::from_secs(40),
        || gateway.dials_of("c_desk") > 0,
    )
    .await;
    until_within(
        "the run hosts the CLI's own computer again",
        Duration::from_secs(4),
        || held(&m.cli) && gateway.other_dials("c_desk") > own_dials,
    )
    .await;
    let refused = gateway.dials_of("c_desk");
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(held(&m.cli) && !held(&m.desktop));
    assert_eq!(gateway.dials_of("c_desk"), refused, "the void computer is forgotten");

    let _ = stop.send(true);
    let _ = run.await;
    gateway.task.abort();
    m.end().await;
}

/// A vouched CLI run and the desktop app's host race for the desktop's link folder lock, at a different moment each
/// time. Only one holds it, and while the desktop app holds it the run never hosts the desktop's computer: no host dial
/// names it. When the run won, the desktop app asks for the lock and gets it, and the run's dials stop.
#[tokio::test]
async fn a_run_and_the_desktop_never_both_host_the_desktops_computer() {
    let gateway = FakeGateway::start().await;
    let m = machine("device-link-race", "person-a", &gateway.url).await;
    for round in 0..4u64 {
        m.keep_desktop_computer("person-a");
        let (stop, run) = m.run();
        tokio::time::sleep(Duration::from_millis(round * 40)).await;
        let won = tokio::time::timeout(Duration::from_millis(300), async {
            loop {
                if let Ok(Some(lock)) = nexus_link::local::try_lock(&m.desktop) {
                    return lock;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        let lock = match won {
            Ok(lock) => lock,
            Err(_) => {
                // The run won: it hosts the desktop's computer, and hands the lock over when asked.
                until("the run hosts the desktop's computer", || {
                    gateway.dials_of("c_desk") > 0
                })
                .await;
                nexus_link::local::want(&m.desktop)
                    .await
                    .expect("the run's host takes the notice");
                tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        if let Ok(Some(lock)) = nexus_link::local::try_lock(&m.desktop) {
                            return lock;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .expect("the run hands the lock over")
            }
        };
        assert!(
            nexus_link::local::try_lock(&m.desktop).expect("lock").is_none(),
            "one holder"
        );
        let dialled = gateway.dials_of("c_desk");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(
            gateway.dials_of("c_desk"),
            dialled,
            "round {round}: the run never hosts the desktop's computer while the desktop app holds its lock"
        );
        let _ = stop.send(true);
        let _ = run.await;
        drop(lock);
    }
    gateway.task.abort();
    m.end().await;
}

/// `nexus devices serve` with a run's vouch kept in its store: while the desktop app is away, the service hosts the
/// desktop's computer, in the desktop's link folder, and not its own. When the desktop app starts, it gets the lock
/// within 5 s, and the service hosts its own computer and dials the desktop's no more. When the desktop app quits, the
/// service hosts the desktop's computer again, not sooner than 5 s.
#[tokio::test]
async fn devices_serve_hosts_the_desktops_computer_while_the_desktop_app_is_away() {
    let gateway = FakeGateway::start().await;
    let held = nexus_link::local::held;
    // Short: a Unix socket's path is limited to about 100 bytes.
    let tag = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let (data, desktop) = (
        std::path::PathBuf::from("/tmp").join(format!("nxl-s-{tag}")),
        std::path::PathBuf::from("/tmp").join(format!("nxl-d-{tag}")),
    );
    std::fs::create_dir_all(&data).expect("folder");
    let own = data.join(nexus_workbench::device_link::LINK_DIR);
    let s = setup_with_workbench(
        "dl-serve",
        bounded(),
        true,
        |config| nexus_workbench::Config {
            desktop_link: Some(desktop.clone()),
            ..config
        },
        |_, host, config| {
            let store = nexus_workbench::store::Store::open(&data.join("workbench.sqlite3")).expect("store");
            nexus_workbench::Workbench::new(store, host, config).expect("workbench")
        },
    );
    let backend = Arc::new(Phone {
        identity: Identity {
            scope: "gw|org".into(),
            user: "person-a".into(),
        },
        heads: Mutex::default(),
        leases: Mutex::default(),
        link: Some(Linked {
            access: LinkAccess {
                gateway: gateway.url.clone(),
                tenant_id: "org".into(),
                person_id: "person-a".into(),
                token: "token".into(),
                client: "test".into(),
            },
            device: "dev_cli".into(),
            key: DeviceKey::generate(),
        }),
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    let json = serde_json::to_string(&desktop_computer()).expect("json");
    rusqlite::Connection::open(data.join("workbench.sqlite3"))
        .expect("store")
        .execute(
            "insert into link_settings(key,value) values('desktop_computer',?1)",
            [format!("gw|org\nperson-a\n{json}")],
        )
        .expect("kept");
    let api = crate::api::api_for(s.workbench.clone(), s.root.clone());
    let serving = nexus_task::spawn(async move { api.run_device_link_until_shutdown().await });

    until("the service hosts the desktop's computer", || {
        held(&desktop) && gateway.dials_of("c_desk") > 0
    })
    .await;
    assert!(!held(&own), "not its own computer");
    assert_eq!(gateway.other_dials("c_desk"), 0, "the phone sees one computer");

    // The desktop app starts: the service hands the lock over and hosts its own computer.
    let app = Desktop::take(&desktop).await;
    until("the service hosts its own computer", || {
        held(&own) && gateway.other_dials("c_desk") > 0
    })
    .await;
    let dialled = gateway.dials_of("c_desk");
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(
        gateway.dials_of("c_desk"),
        dialled,
        "no flapping while the desktop app runs"
    );

    // The desktop app quits: the service hosts its computer again.
    let quit = std::time::Instant::now();
    app.quit().await;
    until_within(
        "the service hosts the desktop's computer again",
        Duration::from_secs(45),
        || held(&desktop) && !held(&own),
    )
    .await;
    assert!(quit.elapsed() >= Duration::from_secs(5), "waits at least 5 s");

    s.workbench.shutdown().await;
    let _ = serving.await;
    gateway.task.abort();
    let _ = std::fs::remove_dir_all(&data);
    let _ = std::fs::remove_dir_all(&desktop);
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Another person's desktop app never draws the run or gets a vouch from it, and a computer kept for another person
/// is never hosted by this person's run. The same row for the run's own person is.
#[tokio::test]
async fn a_strangers_desktop_never_gets_a_vouch_and_its_computer_is_never_hosted() {
    let gateway = FakeGateway::start().await;
    let m = machine("device-link-stranger", "person-b", &gateway.url).await;
    let held = nexus_link::local::held;
    let desktop = Desktop::up(&m.desktop).await;
    let mut carried = desktop.carry("gw|org\nperson-a");
    let (stop, run) = m.run();
    until("the run hosts the CLI's own computer", || held(&m.cli)).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(
        !desktop.hub.owns(&m.sync),
        "another person's desktop never draws the run"
    );
    while let Ok(carried) = carried.try_recv() {
        assert!(
            !matches!(carried, nexus_link::local::Carried::Vouch { .. }),
            "and never gets a vouch"
        );
    }
    desktop.quit().await;
    let _ = stop.send(true);
    let _ = run.await;

    m.keep_desktop_computer("person-a");
    let (stop, run) = m.run();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(
        held(&m.cli) && !held(&m.desktop),
        "another person's computer stays theirs"
    );
    assert_eq!(gateway.dials_of("c_desk"), 0);
    let _ = stop.send(true);
    let _ = run.await;

    m.keep_desktop_computer("person-b");
    let (stop, run) = m.run();
    until("the run hosts its own person's vouched computer", || {
        held(&m.desktop) && gateway.dials_of("c_desk") > 0
    })
    .await;
    let _ = stop.send(true);
    let _ = run.await;
    gateway.task.abort();
    m.end().await;
}

//! The device link's run side over a real workbench: a run attaches to its computer's link host, which hands it a
//! phone's `command` and `watch` for its thread. The command runs once through the control loop's checks; the watch
//! sends the control state and the session's events.

use crate::support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::local::Hub;
use nexus_link::message::{Command, Message, Watch};
use nexus_workbench::Result;
use nexus_workbench::session_sync::control::Action;
use nexus_workbench::session_sync::control_loop::Performer;
use nexus_workbench::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, Policy};
use support::*;

struct Phone {
    identity: Identity,
    heads: Mutex<std::collections::HashMap<String, u64>>,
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
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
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
    let serving = tokio::spawn({
        let (hub, dir, stop) = (hub.clone(), dir.clone(), stop.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let agent = Arc::new(Agent::default());
    let run = tokio::spawn({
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
    let serving = tokio::spawn({
        let (hub, dir, stop) = (hub.clone(), dir.clone(), stop.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let run = tokio::spawn({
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
    let serving = tokio::spawn({
        let (hub, desktop, stop) = (hub.clone(), desktop.clone(), stop.clone());
        async move { hub.serve(&desktop, reply, stop).await }
    });
    let run = tokio::spawn({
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
    });
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = sync_id(&backend);

    // No host runs: the run hosts the link itself.
    let dir = std::path::PathBuf::from("/tmp").join(format!("nxl-hand-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let run = tokio::spawn({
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
    let serving = tokio::spawn({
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

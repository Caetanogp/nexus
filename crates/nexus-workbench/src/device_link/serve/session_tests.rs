//! One `serve` socket against a fake Gateway: the computer's uploads follow Gateway's answers, and a command Gateway
//! delivers twice runs once.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::serve::Link;
use nexus_link::serve_message::{Down, Up};
use serde_json::json;
use tokio::sync::mpsc;

use crate::computer::Info;
use crate::device_link::host::State;
use crate::device_link::run::ThreadRun;
use crate::event::{Usage, WbEvent};
use crate::session_sync::control::Action;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, LinkAccess, Policy};
use crate::store::Store;
use crate::{Config, Emit, Launch, LaunchRequest, ProcessEnd, Result, Workbench};

struct Key;

impl ContentKey for Key {
    fn epoch(&self) -> u64 {
        0
    }
    fn seal(&self, _: &str, _: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
        Ok(plaintext.to_vec())
    }
}

/// The account, and the sealed copies it deleted in Gateway.
struct Account(Identity, std::sync::Mutex<Vec<String>>);

impl Backend for Account {
    fn identity(&self) -> &Identity {
        &self.0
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
    fn head(&self, _: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        Box::pin(async { Ok(None) })
    }
    fn key(&self, _: &str, _: Option<u64>, _: ContentPolicy) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        Box::pin(async { Ok(Arc::new(Key) as Arc<dyn ContentKey>) })
    }
    fn append(&self, _: Batch) -> BoxFuture<'_, Result<u64>> {
        Box::pin(async { Ok(0) })
    }
    fn delete(&self, thread: &str) -> BoxFuture<'_, Result<()>> {
        self.1.lock().expect("deleted").push(thread.to_string());
        Box::pin(async { Ok(()) })
    }
    fn supports_control(&self) -> bool {
        true
    }
    fn delete_served_session<'a>(&'a self, computer_id: &'a str, session_id: &'a str) -> BoxFuture<'a, Result<()>> {
        self.1
            .lock()
            .expect("deleted")
            .push(format!("served:{computer_id}/{session_id}"));
        Box::pin(async { Ok(()) })
    }
}

struct Signed(Arc<Account>);

impl crate::Host for Signed {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { Err("no agent".into()) })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
    fn session_sync(&self) -> Option<Arc<dyn Backend>> {
        Some(self.0.clone())
    }
}

#[derive(Default)]
struct Agent {
    performed: AtomicUsize,
}

impl Performer for Agent {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, _: Action) -> BoxFuture<'a, Result<()>> {
        self.performed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

fn identity() -> Identity {
    Identity {
        scope: "gw|org".into(),
        user: "person-a".into(),
    }
}

/// A fake Gateway's end of one `serve` socket.
struct Gateway {
    up: mpsc::Receiver<Up>,
    down: mpsc::UnboundedSender<Down>,
}

impl Gateway {
    /// The computer's next message that `keep` keeps.
    async fn next(&mut self, keep: impl Fn(&Up) -> bool) -> Up {
        loop {
            let up = tokio::time::timeout(Duration::from_secs(10), self.up.recv())
                .await
                .expect("in time")
                .expect("the socket is up");
            if keep(&up) {
                return up;
            }
        }
    }

    async fn append(&mut self) -> (String, Vec<i64>) {
        match self.next(|up| matches!(up, Up::Append { .. })).await {
            Up::Append { session_id, events } => {
                assert!(
                    events.iter().all(|event| event.event.get("seq").is_none()),
                    "seq goes beside the event"
                );
                (session_id, events.iter().map(|event| event.seq).collect())
            }
            _ => unreachable!(),
        }
    }

    /// Nothing more uploads for a while.
    async fn quiet(&mut self) {
        let waited = tokio::time::timeout(Duration::from_millis(800), async {
            loop {
                match self.up.recv().await {
                    Some(Up::Append { .. }) | None => return,
                    Some(_) => {}
                }
            }
        })
        .await;
        assert!(waited.is_err(), "nothing uploads");
    }

    fn send(&self, down: Down) {
        self.down.send(down).expect("the computer listens");
    }
}

fn gap(session: &str, expected: i64) -> Down {
    Down::Error {
        code: "seq_gap".into(),
        session_id: Some(session.into()),
        expected: Some(expected),
        id: None,
    }
}

/// One computer with one synced session of three events, and its socket open to a fake Gateway.
struct Opened {
    root: PathBuf,
    wb: Workbench,
    record: crate::store::ThreadRecord,
    sync_id: String,
    agent: Arc<Agent>,
    full: Arc<AtomicUsize>,
    account: Arc<Account>,
    gateway: Gateway,
    socket: tokio::task::JoinHandle<()>,
}

impl Opened {
    /// Hello both ways, with Gateway holding nothing, and some phone that reads only sealed sync.
    async fn hello(&mut self) {
        self.hello_with(false).await;
    }

    /// Hello both ways, with Gateway holding nothing, and its word on whether every phone reads the session server.
    async fn hello_with(&mut self, viewers_ready: bool) {
        assert!(matches!(self.gateway.next(|_| true).await, Up::Hello { .. }));
        self.gateway.send(Down::Hello {
            server_time: json!(0),
            sessions: Vec::new(),
            viewers_ready,
        });
    }

    /// The sealed copies the account deleted in Gateway.
    fn deleted(&self) -> Vec<String> {
        self.account.1.lock().expect("deleted").clone()
    }

    /// Gateway holds the whole session, and sealed sync put all of it in Gateway before.
    async fn held_whole(&mut self) {
        self.wb
            .store()
            .sync_test_write("update session_sync_threads set confirmed = 3, epoch = 0", []);
        let sync_id = self.sync_id.clone();
        assert_eq!(self.gateway.append().await, (sync_id.clone(), vec![0, 1, 2]));
        self.gateway.send(Down::Appended {
            session_id: sync_id,
            last_seq: 2,
            placeholders: Vec::new(),
        });
    }

    fn close(self) {
        self.socket.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn open() -> Opened {
    let root = std::env::temp_dir().join(format!("nexus-serve-{}", uuid::Uuid::new_v4()));
    let account = Arc::new(Account(identity(), Default::default()));
    let wb = Workbench::new(
        Store::open(&root.join("test.sqlite3")).expect("store"),
        Arc::new(Signed(account.clone())),
        Config {
            scope: "gw|org".into(),
            ..Config::default()
        },
    )
    .expect("workbench");
    let record = crate::store::test_record("local-a", "gw|org");
    wb.store().insert_thread(&record).expect("thread");
    wb.store().sync_register("local-a", &identity()).expect("bound");
    for text in ["one", "two", "three"] {
        let event = WbEvent::User {
            text: text.into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        };
        wb.store().append("local-a", 123, &event).expect("event");
    }
    let sync_id = wb
        .store()
        .sync_target("local-a")
        .expect("target")
        .expect("bound")
        .sync_id;
    let agent = Arc::new(Agent::default());
    let computer = Arc::new(ThreadRun {
        wb: wb.clone(),
        performer: agent.clone(),
        local: "local-a".into(),
        sync_id: sync_id.clone(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    });
    let state = state(account.clone());
    let (outbox, up) = mpsc::channel(64);
    let (down, inbox) = mpsc::unbounded_channel();
    let full = Arc::new(AtomicUsize::new(0));
    let told = full.clone();
    let socket = nexus_task::spawn(super::run(
        computer,
        state,
        Link { outbox, inbox },
        Arc::new(move || {
            told.fetch_add(1, Ordering::SeqCst);
        }),
        Arc::new(nexus_link::local::Hub::default()),
    ));
    Opened {
        root,
        wb,
        record,
        sync_id,
        agent,
        full,
        account,
        gateway: Gateway { up, down },
        socket,
    }
}

/// The link host's state for the test computer.
fn state(account: Arc<Account>) -> State {
    State {
        backend: account,
        access: LinkAccess {
            gateway: "https://gw.example".into(),
            tenant_id: "org".into(),
            person_id: "person-a".into(),
            token: "token".into(),
            client: "test".into(),
        },
        device: "dev_computer".into(),
        info: Info {
            available: true,
            computer_id: "computer".into(),
            name: "Test computer".into(),
            enabled: true,
            scope: None,
            runner_device_id: Some("dev_computer".into()),
            generation: 1,
        },
        switch: true,
        enabled: true,
        untrusted: false,
    }
}

/// The phone's requests over the session server, as `packages/kit` sends them: each reads as a request here.
#[test]
fn a_phone_request_from_the_session_server_reads_as_a_request() {
    let contract: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../packages/kit/src/fixtures/served-requests.json"
    ))
    .expect("fixture");
    let requests = contract["requests"].as_array().expect("requests");
    assert!(!requests.is_empty());
    let state = state(Arc::new(Account(identity(), Default::default())));
    for message in requests {
        // Gateway passes the phone's `request` on as it is, with the phone's device and its own deadline.
        let delivered = json!({"type": "request", "id": message["id"], "request": message["request"], "device": "dev_phone", "expiresAt": 10_000});
        let Ok(Down::Request {
            id,
            request,
            device,
            expires_at,
        }) = serde_json::from_value::<Down>(delivered)
        else {
            panic!("not a request: {message}");
        };
        let expiry = super::plan::request_expiry(0, &expires_at);
        let body = super::request_body(&state, &id, request, &device, 0, expiry);
        assert!(crate::computer::link_request::readable(&body), "{body}");
    }
}

/// The person allowed `dev_phone` on this computer: a command from a device without that grant is `not_allowed`.
fn allow_the_phone(wb: &Workbench, identity: &Identity) {
    wb.store()
        .control_grant(identity, crate::session_sync::DeviceTrust::Approvals, "dev_phone")
        .expect("granted");
}

fn command(id: &str, session: &str, action: serde_json::Value, issued_at: i64) -> Down {
    Down::Command {
        id: id.into(),
        session_id: session.into(),
        action,
        device: "dev_phone".into(),
        issued_at: json!(issued_at),
        expires_at: serde_json::Value::Null,
    }
}

/// The command's last state, past `claimed`.
async fn ended(gateway: &mut Gateway, id: &str) -> (String, Option<String>) {
    loop {
        match gateway.next(|up| matches!(up, Up::CommandState { .. })).await {
            Up::CommandState { id: of, state, reason } if of == id && state != "claimed" => return (state, reason),
            _ => {}
        }
    }
}

#[tokio::test]
async fn the_sealed_copy_stays_while_some_phone_reads_only_sealed_sync() {
    let mut opened = open();
    opened.hello().await;
    opened.held_whole().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let kept = opened.wb.store().kept(&identity()).expect("kept");
    assert!(kept[0].confirmed && !kept[0].sealed_deleted);
    assert!(
        opened.deleted().is_empty(),
        "phones that read only sealed sync keep the session"
    );
    opened.close();
}

#[tokio::test]
async fn the_sealed_copy_goes_once_every_phone_reads_the_session_server() {
    let mut opened = open();
    opened.hello_with(true).await;
    // A sealed upload holds the session's sync lock: the sealed copy waits for it.
    let lock = opened.wb.session_sync_lock("local-a");
    let sealing = lock.lock().await;
    opened.held_whole().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(opened.deleted().is_empty(), "not beside a sealed upload");
    drop(sealing);
    let kept = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let kept = opened.wb.store().kept(&identity()).expect("kept");
            if kept.iter().any(|kept| kept.sealed_deleted) {
                return kept;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("in time");
    assert_eq!(kept[0].sync_id, opened.sync_id);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(opened.deleted(), [opened.sync_id.clone()], "deleted once");
    opened.close();
}

#[tokio::test]
async fn the_sealed_copy_stays_when_gateway_takes_back_its_word_before_the_delete() {
    let mut opened = open();
    opened.hello_with(true).await;
    let lock = opened.wb.session_sync_lock("local-a");
    let sealing = lock.lock().await;
    opened.held_whole().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    // A released phone signed in: Gateway turns `viewersReady` off while the delete waits for the lock.
    opened.gateway.send(Down::Viewers { ready: false });
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(sealing);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(opened.deleted().is_empty());
    assert!(!opened.wb.viewers_ready(&identity()));
    opened.close();
}

#[tokio::test]
async fn a_queued_send_runs_when_the_computer_wakes_and_an_old_stop_does_not() {
    let mut opened = open();
    let identity = identity();
    opened
        .wb
        .store()
        .set_control_enabled(&identity, true)
        .expect("Remote control on");
    allow_the_phone(&opened.wb, &identity);
    opened.hello().await;
    let sync_id = opened.sync_id.clone();
    assert_eq!(opened.gateway.append().await, (sync_id.clone(), vec![0, 1, 2]));
    opened.gateway.send(Down::Appended {
        session_id: sync_id.clone(),
        last_seq: 2,
        placeholders: Vec::new(),
    });
    let now = crate::now_ms();
    let (send, stop) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let text = json!({"kind": "send", "text": "while you slept"});
    opened.gateway.send(command(&send, &sync_id, text, now - 10 * 60_000));
    assert_eq!(ended(&mut opened.gateway, &send).await, ("completed".into(), None));
    assert_eq!(opened.agent.performed.load(Ordering::SeqCst), 1, "the send ran once");
    opened
        .gateway
        .send(command(&stop, &sync_id, json!({"kind": "stop"}), now - 2 * 60_000));
    assert_eq!(
        ended(&mut opened.gateway, &stop).await,
        ("rejected".into(), Some("expired".into()))
    );
    assert_eq!(opened.agent.performed.load(Ordering::SeqCst), 1, "the stop never ran");
    opened.close();
}

#[tokio::test]
async fn uploads_follow_gateways_answers_and_a_redelivered_command_runs_once() {
    let mut opened = open();
    opened.hello().await;
    let (wb, record, sync_id, agent, full) = (
        opened.wb.clone(),
        opened.record.clone(),
        opened.sync_id.clone(),
        opened.agent.clone(),
        opened.full.clone(),
    );
    let gateway = &mut opened.gateway;

    // The list row and the whole session from seq 0.
    match gateway.next(|up| matches!(up, Up::Session { .. })).await {
        Up::Session {
            session_id, summary, ..
        } => {
            assert_eq!(session_id, sync_id);
            assert_eq!(summary.title, record.summary.title);
        }
        _ => unreachable!(),
    }
    assert_eq!(gateway.append().await, (sync_id.clone(), vec![0, 1, 2]));

    // A gap: Gateway holds only seq 0, so the upload resends from 1.
    gateway.send(gap(&sync_id, 1));
    assert_eq!(gateway.append().await, (sync_id.clone(), vec![1, 2]));
    // Stored, one event as a placeholder: nothing is sent again.
    gateway.send(Down::Appended {
        session_id: sync_id.clone(),
        last_seq: 2,
        placeholders: vec![1],
    });
    gateway.quiet().await;

    // A conflict: the session goes up again, whole, under a new id.
    gateway.send(Down::Error {
        code: "seq_conflict".into(),
        session_id: Some(sync_id.clone()),
        expected: None,
        id: None,
    });
    let renamed = match gateway.next(|up| matches!(up, Up::Session { .. })).await {
        Up::Session { session_id, .. } => session_id,
        _ => unreachable!(),
    };
    assert_ne!(renamed, sync_id);
    assert_eq!(gateway.append().await, (renamed.clone(), vec![0, 1, 2]));
    gateway.send(Down::Appended {
        session_id: renamed.clone(),
        last_seq: 2,
        placeholders: Vec::new(),
    });

    // A command Gateway delivers twice: the second answers from the first and runs nothing.
    let id = uuid::Uuid::new_v4().to_string();
    let command = command(&id, &renamed, json!({"kind": "stop"}), crate::now_ms());
    let states = |up: &Up| matches!(up, Up::CommandState { .. });
    gateway.send(command.clone());
    let first_end = loop {
        match gateway.next(states).await {
            Up::CommandState { state, .. } if state == "claimed" => continue,
            Up::CommandState { state, .. } => break state,
            _ => unreachable!(),
        }
    };
    gateway.send(command);
    match gateway.next(states).await {
        Up::CommandState {
            id: again,
            state,
            reason,
        } => {
            assert_eq!(again, id);
            assert_ne!(state, "claimed", "never claimed twice");
            if first_end == "completed" {
                assert_eq!(state, "completed");
            } else {
                assert_eq!((state.as_str(), reason.as_deref()), ("rejected", Some("duplicate")));
            }
        }
        _ => unreachable!(),
    }
    assert!(agent.performed.load(Ordering::SeqCst) <= 1, "it ran at most once");

    // A full store stops uploads, and the panel hears of it.
    gateway.send(Down::Error {
        code: "session_store_full".into(),
        session_id: None,
        expected: None,
        id: None,
    });
    let event = WbEvent::User {
        text: "four".into(),
        images: vec![],
        from: None,
        inbox_ids: vec![],
    };
    wb.store().append("local-a", 124, &event).expect("event");
    gateway.quiet().await;
    assert_eq!(full.load(Ordering::SeqCst), 1);

    opened.close();
}

/// A run's computer: its own store with one synced session of three events, in `status`, Remote control on.
#[cfg(unix)]
fn a_run(
    root: &std::path::Path,
    status: crate::event::ThreadStatus,
) -> (Workbench, Arc<ThreadRun>, Arc<Agent>, Arc<Account>) {
    let account = Arc::new(Account(identity(), Default::default()));
    let wb = Workbench::new(
        Store::open(&root.join("run.sqlite3")).expect("store"),
        Arc::new(Signed(account.clone())),
        Config {
            scope: "gw|org".into(),
            ..Config::default()
        },
    )
    .expect("workbench");
    let mut record = crate::store::test_record("local-r", "gw|org");
    record.summary.status = status;
    wb.store().insert_thread(&record).expect("thread");
    wb.store().sync_register("local-r", &identity()).expect("bound");
    for text in ["one", "two", "three"] {
        let event = WbEvent::User {
            text: text.into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        };
        wb.store().append("local-r", 123, &event).expect("event");
    }
    wb.store()
        .set_control_enabled(&identity(), true)
        .expect("Remote control on");
    allow_the_phone(&wb, &identity());
    let sync_id = wb
        .store()
        .sync_target("local-r")
        .expect("target")
        .expect("bound")
        .sync_id;
    let agent = Arc::new(Agent::default());
    let run = Arc::new(ThreadRun {
        wb: wb.clone(),
        performer: agent.clone(),
        local: "local-r".into(),
        sync_id,
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    });
    (wb, run, agent, account)
}

/// A link host with no session of its own, its runs' socket in `dir`, and its `serve` socket open to a fake Gateway
/// as `host`'s account.
#[cfg(unix)]
async fn a_host(
    root: &std::path::Path,
    dir: &std::path::Path,
    host: Identity,
) -> (Gateway, Vec<tokio::task::AbortHandle>) {
    let account = Arc::new(Account(host, Default::default()));
    let wb = Workbench::new(
        Store::open(&root.join("host.sqlite3")).expect("store"),
        Arc::new(Signed(account.clone())),
        Config::default(),
    )
    .expect("workbench");
    let computer = Arc::new(ThreadRun {
        wb,
        performer: Arc::new(Agent::default()),
        local: "none".into(),
        sync_id: "none".into(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    });
    let hub = Arc::new(nexus_link::local::Hub::default());
    let (_stop, stop) = tokio::sync::watch::channel(false);
    let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
    let runs = nexus_task::spawn({
        let (hub, dir) = (hub.clone(), dir.to_path_buf());
        async move {
            let _stop = _stop;
            let _ = hub.serve(&dir, reply, stop).await;
        }
    });
    let (outbox, up) = mpsc::channel(64);
    let (down, inbox) = mpsc::unbounded_channel();
    let socket = nexus_task::spawn(super::run(
        computer,
        state(account),
        Link { outbox, inbox },
        Arc::new(|| {}),
        hub,
    ));
    let mut gateway = Gateway { up, down };
    assert!(
        matches!(gateway.next(|_| true).await, Up::Hello { .. }),
        "the host says hello"
    );
    gateway.send(Down::Hello {
        server_time: json!(0),
        sessions: Vec::new(),
        viewers_ready: false,
    });
    (gateway, vec![runs.abort_handle(), socket.abort_handle()])
}

/// Attaches `run` to the host in `dir`, as a CLI run does; it serves until `stop`.
#[cfg(unix)]
async fn attach(
    dir: &std::path::Path,
    wb: Workbench,
    run: Arc<ThreadRun>,
    account: Arc<Account>,
) -> tokio::sync::watch::Sender<bool> {
    let attachment = loop {
        if let Ok(attachment) = nexus_link::local::attach(dir, vec![run.sync_id.clone()]).await {
            break attachment;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    nexus_task::spawn(async move {
        wb.serve_attachment(
            attachment,
            account,
            run,
            crate::device_link::run::Leave::Never,
            &mut stopped,
        )
        .await;
    });
    stop
}

#[cfg(unix)]
fn short_dir() -> PathBuf {
    // Short: a Unix socket's path is limited to about 100 bytes.
    PathBuf::from("/tmp").join(format!("nxc-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]))
}

/// The desktop's link host carries a CLI run's session on its own `serve` socket: the phone sees it under the one
/// computer, its commands reach the run, and the run's going leaves it interrupted, not running.
#[cfg(unix)]
#[tokio::test]
async fn an_attached_runs_session_goes_up_as_the_hosts_and_its_commands_reach_the_run() {
    let (root, dir) = (
        std::env::temp_dir().join(format!("nexus-carry-{}", uuid::Uuid::new_v4())),
        short_dir(),
    );
    let (mut gateway, host) = a_host(&root, &dir, identity()).await;
    let (wb, run, agent, account) = a_run(&root, crate::event::ThreadStatus::Running);
    let sync_id = run.sync_id.clone();
    let stop = attach(&dir, wb, run, account).await;

    match gateway.next(|up| matches!(up, Up::Session { .. })).await {
        Up::Session { session_id, status, .. } => {
            assert_eq!((session_id, status.as_str()), (sync_id.clone(), "running"))
        }
        _ => unreachable!(),
    }
    assert_eq!(gateway.append().await, (sync_id.clone(), vec![0, 1, 2]));
    gateway.send(Down::Appended {
        session_id: sync_id.clone(),
        last_seq: 2,
        placeholders: Vec::new(),
    });
    let send = uuid::Uuid::new_v4().to_string();
    let text = json!({"kind": "send", "text": "from the phone"});
    gateway.send(command(&send, &sync_id, text, crate::now_ms()));
    assert_eq!(ended(&mut gateway, &send).await, ("completed".into(), None));
    assert_eq!(agent.performed.load(Ordering::SeqCst), 1, "the run ran it");

    let _ = stop.send(true);
    match gateway.next(|up| matches!(up, Up::Session { .. })).await {
        Up::Session { session_id, status, .. } => {
            assert_eq!(
                (session_id, status.as_str()),
                (sync_id, "interrupted"),
                "no one runs it now"
            )
        }
        _ => unreachable!(),
    }
    host.iter().for_each(tokio::task::AbortHandle::abort);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(dir);
}

/// A host signed in as another account never carries a run's session: nothing of it goes up.
#[cfg(unix)]
#[tokio::test]
async fn a_run_of_another_account_is_not_carried() {
    let (root, dir) = (
        std::env::temp_dir().join(format!("nexus-carry-{}", uuid::Uuid::new_v4())),
        short_dir(),
    );
    let other = Identity {
        scope: "gw|org".into(),
        user: "person-b".into(),
    };
    let (mut gateway, host) = a_host(&root, &dir, other).await;
    let (wb, run, _agent, account) = a_run(&root, crate::event::ThreadStatus::Running);
    let _stop = attach(&dir, wb, run, account).await;
    gateway.quiet().await;
    host.iter().for_each(tokio::task::AbortHandle::abort);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(dir);
}

/// The desktop app's computer: its runner device signs, and Gateway takes each vouch it is sent.
#[cfg(unix)]
struct Runner {
    identity: Identity,
    run: Arc<ThreadRun>,
    key: nexus_client::e2e::DeviceKey,
    sent: std::sync::Mutex<Vec<(String, String, crate::session_sync::MachineProof)>>,
}

#[cfg(unix)]
impl Backend for Runner {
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
    fn head(&self, _: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        Box::pin(async { Ok(None) })
    }
    fn key(&self, _: &str, _: Option<u64>, _: ContentPolicy) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        Box::pin(async { Ok(Arc::new(Key) as Arc<dyn ContentKey>) })
    }
    fn append(&self, _: Batch) -> BoxFuture<'_, Result<u64>> {
        Box::pin(async { Ok(0) })
    }
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    fn link_sign(&self, message: &[u8]) -> Option<[u8; 64]> {
        Some(self.key.sign(std::str::from_utf8(message).ok()?))
    }
    fn vouch_machine_device<'a>(
        &'a self,
        computer_id: &'a str,
        device_id: &'a str,
        proof: &'a crate::session_sync::MachineProof,
    ) -> BoxFuture<'a, Result<()>> {
        let sent = (computer_id.to_string(), device_id.to_string(), proof.clone());
        self.sent.lock().expect("sent").push(sent);
        Box::pin(async { Ok(()) })
    }
}

#[cfg(unix)]
impl crate::device_link::host::Computer for Runner {
    fn workbench(&self) -> &Workbench {
        &self.run.wb
    }
    fn info(&self) -> BoxFuture<'_, Option<Info>> {
        Box::pin(async { None })
    }
    fn request<'a>(&'a self, _: &'a str, _: serde_json::Value) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async { serde_json::Value::Null })
    }
    fn performer(&self) -> Arc<dyn Performer> {
        self.run.performer.clone()
    }
    fn owns(&self, _: &Identity, _: &str) -> Option<String> {
        None
    }
    fn capabilities(&self) -> Vec<String> {
        Vec::new()
    }
    fn drain(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    fn vouches(&self) -> bool {
        true
    }
}

/// The runner device's host offers its computer to a carried run, and sends the run's vouch to Gateway with its own
/// half: the run hears Gateway's answer.
#[cfg(unix)]
#[tokio::test]
async fn the_runners_host_offers_its_computer_and_sends_a_runs_vouch_to_gateway() {
    use nexus_link::local::{Offer, Serving, Vouch};
    let (root, dir) = (
        std::env::temp_dir().join(format!("nexus-vouch-{}", uuid::Uuid::new_v4())),
        short_dir(),
    );
    std::fs::create_dir_all(&root).expect("folder");
    let (_wb, run, _agent, _account) = a_run(&root, crate::event::ThreadStatus::Running);
    let runner = Arc::new(Runner {
        identity: identity(),
        run,
        key: nexus_client::e2e::DeviceKey::generate(),
        sent: Default::default(),
    });
    let mut state = state(Arc::new(Account(identity(), Default::default())));
    state.backend = runner.clone();
    let hub = Arc::new(nexus_link::local::Hub::default());
    let (_stop, stop) = tokio::sync::watch::channel(false);
    let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
    let runs = nexus_task::spawn({
        let (hub, dir) = (hub.clone(), dir.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let mut attachment = loop {
        if let Ok(attachment) = nexus_link::local::attach(&dir, vec!["t1".into()]).await {
            break attachment;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let (outbox, up) = mpsc::channel(64);
    let (down, inbox) = mpsc::unbounded_channel();
    let socket = nexus_task::spawn(super::run(
        runner.clone(),
        state,
        Link { outbox, inbox },
        Arc::new(|| {}),
        hub,
    ));
    let gateway = Gateway { up, down };
    gateway.send(Down::Hello {
        server_time: json!(0),
        sessions: Vec::new(),
        viewers_ready: false,
    });
    async fn next(serving: &mut mpsc::Receiver<Serving>) -> Serving {
        tokio::time::timeout(Duration::from_secs(10), serving.recv())
            .await
            .expect("in time")
            .expect("the host is up")
    }
    assert!(matches!(next(&mut attachment.serving).await, Serving::Open { .. }));
    assert_eq!(
        next(&mut attachment.serving).await,
        Serving::Offer(Offer {
            computer_id: "computer".into(),
            runner_device_id: "dev_computer".into(),
            name: "Test computer".into(),
            generation: 1,
        })
    );
    let proof = Vouch {
        device_id: "dev_cli".into(),
        issued_at: "2026-12-04T10:00:00.000Z".into(),
        device_signature: nexus_link::auth::b64(&[7; 64]),
    };
    assert!(attachment.replier().vouch(proof.clone()).await);
    loop {
        match next(&mut attachment.serving).await {
            Serving::Vouched { computer_id, refused } => {
                assert_eq!((computer_id.as_str(), refused), ("computer", None));
                break;
            }
            Serving::Down(_) => {}
            other => panic!("{other:?}"),
        }
    }
    let sent = runner.sent.lock().expect("sent").clone();
    assert_eq!(sent.len(), 1);
    let (computer, device, body) = &sent[0];
    assert_eq!((computer.as_str(), device.as_str()), ("computer", "dev_cli"));
    assert_eq!(
        body.device_signature, proof.device_signature,
        "the run's half, as it sent it"
    );
    let text = nexus_link::auth::same_machine_proof(
        "https://gw.example",
        "org",
        "person-a",
        "computer",
        "dev_computer",
        "dev_cli",
        &proof.issued_at,
    );
    assert!(nexus_link::auth::verify(
        &runner.key.signing_key(),
        text.as_bytes(),
        &body.runner_signature
    ));
    runs.abort();
    socket.abort();
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_new_title_sends_the_list_row_again() {
    let mut opened = open();
    opened.hello().await;
    let is_row = |up: &Up| matches!(up, Up::Session { .. });
    opened.gateway.next(is_row).await;
    // An automatic title: the session's time stays as it was.
    let mut record = opened.record.clone();
    record.summary.title = "Fix the login page".into();
    opened.wb.store().save_thread(&record).expect("saved");
    match opened.gateway.next(is_row).await {
        Up::Session { summary, .. } => assert_eq!(summary.title, "Fix the login page"),
        _ => unreachable!(),
    }
    opened.close();
}

/// A CLI run that hosts the desktop app's computer never deletes old session copies under the desktop's id: the CLI
/// store's list is the CLI computer's, and the desktop app serves its own copies. The CLI's own computer deletes them.
#[tokio::test]
async fn a_run_hosting_the_desktops_computer_leaves_the_desktops_copies() {
    let opened = open();
    opened.wb.store().sync_test_write(
        "insert into session_server_old_copies(scope,owner,server_id) values('gw|org','person-a','s_old')",
        [],
    );
    let run = |machine| ThreadRun {
        wb: opened.wb.clone(),
        performer: opened.agent.clone(),
        local: "local-a".into(),
        sync_id: opened.sync_id.clone(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine,
        void: Default::default(),
        leasing: Default::default(),
    };
    let desktop = nexus_link::local::Offer {
        computer_id: "c_desk".into(),
        runner_device_id: "dev_desk".into(),
        name: "Mac".into(),
        generation: 1,
    };
    let mut on_desktop = state(opened.account.clone());
    on_desktop.info.computer_id = "c_desk".into();
    crate::device_link::serve::delete_old_copies_once(&run(Some(desktop)), &on_desktop).await;
    assert!(opened.deleted().is_empty(), "nothing deleted under the desktop's id");
    assert_eq!(
        opened.wb.store().old_server_copies(&identity()).expect("old"),
        ["s_old"],
        "the copy waits for the CLI's own computer"
    );

    crate::device_link::serve::delete_old_copies_once(&run(None), &state(opened.account.clone())).await;
    assert_eq!(opened.deleted(), ["served:computer/s_old"]);
    assert!(
        opened
            .wb
            .store()
            .old_server_copies(&identity())
            .expect("old")
            .is_empty()
    );
    opened.close();
}

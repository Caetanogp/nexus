//! The link host's routing and sends. A CLI run hosting the link answers only its own thread: a message for another
//! run's thread reaches that run, though the CLI's shared session log holds both. Sends wait for room in the phone's
//! session and on its link.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::channel::{Accepted, Link, Out};
use nexus_link::local::Delivery;
use nexus_link::message::{Auth, Command, CommandState, Message, Watch};
use nexus_link::session::{Outbox, Sessions};
use serde_json::json;
use tokio::sync::{mpsc, watch};

use super::host::{Host, State};
use super::run::ThreadRun;
use crate::computer::Info;
use crate::event::Usage;
use crate::session_sync::control::Action;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, LinkAccess, Policy};
use crate::store::Store;
use crate::{Config, Emit, Launch, LaunchRequest, ProcessEnd, Result, Workbench};

pub(super) struct NoAgents;

impl crate::Host for NoAgents {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { panic!("the routing test starts no agent") })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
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

/// The person's account. `.1`: whether the organization lets its people open sessions in a browser.
struct Account(Identity, bool);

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
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    fn supports_control(&self) -> bool {
        true
    }
    fn web_sessions(&self) -> BoxFuture<'_, Result<bool>> {
        let allowed = self.1;
        Box::pin(async move { Ok(allowed) })
    }
}

/// The hosting run's agent: it must never be asked to do another run's work.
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

pub(super) fn identity() -> Identity {
    Identity {
        scope: "gw|org".into(),
        user: "person-a".into(),
    }
}

fn state() -> State {
    State {
        backend: Arc::new(Account(identity(), true)),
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

/// A phone's session on a link whose outbox holds `room` messages: the app's way to it, and what the link carries.
fn session(room: usize) -> (Outbox, mpsc::Receiver<Out>, mpsc::Sender<serde_json::Value>) {
    let (to_computer, inbox) = mpsc::channel(16);
    let (outbox, from_computer) = mpsc::channel(room);
    let accepted = Accepted {
        device: "dev_phone".into(),
        auth: Auth {
            device: "dev_phone".into(),
            ..Auth::default()
        },
        link: Link { inbox, outbox },
    };
    let app = Arc::new(Sessions::default())
        .attach(accepted, nexus_link::message::Hello::default())
        .expect("a session");
    (app.outbox, from_computer, to_computer)
}

async fn delivered(deliveries: &mut mpsc::Receiver<Delivery>) -> Delivery {
    tokio::time::timeout(Duration::from_secs(10), deliveries.recv())
        .await
        .expect("in time")
        .expect("the host is up")
}

/// The next message the computer sent on the link, past its `hello`.
async fn answered(phone: &mut mpsc::Receiver<Out>) -> Message {
    loop {
        let out = tokio::time::timeout(Duration::from_secs(10), phone.recv())
            .await
            .expect("in time")
            .expect("the link is up");
        match out {
            Out::Doc(doc) if doc["type"] == "hello" => continue,
            Out::Doc(doc) => return serde_json::from_value(doc).expect("a message"),
            other => panic!("a document: {other:?}"),
        }
    }
}

pub(super) fn workbench() -> Workbench {
    Workbench::new(
        Store::in_memory().expect("store"),
        Arc::new(NoAgents),
        Config {
            scope: "gw|org".into(),
            ..Config::default()
        },
    )
    .expect("workbench")
}

/// A machine with nothing installed: the request below never gets that far.
pub(super) struct Bare;

impl crate::api::Machine for Bare {
    fn tool_path(&self) -> String {
        String::new()
    }
    fn home(&self) -> Result<PathBuf> {
        Err("no home".into())
    }
    fn agent(&self, agent: crate::event::SessionAgent) -> crate::api::AgentInfo {
        crate::api::AgentInfo {
            agent,
            path: None,
            version: None,
            models: None,
            problem: None,
        }
    }
    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }
}

/// A request this computer cannot admit is refused, and the refusal still names the request and the computer, so the
/// phone shows its message instead of a protocol error.
#[tokio::test]
async fn link_request_refusals_name_the_request_and_the_computer() {
    let api = crate::api::Api::new(workbench(), Arc::new(Bare));
    let id = "4f0c2f5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e";
    let body = json!({"version": 1, "kind": "computerRequest", "id": id, "computerId": "computer",
        "operation": {"kind": "describeProjects"}});
    let reply = api.link_request("dev_phone", body).await;
    assert_eq!(reply["requestId"], id);
    assert_eq!(reply["computerId"], "computer");
    assert_eq!(
        (reply["result"]["kind"].as_str(), reply["result"]["code"].as_str()),
        (Some("refused"), Some("unavailable"))
    );
}

#[tokio::test]
async fn a_cli_host_hands_another_runs_thread_to_that_run() {
    let wb = workbench();
    let agent = Arc::new(Agent::default());
    let run = ThreadRun {
        wb: wb.clone(),
        performer: agent.clone(),
        local: "local-a".into(),
        sync_id: "thread-a".into(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    };
    let host = Host::new(Arc::new(run));
    assert_eq!(
        host.computer.owns(&identity(), "thread-a"),
        Some("local-a".into()),
        "its own thread"
    );
    assert_eq!(host.computer.owns(&identity(), "thread-b"), None, "not another run's");

    // Run B attaches to the host over its socket.
    let dir = PathBuf::from("/tmp").join(format!("nxl-route-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (stop_tx, stop) = watch::channel(false);
    let reply: nexus_link::local::Reply = Arc::new(|_, _| Box::pin(async {}));
    let serving = nexus_task::spawn({
        let (hub, dir) = (host.hub.clone(), dir.clone());
        async move { hub.serve(&dir, reply, stop).await }
    });
    let mut b = loop {
        if let Ok(run) = nexus_link::local::attach(&dir, vec!["thread-b".into()]).await {
            break run;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    while !host.hub.owns("thread-b") {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let state = state();
    let (outbox, mut phone, _to_computer) = session(4);
    let mut watches = HashMap::new();
    let command = Message::Command(Command {
        id: uuid::Uuid::new_v4().to_string(),
        thread_id: "thread-b".into(),
        action: json!({"kind": "send", "text": "for run B"}),
    });
    host.route(7, "dev_phone", &state, command.clone(), &outbox, &mut watches)
        .await;
    let to_b = delivered(&mut b.deliveries).await;
    assert_eq!((to_b.peer, to_b.message), (7, command), "run B gets its command");
    let watch = Message::Watch(Watch {
        thread_id: "thread-b".into(),
        after: None,
    });
    host.route(7, "dev_phone", &state, watch.clone(), &outbox, &mut watches)
        .await;
    assert_eq!(delivered(&mut b.deliveries).await.message, watch, "and its watch");
    assert!(watches.is_empty(), "the host watches nothing of B's");
    assert_eq!(agent.performed.load(Ordering::SeqCst), 0, "run A's agent did nothing");

    // A thread no run owns: the phone hears so, and a watch error names the thread.
    let stranger = uuid::Uuid::new_v4().to_string();
    let command = Message::Command(Command {
        id: stranger.clone(),
        thread_id: "thread-c".into(),
        action: json!({"kind": "stop"}),
    });
    host.route(7, "dev_phone", &state, command, &outbox, &mut watches).await;
    assert_eq!(
        answered(&mut phone).await,
        Message::CommandState(CommandState {
            id: stranger,
            state: "rejected".into(),
            reason: Some("unknown_thread".into()),
        })
    );
    let watch = Message::Watch(Watch {
        thread_id: "thread-c".into(),
        after: None,
    });
    host.route(7, "dev_phone", &state, watch, &outbox, &mut watches).await;
    match answered(&mut phone).await {
        Message::Error(error) => {
            assert_eq!(
                (error.thread_id.as_deref(), error.code.as_str()),
                (Some("thread-c"), "unknown_thread")
            );
        }
        other => panic!("a watch error: {other:?}"),
    }

    // A request to a CLI run is refused, and the refusal still names the request and the computer.
    let request = json!({"id": "4f0c2f5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e", "computerId": "computer"});
    host.route(
        7,
        "dev_phone",
        &state,
        Message::Request {
            id: "r".into(),
            request,
        },
        &outbox,
        &mut watches,
    )
    .await;
    match answered(&mut phone).await {
        Message::Reply { id, reply } => {
            assert_eq!(id, "r");
            assert_eq!(reply["requestId"], "4f0c2f5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e");
            assert_eq!(reply["computerId"], "computer");
            assert_eq!(reply["result"]["kind"], "refused");
        }
        other => panic!("a reply: {other:?}"),
    }

    let _ = stop_tx.send(true);
    let _ = serving.await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A watch's sends wait for room in the session and on a link whose outbox is far smaller than the backlog: all of it
/// arrives, in order.
#[tokio::test]
async fn a_backlog_larger_than_the_outbox_waits_and_arrives_whole() {
    let (outbox, mut phone, _to_computer) = session(1);
    let send = super::peer::link_send(outbox);
    const BACKLOG: i64 = 300;
    let sending = nexus_task::spawn(async move {
        for t in 0..BACKLOG {
            assert!(send(Message::Pong { t }).await, "the link is up");
        }
    });
    for t in 0..BACKLOG {
        if t % 50 == 0 {
            // A phone that reads slowly.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(answered(&mut phone).await, Message::Pong { t });
    }
    sending.await.expect("every send went through");
}

/// The `command.state`s a synchronous callback reports go out in order, each after the last, never dropped.
#[tokio::test]
async fn command_states_go_out_in_order_and_whole() {
    let (outbox, mut phone, _to_computer) = session(1);
    let states = super::in_order(move |message| {
        let outbox = outbox.clone();
        async move { outbox.send(message).await }
    });
    for t in 0..100 {
        states.send(Message::Pong { t }).expect("queued");
    }
    for t in 0..100 {
        assert_eq!(answered(&mut phone).await, Message::Pong { t });
    }
}

/// The `hello` names the direct path twice: `direct` as it always was, and `directTls` with the certificate's pin and the
/// same addresses over `wss`, only while there is a direct path and the listener serves TLS.
#[tokio::test]
async fn the_hello_names_the_direct_path_over_tls_beside_the_plain_one() {
    let run = ThreadRun {
        wb: workbench(),
        performer: Arc::new(Agent::default()),
        local: "local-a".into(),
        sync_id: "thread-a".into(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    };
    let host = Host::new(Arc::new(run));
    let state = state();
    let pin = "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA";
    let direct = vec![
        "ws://192.168.1.20:49200/v1/link".to_string(),
        "ws://[fd00::5]:49200/v1/link".to_string(),
    ];

    host.serving(direct.clone(), Some(pin.into()));
    let hello = serde_json::to_value(Message::Hello(host.hello(&state))).expect("json");
    assert_eq!(hello["direct"], json!(direct), "direct is unchanged");
    assert_eq!(
        hello["directTls"],
        json!({"cert": pin, "urls": ["wss://192.168.1.20:49200/v1/link", "wss://[fd00::5]:49200/v1/link"]})
    );

    host.serving(Vec::new(), Some(pin.into()));
    let hello = serde_json::to_value(Message::Hello(host.hello(&state))).expect("json");
    assert!(hello.get("directTls").is_none(), "no direct path, no directTls");

    host.serving(direct, None);
    let hello = serde_json::to_value(Message::Hello(host.hello(&state))).expect("json");
    assert!(hello.get("directTls").is_none(), "no TLS, no directTls");
}

/// Gateway that does not answer the device check, or fails it, is a network problem: the computer says so, and its
/// phones dial again instead of hearing that it signed out.
#[tokio::test]
async fn a_gateway_that_does_not_answer_is_not_a_sign_out() {
    use super::host::{Absent, device_or_unreachable, ended};
    use super::state::LinkState;
    use nexus_link::message::Bye;

    let wait = Duration::from_millis(20);
    let hangs = std::future::pending::<std::result::Result<String, String>>();
    assert_eq!(device_or_unreachable(hangs, wait).await, Err(Absent::Unreachable));
    let fails = async { Err::<String, _>("connection refused".to_string()) };
    assert_eq!(device_or_unreachable(fails, wait).await, Err(Absent::Unreachable));
    let answers = async { Ok::<_, String>("dev_computer".to_string()) };
    assert_eq!(device_or_unreachable(answers, wait).await, Ok("dev_computer".into()));

    let host = Host::new(Arc::new(ThreadRun {
        wb: workbench(),
        performer: Arc::new(Agent::default()),
        local: "local-a".into(),
        sync_id: "thread-a".into(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    }));
    host.set_state(Err(Absent::Unreachable));
    assert_eq!(host.link_state(), LinkState::error("network"));
    assert_eq!(host.link_state().describe(), "error: Nexus Gateway can't be reached");
    host.set_state(Err(Absent::SignedOut));
    assert_eq!(host.link_state(), LinkState::error("signed_out"));

    let linked = state();
    assert_eq!(ended(Some(&linked), Err(Absent::Unreachable)), Some(Bye::ShuttingDown));
    assert_eq!(ended(Some(&linked), Err(Absent::SignedOut)), Some(Bye::SignedOut));
    assert_eq!(ended(None, Err(Absent::Unreachable)), None, "no phone was linked");
}

/// A verified holder controls this computer over the link only with a yes given here. Without one it hears
/// `not_allowed` and the computer asks the person; a browser also needs the organization's "Open sessions in a browser".
#[tokio::test]
async fn the_link_lets_in_only_a_device_allowed_here_and_a_browser_only_while_the_org_allows_browsers() {
    use nexus_link::message::{BROWSER, Bye};
    let wb = workbench();
    let host = Host::new(Arc::new(ThreadRun {
        wb: wb.clone(),
        performer: Arc::new(Agent::default()),
        local: "local-a".into(),
        sync_id: "thread-a".into(),
        computer: PathBuf::from("/nonexistent/computer.sqlite3"),
        machine: None,
        void: Default::default(),
        leasing: Default::default(),
    }));
    let me = identity();
    wb.store().set_control_enabled(&me, true).expect("on");
    let open = state();
    let asked = || {
        wb.store()
            .control_asks(&me, crate::now_ms())
            .expect("asks")
            .into_iter()
            .map(|ask| (ask.device_id, ask.client))
            .collect::<Vec<_>>()
    };

    // No grant: refused, and the computer asks about the browser.
    assert_eq!(
        host.admits(&open, "dev_web", Some(BROWSER)).await,
        Some(Bye::NotAllowed)
    );
    assert_eq!(asked(), [("dev_web".to_string(), Some(BROWSER.to_string()))]);
    // The person allows it here: it may control this computer.
    wb.store()
        .control_allow(&me, "dev_web", crate::now_ms())
        .expect("allowed");
    assert_eq!(host.admits(&open, "dev_web", Some(BROWSER)).await, None);
    assert!(asked().is_empty());
    // The organization keeps sessions out of browsers: refused, even when it stops saying it is one.
    let closed = State {
        backend: Arc::new(Account(identity(), false)),
        ..state()
    };
    assert_eq!(host.admits(&closed, "dev_web", Some(BROWSER)).await, Some(Bye::Policy));
    assert_eq!(host.admits(&closed, "dev_web", None).await, Some(Bye::Policy));
    // A phone with a grant is not a browser.
    wb.store()
        .control_allow(&me, "dev_phone", crate::now_ms())
        .expect("allowed");
    assert_eq!(host.admits(&closed, "dev_phone", None).await, None);
    // Removed here: refused again, and it does not ask.
    wb.store().control_revoke(&me, "dev_web").expect("removed");
    assert_eq!(
        host.admits(&open, "dev_web", Some(BROWSER)).await,
        Some(Bye::NotAllowed)
    );
    assert!(asked().is_empty());
}

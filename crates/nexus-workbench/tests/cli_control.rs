//! A CLI run's phone control: it reads only its own thread's commands, runs each once, and leases its thread only
//! while it can apply commands and Phone control is on.

use crate::support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_workbench::Result;
use nexus_workbench::cli_log::CliRun;
use nexus_workbench::event::{Agent, Decision, Via, WbEvent};
use nexus_workbench::session_sync::control::{Action, Command};
use nexus_workbench::session_sync::control_loop::{POLICY_GRACE, Performer, ThreadControl, set_cli_control};
use nexus_workbench::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, Policy, THREAD_GONE};
use nexus_workbench::store::Store;
use support::*;

/// One device inbox, shared by every run on this computer.
struct Inbox {
    identity: Identity,
    heads: Mutex<HashMap<String, u64>>,
    commands: Mutex<Vec<Command>>,
    claims: Mutex<Vec<String>>,
    leases: Mutex<Vec<(String, bool)>>,
    /// The threads whose last lease ended (`control_lease_end`): disabled, and lapsing within a moment.
    ends: Mutex<Vec<String>>,
    results: Mutex<HashMap<String, bool>>,
    reads: AtomicUsize,
    /// Each thread inbox read: the synced thread.
    thread_reads: Mutex<Vec<String>>,
    /// None: the policy read fails, as a Gateway timeout or 5xx does.
    policy: Mutex<Option<ContentPolicy>>,
    /// Each content policy read.
    policy_reads: AtomicUsize,
    /// Some: Gateway refuses every lease with this error.
    lease_error: Mutex<Option<&'static str>>,
    /// Each open live command stream's wake-up.
    streams: Mutex<Vec<Arc<tokio::sync::Notify>>>,
    /// Each attempt to open the live command stream.
    stream_opens: AtomicUsize,
    /// The live command stream cannot open, as on a Gateway without it.
    no_stream: AtomicBool,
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

impl Inbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            identity: Identity {
                scope: "gw|org".into(),
                user: "person-a".into(),
            },
            heads: Mutex::default(),
            commands: Mutex::default(),
            claims: Mutex::default(),
            leases: Mutex::default(),
            ends: Mutex::default(),
            results: Mutex::default(),
            reads: AtomicUsize::new(0),
            thread_reads: Mutex::default(),
            policy: Mutex::new(Some(ContentPolicy::UserOnly)),
            policy_reads: AtomicUsize::new(0),
            lease_error: Mutex::default(),
            streams: Mutex::default(),
            stream_opens: AtomicUsize::new(0),
            no_stream: AtomicBool::new(false),
        })
    }
    /// Announces a queued command on every open live stream, as Gateway does for this computer.
    fn announce(&self) {
        for wake in self.streams.lock().expect("streams").iter() {
            wake.notify_one();
        }
    }
    fn streams(&self) -> usize {
        self.streams.lock().expect("streams").len()
    }
    fn push(&self, thread: &str, action: Action) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.commands.lock().expect("commands").push(Command {
            id: id.clone(),
            thread_id: thread.into(),
            sender_device_id: "dev_phone".into(),
            expires_at: nexus_workbench::now_ms() + 60_000,
            sent_at: None,
            action,
        });
        id
    }
    fn result(&self, id: &str) -> Option<bool> {
        self.results.lock().expect("results").get(id).copied()
    }
    /// Reads of either inbox.
    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst) + self.thread_reads.lock().expect("thread reads").len()
    }
    fn last_lease(&self) -> Option<(String, bool)> {
        self.leases.lock().expect("leases").last().cloned()
    }
    fn ends(&self) -> Vec<String> {
        self.ends.lock().expect("ends").clone()
    }
}

impl Backend for Inbox {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn allow_local_cache(&self) -> bool {
        true
    }
    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        let policy = *self.policy.lock().expect("policy");
        self.policy_reads.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let content = policy.ok_or("settings unavailable")?;
            Ok(Policy { content })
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
        self.leases.lock().expect("leases").push((thread.into(), enabled));
        let error = *self.lease_error.lock().expect("lease error");
        Box::pin(async move { error.map_or(Ok(()), |error| Err(error.into())) })
    }
    fn control_lease_end<'a>(&'a self, thread: &'a str) -> BoxFuture<'a, Result<()>> {
        self.ends.lock().expect("ends").push(thread.into());
        let error = *self.lease_error.lock().expect("lease error");
        Box::pin(async move { error.map_or(Ok(()), |error| Err(error.into())) })
    }
    /// As Gateway lists the device inbox: the oldest 20.
    fn control_commands(&self) -> BoxFuture<'_, Result<Vec<Command>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut commands = self.commands.lock().expect("commands").clone();
        commands.truncate(20);
        Box::pin(async move { Ok(commands) })
    }
    /// As Gateway lists one thread's inbox: that thread's oldest 20.
    fn control_thread_commands(&self, thread: &str) -> BoxFuture<'_, Result<Vec<Command>>> {
        self.thread_reads.lock().expect("thread reads").push(thread.into());
        let mut commands = self.commands.lock().expect("commands").clone();
        commands.retain(|command| command.thread_id == thread);
        commands.truncate(20);
        Box::pin(async move { Ok(commands) })
    }
    // Deliberately lies on replay: the local receipt must still prevent a second run.
    fn control_claim(&self, _: &str, id: &str) -> BoxFuture<'_, Result<bool>> {
        self.claims.lock().expect("claims").push(id.into());
        Box::pin(async { Ok(true) })
    }
    fn control_finish(&self, _: &str, id: &str, completed: bool) -> BoxFuture<'_, Result<()>> {
        self.results.lock().expect("results").insert(id.into(), completed);
        Box::pin(async { Ok(()) })
    }
    fn control_watch(&self, wakes: nexus_workbench::session_sync::Wakes) -> BoxFuture<'_, Result<()>> {
        let wake = wakes.commands;
        self.stream_opens.fetch_add(1, Ordering::SeqCst);
        if self.no_stream.load(Ordering::SeqCst) {
            return Box::pin(async { Err("no live command stream".into()) });
        }
        self.streams.lock().expect("streams").push(wake);
        Box::pin(futures::future::pending())
    }
}

/// A stand-in agent: records what it ran.
#[derive(Default)]
struct Recorder {
    ready: AtomicBool,
    /// Its agent exited.
    ended: AtomicBool,
    ran: Mutex<Vec<(String, String)>>,
}

impl Recorder {
    fn ready() -> Self {
        let recorder = Recorder::default();
        recorder.ready.store(true, Ordering::SeqCst);
        recorder
    }
    fn ran(&self) -> Vec<(String, String)> {
        self.ran.lock().expect("ran").clone()
    }
}

impl Performer for Recorder {
    fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
    fn perform<'a>(&'a self, local: &'a str, _: Option<i64>, action: Action) -> BoxFuture<'a, Result<()>> {
        let what = match action {
            Action::Send { text } => text,
            Action::Stop => "stop".into(),
            Action::Model { model } => model,
            Action::Approve { request_id, .. } => request_id,
        };
        self.ran.lock().expect("ran").push((local.into(), what));
        Box::pin(async { Ok(()) })
    }
}

/// A stand-in agent whose action waits until the test releases it, as a send waits for a setup script.
#[derive(Default)]
struct Gate {
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl Performer for Gate {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, _: Action) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            self.started.notify_one();
            self.release.notified().await;
            Ok(())
        })
    }
}

/// A CLI conversation's thread, synced once: its local and synced ids.
async fn cli_thread(s: &Setup, backend: &Inbox, native: &str) -> (String, String) {
    let cwd = s.root.join("repo");
    let run = CliRun {
        agent: Agent::Codex,
        native_id: native,
        cwd: &cwd,
        model: None,
        via: Via::Nexus,
    };
    let thread = s.workbench.cli_thread(&run).expect("thread").expect("bound");
    let user = WbEvent::User {
        text: "Hello".into(),
        images: vec![],
        from: None,
        inbox_ids: vec![],
    };
    s.workbench
        .cli_append(&thread.id, &[(nexus_workbench::now_ms(), user)], 1)
        .expect("append");
    let before: Vec<String> = backend.heads.lock().expect("heads").keys().cloned().collect();
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = backend
        .heads
        .lock()
        .expect("heads")
        .keys()
        .find(|key| !before.contains(key))
        .expect("synced")
        .clone();
    (thread.id, sync)
}

fn phone_control(s: &Setup, backend: &Inbox, enabled: bool) {
    // Another handle on the same file, as `nexus devices control` opens it.
    let store = Store::open(&s.root.join("workbench.sqlite3")).expect("store");
    set_cli_control(&store, &backend.identity, enabled).expect("switch");
}

#[tokio::test]
async fn a_run_takes_only_its_own_thread_s_commands_and_runs_each_once() {
    let s = setup("cli-control-own", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local_a, sync_a) = cli_thread(&s, &backend, "conversation-a").await;
    let (local_b, sync_b) = cli_thread(&s, &backend, "conversation-b").await;
    phone_control(&s, &backend, true);
    let for_a = backend.push(&sync_a, Action::Send { text: "to a".into() });
    let for_b = backend.push(&sync_b, Action::Send { text: "to b".into() });
    let (agent_a, agent_b) = (Recorder::ready(), Recorder::ready());
    let (run_a, run_b) = (ThreadControl::new(&local_a), ThreadControl::new(&local_b));

    s.workbench.control_thread_once(&run_a, &agent_a).await;
    assert_eq!(agent_a.ran(), [(local_a.clone(), "to a".to_string())]);
    assert_eq!(
        *backend.claims.lock().expect("claims"),
        std::slice::from_ref(&for_a),
        "the other run's command is never claimed"
    );
    assert_eq!(backend.result(&for_a), Some(true));
    assert_eq!(backend.result(&for_b), None);

    s.workbench.control_thread_once(&run_b, &agent_b).await;
    assert_eq!(agent_b.ran(), [(local_b.clone(), "to b".to_string())]);
    assert_eq!(backend.result(&for_b), Some(true));

    // Gateway replays both: the receipts keep each from running twice.
    s.workbench.control_thread_once(&run_a, &agent_a).await;
    s.workbench.control_thread_once(&run_b, &agent_b).await;
    assert_eq!(agent_a.ran().len(), 1);
    assert_eq!(agent_b.ran().len(), 1);

    // A command no runner runs is rejected, and the agent never sees it.
    let expired = backend.push(
        &sync_a,
        Action::Approve {
            request_id: "item#0".into(),
            decision: Decision::Expired,
            message: None,
            answers: None,
        },
    );
    s.workbench.control_thread_once(&run_a, &agent_a).await;
    assert_eq!(backend.result(&expired), Some(false));
    assert_eq!(agent_a.ran().len(), 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Another run's 20 commands fill the one page Gateway lists of the device inbox. This run reads its own thread's
/// inbox, so its command still runs.
#[tokio::test]
async fn another_run_s_commands_cannot_fill_this_run_s_read() {
    let s = setup("cli-control-thread-inbox", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local_a, sync_a) = cli_thread(&s, &backend, "conversation-a").await;
    let (_, sync_b) = cli_thread(&s, &backend, "conversation-b").await;
    phone_control(&s, &backend, true);
    for n in 0..20 {
        backend.push(
            &sync_b,
            Action::Send {
                text: format!("to b {n}"),
            },
        );
    }
    let for_a = backend.push(&sync_a, Action::Send { text: "to a".into() });
    let agent = Recorder::ready();
    let run = ThreadControl::new(&local_a);

    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(agent.ran(), [(local_a, "to a".to_string())]);
    assert_eq!(backend.result(&for_a), Some(true));
    assert_eq!(*backend.claims.lock().expect("claims"), [for_a]);
    assert_eq!(*backend.thread_reads.lock().expect("thread reads"), [sync_a]);
    assert_eq!(backend.reads.load(Ordering::SeqCst), 0, "the device inbox is not read");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn the_lease_is_on_only_while_the_run_can_act_and_phone_control_is_on() {
    let s = setup("cli-control-lease", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    let agent = Recorder::default();
    let run = ThreadControl::new(&local);
    let command = backend.push(&sync, Action::Stop);

    // On, but the agent cannot act yet (`nexus codex` with no app-server, or `nexus claude`).
    phone_control(&s, &backend, true);
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), false)));
    assert!(!run.enabled());
    assert_eq!(backend.reads(), 0, "no command is read");

    // The agent can act, but Phone control is off: off by default, so a person turns it on.
    agent.ready.store(true, Ordering::SeqCst);
    phone_control(&s, &backend, false);
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.reads(), 0);
    assert_eq!(backend.last_lease(), Some((sync.clone(), false)));

    phone_control(&s, &backend, true);
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    assert!(run.enabled());
    assert_eq!(backend.result(&command), Some(true));
    let leases = backend.leases.lock().expect("leases").len();
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(
        backend.leases.lock().expect("leases").len(),
        leases,
        "an unchanged lease is renewed every 15 seconds, not every pass"
    );

    // The terminal closes: its thread's last lease ends within a moment, so it reads offline, not "Remote control
    // off". Nothing follows it.
    let leases = backend.leases.lock().expect("leases").len();
    s.workbench.control_thread_end(&run).await;
    assert_eq!(backend.ends(), std::slice::from_ref(&sync));
    assert!(!run.enabled() && run.ended());
    s.workbench.control_thread_end(&run).await;
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.ends(), [sync]);
    assert_eq!(backend.leases.lock().expect("leases").len(), leases);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The agent exits before the run finishes (it posts the session's end, then drains the log). Meanwhile the lease pass
/// ends the lease at once: a disabled lease would read as "Remote control off" on the phone.
#[tokio::test]
async fn an_agent_that_exited_ends_its_lease_at_the_next_pass() {
    let s = setup("cli-control-exited", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Recorder::ready();
    let run = ThreadControl::new(&local);
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    let leases = backend.leases.lock().expect("leases").len();

    agent.ready.store(false, Ordering::SeqCst);
    agent.ended.store(true, Ordering::SeqCst);
    let command = backend.push(&sync, Action::Send { text: "late".into() });
    let reads = backend.reads.load(Ordering::SeqCst);
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.ends(), std::slice::from_ref(&sync));
    assert_eq!(
        backend.leases.lock().expect("leases").len(),
        leases,
        "no disabled lease that lasts"
    );
    assert_eq!(backend.reads.load(Ordering::SeqCst), reads, "no command is read");
    assert_eq!(backend.result(&command), None);
    assert!(agent.ran().is_empty());

    // Later passes, and the run's own end, publish nothing more.
    s.workbench.control_thread_once(&run, &agent).await;
    s.workbench.control_thread_end(&run).await;
    assert_eq!(backend.ends(), [sync]);
    assert_eq!(backend.leases.lock().expect("leases").len(), leases);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A brief failure to read the content policy leaves the lease on. A lasting one, or a policy that keeps content on
/// this computer, turns it off.
#[tokio::test]
async fn a_brief_policy_read_failure_keeps_the_lease_on() {
    let s = setup("cli-control-policy", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Recorder::ready();
    let run = ThreadControl::new(&local);
    let set_policy = |policy| *backend.policy.lock().expect("policy") = policy;
    let leases = || backend.leases.lock().expect("leases").len();
    tokio::time::pause();
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));

    // The settings read fails, and the lease is due again 15 seconds later: it is renewed on.
    set_policy(None);
    tokio::time::advance(Duration::from_secs(15)).await;
    let before = leases();
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(leases(), before + 1, "the due lease is published");
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    assert!(run.enabled());

    // The failure outlasts the grace: off, as an unreadable policy must be.
    tokio::time::advance(POLICY_GRACE).await;
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), false)));

    // Read again: on. Then a policy that keeps content on this computer: off at once.
    set_policy(Some(ContentPolicy::UserOnly));
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    // The runs on this computer share one policy read per pass (2 seconds): the change applies at the next pass.
    set_policy(Some(ContentPolicy::NeverLeaves));
    tokio::time::advance(Duration::from_secs(2)).await;
    s.workbench.control_thread_once(&run, &agent).await;
    assert_eq!(backend.last_lease(), Some((sync, false)));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The runs on one computer share one content policy read per pass, instead of one read each.
#[tokio::test]
async fn runs_share_one_policy_read_per_pass() {
    let s = setup("cli-control-policy-shared", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local_a, _) = cli_thread(&s, &backend, "conversation-a").await;
    let (local_b, _) = cli_thread(&s, &backend, "conversation-b").await;
    let agent = Recorder::ready();
    let (run_a, run_b) = (ThreadControl::new(&local_a), ThreadControl::new(&local_b));
    phone_control(&s, &backend, true);
    tokio::time::pause();
    // Uploading the threads read the policy too.
    let start = backend.policy_reads.load(Ordering::SeqCst);
    let reads = || backend.policy_reads.load(Ordering::SeqCst) - start;
    tokio::time::advance(Duration::from_secs(2)).await;

    s.workbench.control_thread_lease_once(&run_a, &agent).await;
    s.workbench.control_thread_lease_once(&run_b, &agent).await;
    assert!(run_a.enabled() && run_b.enabled());
    assert_eq!(reads(), 1);

    tokio::time::advance(Duration::from_secs(2)).await;
    s.workbench.control_thread_lease_once(&run_a, &agent).await;
    s.workbench.control_thread_lease_once(&run_b, &agent).await;
    assert_eq!(reads(), 2, "read again at the next pass");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A refused lease is not sent again every pass: the wait doubles with each refusal in a row, up to 32 seconds, and a
/// lease Gateway takes resets it.
#[tokio::test]
async fn a_refused_lease_waits_longer_before_each_retry() {
    let s = setup("cli-control-lease-retry", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, _) = cli_thread(&s, &backend, "conversation").await;
    let agent = Recorder::ready();
    let run = ThreadControl::new(&local);
    phone_control(&s, &backend, true);
    let leases = || backend.leases.lock().expect("leases").len();
    tokio::time::pause();

    *backend.lease_error.lock().expect("lease error") =
        Some("session sync: Gateway refused the call (429 rate_limited)");
    s.workbench.control_thread_lease_once(&run, &agent).await;
    assert_eq!(leases(), 1);
    assert!(!run.enabled());
    // Each wait: 2, 4, 8, 16, 32, then 32 seconds again. A pass just before the wait ends sends nothing.
    for wait in [2, 4, 8, 16, 32, 32] {
        let before = leases();
        tokio::time::advance(Duration::from_secs(wait) - Duration::from_millis(100)).await;
        s.workbench.control_thread_lease_once(&run, &agent).await;
        assert_eq!(leases(), before, "still waiting after {wait}s");
        tokio::time::advance(Duration::from_millis(100)).await;
        s.workbench.control_thread_lease_once(&run, &agent).await;
        assert_eq!(leases(), before + 1, "sent again after {wait}s");
    }

    *backend.lease_error.lock().expect("lease error") = None;
    tokio::time::advance(Duration::from_secs(32)).await;
    s.workbench.control_thread_lease_once(&run, &agent).await;
    assert!(run.enabled());
    // Taken: the next refusal waits 2 seconds again.
    *backend.lease_error.lock().expect("lease error") = Some("session sync: Gateway refused the call (503)");
    tokio::time::advance(Duration::from_secs(15)).await;
    s.workbench.control_thread_lease_once(&run, &agent).await;
    let before = leases();
    tokio::time::advance(Duration::from_secs(2)).await;
    s.workbench.control_thread_lease_once(&run, &agent).await;
    assert_eq!(leases(), before + 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A thread Gateway no longer has (410 `thread_deleted`) ends the run's phone control: its lease is never sent again.
#[tokio::test]
async fn a_thread_gateway_deleted_ends_its_lease_for_good() {
    let s = setup("cli-control-thread-gone", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, _) = cli_thread(&s, &backend, "conversation").await;
    let agent = Recorder::ready();
    let run = ThreadControl::new(&local);
    phone_control(&s, &backend, true);
    tokio::time::pause();

    *backend.lease_error.lock().expect("lease error") = Some(THREAD_GONE);
    s.workbench.control_thread_lease_once(&run, &agent).await;
    assert!(run.ended() && !run.enabled());
    let leases = backend.leases.lock().expect("leases").len();
    for _ in 0..5 {
        tokio::time::advance(Duration::from_secs(60)).await;
        s.workbench.control_thread_once(&run, &agent).await;
    }
    assert_eq!(backend.leases.lock().expect("leases").len(), leases, "no lease follows");
    assert!(backend.ends().is_empty(), "nor a last lease");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A phone command can run for minutes. Meanwhile the run's lease is renewed, so the phone still sees the terminal
/// online.
#[tokio::test]
async fn the_lease_is_renewed_while_a_phone_command_runs() {
    let s = setup("cli-control-long", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let send = backend.push(
        &sync,
        Action::Send {
            text: "from the phone".into(),
        },
    );
    let agent = Arc::new(Gate::default());
    let run = Arc::new(ThreadControl::new(&local));
    let leases = || backend.leases.lock().expect("leases").len();
    tokio::time::pause();
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    agent.started.notified().await;
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    let before = leases();

    // Paused time runs on while the command waits, past the 15 seconds after which the lease is due again.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(leases(), before + 1, "the lease is renewed while the command runs");
    assert_eq!(backend.last_lease(), Some((sync.clone(), true)));
    assert_eq!(backend.result(&send), None, "the command still runs");

    agent.release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), async {
        while backend.result(&send).is_none() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the command ends once released");
    assert_eq!(backend.result(&send), Some(true));
    worker.abort();
    let _ = worker.await;
    s.workbench.control_thread_end(&run).await;
    assert_eq!(backend.ends(), [sync]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_live_event_is_logged_and_keeps_the_transcript_s_mark() {
    let s = setup("cli-control-live", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, _) = cli_thread(&s, &backend, "conversation").await;
    let notice = WbEvent::notice("Your phone sent a message.");
    s.workbench
        .cli_events(&local, &[(nexus_workbench::now_ms(), notice)])
        .expect("live event");
    let events = s.workbench.events(&local, 0).expect("events");
    assert!(
        matches!(&events.last().expect("one").event, WbEvent::Notice { text, .. } if text.starts_with("Your phone"))
    );
    let cwd = s.root.join("repo");
    let again = s
        .workbench
        .cli_thread(&CliRun {
            agent: Agent::Codex,
            native_id: "conversation",
            cwd: &cwd,
            model: None,
            via: Via::Nexus,
        })
        .expect("thread")
        .expect("bound");
    assert_eq!(again.read_to, 1, "the transcript is read from where it was");
    assert!(s.workbench.cli_events("t_gone", &[]).is_err());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_slow_phone_command_does_not_hold_up_its_thread_s_uploads() {
    let s = setup("cli-control-slow", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let before = backend.heads.lock().expect("heads").get(&sync).copied();
    let command = backend.push(&sync, Action::Send { text: "slow".into() });
    let agent = Gate::default();
    let run = ThreadControl::new(&local);

    let control = s.workbench.control_thread_once(&run, &agent);
    let upload = async {
        agent.started.notified().await;
        // The phone's send is still waiting. The thread's next event uploads anyway.
        let user = WbEvent::User {
            text: "typed here".into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        };
        s.workbench
            .cli_append(&local, &[(nexus_workbench::now_ms(), user)], 2)
            .expect("append");
        let pass = tokio::time::timeout(std::time::Duration::from_secs(5), s.workbench.sync_sessions_once()).await;
        agent.release.notify_one();
        pass
    };
    let ((), pass) = tokio::join!(control, upload);
    let report = pass.expect("the upload pass waited for the phone's command");
    assert!(report.failures.is_empty());
    let head = |sync: &str| backend.heads.lock().expect("heads").get(sync).copied();
    assert!(head(&sync) > before, "the new event was uploaded");
    assert_eq!(backend.result(&command), Some(true));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The poll's period: a command that runs sooner was woken by the live stream.
const PASS: Duration = Duration::from_secs(2);

/// Waits on the paused clock, a millisecond at a time, until `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("{what}");
}

/// A command the live stream announces runs at once, well before the run's next 2 s pass.
#[tokio::test(start_paused = true)]
async fn a_command_the_stream_announces_runs_before_the_next_pass() {
    let s = setup("cli-control-stream", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Arc::new(Recorder::ready());
    let run = Arc::new(ThreadControl::new(&local));
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    until("the run follows the live stream", || backend.streams() == 1).await;
    tokio::time::sleep(Duration::from_millis(10)).await;

    let started = tokio::time::Instant::now();
    let send = backend.push(&sync, Action::Send { text: "now".into() });
    backend.announce();
    until("the announced command runs", || backend.result(&send).is_some()).await;
    assert!(started.elapsed() < PASS / 4, "{:?}", started.elapsed());
    assert_eq!(agent.ran(), [(local, "now".to_string())]);
    assert_eq!(backend.streams(), 1, "one stream for the run");
    worker.abort();
    let _ = worker.await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// While the live stream is open, an idle run reads its inbox about every 15 seconds (the next 2 s tick after it)
/// instead of every 2: the stream wakes the pass for each command. A command the stream announces still runs at once,
/// and one it missed waits at most 16 s.
#[tokio::test(start_paused = true)]
async fn an_open_stream_slows_the_idle_inbox_poll() {
    let s = setup("cli-control-stream-backstop", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Arc::new(Recorder::ready());
    let run = Arc::new(ThreadControl::new(&local));
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    until("the run follows the live stream", || backend.streams() == 1).await;
    let reads = || backend.thread_reads.lock().expect("thread reads").len();
    // The stream settles (5 s), then a minute of idle passes.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let before = reads();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let idle = reads() - before;
    assert!((3..=4).contains(&idle), "{idle} inbox reads in a minute");

    let started = tokio::time::Instant::now();
    let announced = backend.push(&sync, Action::Send { text: "now".into() });
    backend.announce();
    until("the announced command runs", || backend.result(&announced).is_some()).await;
    assert!(started.elapsed() < PASS / 4, "{:?}", started.elapsed());

    let missed = backend.push(&sync, Action::Send { text: "missed".into() });
    tokio::time::sleep(Duration::from_secs(16)).await;
    assert!(
        backend.result(&missed).is_some(),
        "the backstop takes a command the stream missed"
    );
    worker.abort();
    let _ = worker.await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Without the live stream, an idle run keeps reading its inbox every 2 seconds.
#[tokio::test(start_paused = true)]
async fn without_the_stream_the_idle_poll_stays_at_two_seconds() {
    let s = setup("cli-control-no-stream-poll", bounded());
    let backend = Inbox::new();
    backend.no_stream.store(true, Ordering::SeqCst);
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, _) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Arc::new(Recorder::ready());
    let run = Arc::new(ThreadControl::new(&local));
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    until("the run tries the live stream", || {
        backend.stream_opens.load(Ordering::SeqCst) > 0
    })
    .await;
    let reads = || backend.thread_reads.lock().expect("thread reads").len();
    tokio::time::sleep(Duration::from_secs(6)).await;
    let before = reads();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let idle = reads() - before;
    assert!((29..=31).contains(&idle), "{idle} inbox reads in a minute");
    worker.abort();
    let _ = worker.await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A run whose agent cannot act reads no commands, so it opens no live stream either.
#[tokio::test(start_paused = true)]
async fn a_read_only_run_opens_no_stream() {
    let s = setup("cli-control-stream-read-only", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, _) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Arc::new(Recorder::default());
    let run = Arc::new(ThreadControl::new(&local));
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    tokio::time::sleep(PASS * 3).await;
    assert_eq!(backend.stream_opens.load(Ordering::SeqCst), 0);
    agent.ready.store(true, Ordering::SeqCst);
    until("the stream opens once the agent can act", || backend.streams() == 1).await;
    worker.abort();
    let _ = worker.await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Without the live stream, the 2 s pass still takes the command.
#[tokio::test(start_paused = true)]
async fn without_the_stream_the_pass_still_takes_a_command() {
    let s = setup("cli-control-no-stream", bounded());
    let backend = Inbox::new();
    backend.no_stream.store(true, Ordering::SeqCst);
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    phone_control(&s, &backend, true);
    let agent = Arc::new(Recorder::ready());
    let run = Arc::new(ThreadControl::new(&local));
    let worker = tokio::spawn({
        let (workbench, agent, run) = (s.workbench.clone(), agent.clone(), run.clone());
        async move { workbench.run_thread_control(&run, agent.as_ref()).await }
    });
    until("the run tries the live stream", || {
        backend.stream_opens.load(Ordering::SeqCst) > 0
    })
    .await;
    let started = tokio::time::Instant::now();
    let send = backend.push(&sync, Action::Send { text: "later".into() });
    until("the pass takes the command", || backend.result(&send).is_some()).await;
    assert!(started.elapsed() <= PASS, "{:?}", started.elapsed());
    assert_eq!(agent.ran(), [(local, "later".to_string())]);
    worker.abort();
    let _ = worker.await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Two runs on one computer both wake on a command for this computer. Each still takes only its own thread's.
#[tokio::test(start_paused = true)]
async fn two_runs_woken_by_the_stream_take_only_their_own_commands() {
    let s = setup("cli-control-stream-two", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local_a, sync_a) = cli_thread(&s, &backend, "conversation-a").await;
    let (local_b, sync_b) = cli_thread(&s, &backend, "conversation-b").await;
    phone_control(&s, &backend, true);
    let (agent_a, agent_b) = (Arc::new(Recorder::ready()), Arc::new(Recorder::ready()));
    let spawn = |local: &str, agent: Arc<Recorder>| {
        let (workbench, run) = (s.workbench.clone(), ThreadControl::new(local));
        tokio::spawn(async move { workbench.run_thread_control(&run, agent.as_ref()).await })
    };
    let (run_a, run_b) = (spawn(&local_a, agent_a.clone()), spawn(&local_b, agent_b.clone()));
    until("both runs follow the live stream", || backend.streams() == 2).await;
    tokio::time::sleep(Duration::from_millis(10)).await;

    let for_a = backend.push(&sync_a, Action::Send { text: "to a".into() });
    backend.announce();
    until("a's command runs", || backend.result(&for_a).is_some()).await;
    let for_b = backend.push(&sync_b, Action::Send { text: "to b".into() });
    backend.announce();
    until("b's command runs", || backend.result(&for_b).is_some()).await;
    tokio::time::sleep(PASS * 2).await;

    assert_eq!(agent_a.ran(), [(local_a, "to a".to_string())]);
    assert_eq!(agent_b.ran(), [(local_b, "to b".to_string())]);
    assert_eq!(backend.reads.load(Ordering::SeqCst), 0, "the device inbox is not read");
    for run in [run_a, run_b] {
        run.abort();
        let _ = run.await;
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// An event the run logs uploads at once, before the upload loop's next 250 ms tick.
#[tokio::test(start_paused = true)]
async fn a_logged_event_uploads_before_the_next_tick() {
    let s = setup("cli-control-upload-wake", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let (local, sync) = cli_thread(&s, &backend, "conversation").await;
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn({
        let workbench = s.workbench.clone();
        async move { workbench.run_session_uploads(stopped).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let head = || backend.heads.lock().expect("heads").get(&sync).copied();
    let before = head();
    let started = tokio::time::Instant::now();
    let notice = WbEvent::notice("Your phone sent a message.");
    s.workbench
        .cli_events(&local, &[(nexus_workbench::now_ms(), notice)])
        .expect("live event");
    until("the event uploads", || head() != before).await;
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
    stop.send(true).expect("stop");
    worker.await.expect("worker");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_thread_gateway_does_not_have_yet_gets_no_lease() {
    let s = setup("cli-control-unconfirmed", bounded());
    let backend = Inbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    phone_control(&s, &backend, true);
    let cwd = s.root.join("repo");
    let thread = s
        .workbench
        .cli_thread(&CliRun {
            agent: Agent::Codex,
            native_id: "new",
            cwd: &cwd,
            model: None,
            via: Via::Nexus,
        })
        .expect("thread")
        .expect("bound");
    let run = ThreadControl::new(&thread.id);
    s.workbench.control_thread_once(&run, &Recorder::ready()).await;
    assert!(backend.leases.lock().expect("leases").is_empty());
    s.workbench.control_thread_end(&run).await;
    assert!(backend.leases.lock().expect("leases").is_empty());
    assert!(backend.ends().is_empty());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

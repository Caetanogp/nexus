//! Delivery to a real workbench and stand-in agent. Transport authenticity is tested by gateway/control.rs.

use crate::support;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_workbench::event::{Decision, TurnStatus, WbEvent};
use nexus_workbench::session_sync::control::{Action, Command, Inbox, Refusal, Refused};
use nexus_workbench::session_sync::{Backend, Batch, ContentKey, ContentPolicy, Identity, Policy, THREAD_GONE};
use nexus_workbench::store::Store;
use nexus_workbench::{Config, NewThread, NewWorktree, Result, Workbench};
use support::*;

const DAY: i64 = 24 * 60 * 60 * 1000;

struct Mailbox {
    identity: Identity,
    heads: Mutex<HashMap<String, u64>>,
    commands: Mutex<Vec<Command>>,
    results: Mutex<HashMap<String, bool>>,
    /// Each published lease: the synced thread, and whether it said enabled.
    leases: Mutex<Vec<(String, bool)>>,
    /// Synced threads deleted on another device: Gateway answers their leases 410.
    gone: Mutex<HashSet<String>>,
    /// Gateway refuses every inbox read, as it does for a device it does not trust.
    refuse_reads: AtomicBool,
    reads: AtomicUsize,
    delay: Duration,
    entered: tokio::sync::Notify,
    /// The next claim lands but its answer is lost. Gateway then no longer lists the command.
    lose_claim: AtomicBool,
    claims: AtomicUsize,
    /// Commands addressed here that the backend refused to open.
    refused: Mutex<Vec<Refused>>,
    /// Gateway's clock minus this computer's.
    offset: AtomicI64,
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

impl Mailbox {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            identity: Identity {
                scope: "gw|org".into(),
                user: "person-a".into(),
            },
            heads: Mutex::default(),
            commands: Mutex::default(),
            results: Mutex::default(),
            leases: Mutex::default(),
            gone: Mutex::default(),
            refuse_reads: AtomicBool::new(false),
            reads: AtomicUsize::new(0),
            delay: Duration::ZERO,
            entered: tokio::sync::Notify::new(),
            lose_claim: AtomicBool::new(false),
            claims: AtomicUsize::new(0),
            refused: Mutex::default(),
            offset: AtomicI64::new(0),
        })
    }
    /// A command the backend refused: `verified` when the person's own device signed it.
    fn refuse(&self, thread: &str, reason: Refusal, verified: bool) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.refused.lock().expect("refused").push(Refused {
            id: id.clone(),
            thread_id: thread.into(),
            expires_at: nexus_workbench::now_ms() + 60_000,
            reason,
            verified,
        });
        id
    }
    fn push(&self, thread: &str, action: Action) -> String {
        self.push_sent(thread, action, None)
    }
    /// A command that waited for this computer: `sent_at` by the phone's clock, alive for a day from then.
    fn push_sent(&self, thread: &str, action: Action, sent_at: Option<i64>) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let expires_at = sent_at.map_or(nexus_workbench::now_ms() + 60_000, |sent| sent + DAY);
        self.commands.lock().expect("commands").push(Command {
            id: id.clone(),
            thread_id: thread.into(),
            sender_device_id: "dev_phone".into(),
            expires_at,
            sent_at,
            action,
        });
        id
    }
}

impl Backend for Mailbox {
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
        self.leases.lock().expect("leases").push((thread.into(), enabled));
        let gone = self.gone.lock().expect("gone").contains(thread);
        Box::pin(async move { if gone { Err(THREAD_GONE.into()) } else { Ok(()) } })
    }
    fn control_commands(&self) -> BoxFuture<'_, Result<Vec<Command>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let commands = self.commands.lock().expect("commands").clone();
        Box::pin(async move {
            self.entered.notify_one();
            tokio::time::sleep(self.delay).await;
            Ok(commands)
        })
    }
    fn control_inbox(&self) -> BoxFuture<'_, Result<Inbox>> {
        Box::pin(async move {
            if self.refuse_reads.load(Ordering::SeqCst) {
                self.reads.fetch_add(1, Ordering::SeqCst);
                return Err("session sync: Gateway refused the call (409 device_not_trusted)".into());
            }
            let commands = self.control_commands().await?;
            let refused = self.refused.lock().expect("refused").clone();
            Ok(Inbox { commands, refused })
        })
    }
    fn control_now(&self) -> i64 {
        nexus_workbench::now_ms() + self.offset.load(Ordering::SeqCst)
    }
    // Deliberately lies on replay: the local receipt must still prevent duplicate side effects.
    // With `lose_claim`, Gateway claims it for this computer and stops listing it, but the answer never arrives.
    // A repeat claim then answers as held, which `claim_control` reads as claimed.
    fn control_claim(&self, _: &str, id: &str) -> BoxFuture<'_, Result<bool>> {
        self.claims.fetch_add(1, Ordering::SeqCst);
        let lost = self.lose_claim.swap(false, Ordering::SeqCst);
        if lost {
            self.commands
                .lock()
                .expect("commands")
                .retain(|command| command.id != id);
        }
        Box::pin(async move {
            if lost {
                return Err("the claim's answer was lost".into());
            }
            Ok(true)
        })
    }
    fn control_finish(&self, _: &str, id: &str, completed: bool) -> BoxFuture<'_, Result<()>> {
        self.results.lock().expect("results").insert(id.into(), completed);
        Box::pin(async { Ok(()) })
    }
    fn controllers(&self) -> Vec<String> {
        vec!["dev_phone".into()]
    }
    fn device_name(&self, device_id: &str) -> Option<String> {
        (device_id == "dev_phone").then(|| "Test iPhone".into())
    }
}

#[tokio::test]
async fn slow_phone_transport_cannot_starve_session_uploads() {
    let s = mailbox_setup("phone-control-slow");
    let mut backend = Mailbox::new();
    Arc::get_mut(&mut backend).expect("only owner").delay = Duration::from_secs(3);
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    s.workbench.set_code_control(true).expect("enable");
    let (stop, watch) = tokio::sync::watch::channel(false);
    let workbench = s.workbench.clone();
    let worker = tokio::spawn(async move { workbench.run_session_sync(watch).await });
    backend.entered.notified().await;
    let before = backend
        .heads
        .lock()
        .expect("heads")
        .values()
        .copied()
        .max()
        .unwrap_or(0);
    s.workbench
        .send(&thread.id, "A new prompt during a delayed phone read")
        .await
        .expect("send");
    wait_for(&s.workbench, &thread.id, |events| turn_ends(events).len() == 2).await;
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if backend.heads.lock().expect("heads").values().any(|seq| *seq > before) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("uploads progress during the 3 second control read");
    stop.send(true).expect("stop worker");
    worker.await.expect("worker ends");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A phone Send waits for the worktree's setup script, which can take minutes. Meanwhile the lease is renewed, so
/// the phone still sees this computer online.
#[tokio::test]
async fn the_lease_is_renewed_while_a_phone_command_runs() {
    let s = mailbox_setup("phone-control-lease");
    let backend = Mailbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let release = s.root.join("release-setup");
    let script = format!("while [ ! -e '{}' ]; do sleep 0.05; done", release.display());
    s.workbench
        .set_project_setup(&s.project, Some(&script))
        .expect("setup script");
    let thread = s
        .workbench
        .create_thread(NewThread {
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "Hello")
        })
        .await
        .expect("create");
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let sync = backend
        .heads
        .lock()
        .expect("heads")
        .keys()
        .next()
        .expect("synced")
        .clone();
    s.workbench.set_code_control(true).expect("enable");
    let send = backend.push(
        &sync,
        Action::Send {
            text: "from the phone".into(),
        },
    );
    let (stop, watch) = tokio::sync::watch::channel(false);
    let workbench = s.workbench.clone();
    let worker = tokio::spawn(async move { workbench.run_session_sync(watch).await });
    // The command runs: its message is logged, and it waits for the setup script.
    wait_for(&s.workbench, &thread.id, |events| {
        users(events).iter().any(|(text, _)| text == "from the phone")
    })
    .await;
    let leases = || backend.leases.lock().expect("leases").clone();
    assert!(leases().contains(&(sync.clone(), true)), "{:?}", leases());
    let before = leases().len();
    // Stands for the 15 seconds after which a lease is due again.
    rusqlite::Connection::open(s.root.join("workbench.sqlite3"))
        .expect("fixture connection")
        .execute("update code_control_settings set heartbeat=0", [])
        .expect("rewind the heartbeat");
    tokio::time::timeout(Duration::from_secs(6), async {
        while leases().len() == before {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the lease is renewed while the command runs");
    assert_eq!(leases().last(), Some(&(sync.clone(), true)));
    assert_eq!(result(&backend, &send), None, "the command still runs");
    std::fs::write(&release, "").expect("end the setup");
    tokio::time::timeout(Duration::from_secs(10), async {
        while result(&backend, &send).is_none() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the command ends after the setup");
    assert_eq!(result(&backend, &send), Some(true));
    stop.send(true).expect("stop worker");
    worker.await.expect("worker ends");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A thread deleted on another device answers each lease with 410. The pass sends that thread one lease and no more,
/// whatever Remote control does after, and keeps leasing the person's other threads.
#[tokio::test]
async fn a_thread_deleted_elsewhere_gets_one_lease_and_no_more() {
    let s = mailbox_setup("phone-control-gone");
    let backend = Mailbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    root(&s, new_root(&s.project, "Deleted on the phone")).await;
    root(&s, new_root(&s.project, "Still here")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    let synced: Vec<String> = backend.heads.lock().expect("heads").keys().cloned().collect();
    let [gone, kept] = synced.as_slice() else {
        panic!("two synced threads: {synced:?}");
    };
    backend.gone.lock().expect("gone").insert(gone.clone());
    let leases_of = |thread: &str| {
        backend
            .leases
            .lock()
            .expect("leases")
            .iter()
            .filter(|(leased, _)| leased == thread)
            .count()
    };
    s.workbench.set_code_control(true).expect("enable");
    for _ in 0..10 {
        s.workbench.control_sessions_once().await;
    }
    // Turning Remote control off and on makes every lease due again: not the deleted thread's.
    s.workbench.set_code_control(false).expect("disable");
    s.workbench.set_code_control(true).expect("enable again");
    for _ in 0..10 {
        s.workbench.control_sessions_once().await;
    }
    assert_eq!(leases_of(gone), 1, "a 410 ends the thread's leases");
    assert!(
        leases_of(kept) >= 2,
        "the other thread is still leased: {}",
        leases_of(kept)
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A device Gateway does not trust has every inbox read refused. The pass waits longer after each refusal instead of
/// asking again every two seconds, and reads at once after a read that answered.
#[tokio::test]
async fn a_refused_inbox_read_waits_before_the_next() {
    let s = mailbox_setup("phone-control-refused-read");
    let backend = Mailbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    root(&s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable");
    backend.refuse_reads.store(true, Ordering::SeqCst);
    for _ in 0..10 {
        s.workbench.control_sessions_once().await;
    }
    assert_eq!(backend.reads.load(Ordering::SeqCst), 1, "one refusal, then a wait");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn paired_device_actions_reach_an_idle_agent_approvals_and_stop_once_even_after_reopen() {
    let s = mailbox_setup("phone-control");
    let backend = Mailbox::new();
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(&s, new_root(&s.project, "Hello")).await;
    let report = s.workbench.sync_sessions_once().await;
    assert!(report.failures.is_empty());
    let sync = backend
        .heads
        .lock()
        .expect("heads")
        .keys()
        .next()
        .expect("synced thread")
        .clone();
    let send = backend.push(&sync, Action::Send { text: "tool".into() });
    s.workbench.control_sessions_once().await;
    assert_eq!(backend.reads.load(Ordering::SeqCst), 0, "off by default");
    assert!(!s.workbench.code_control().expect("settings").enabled);
    s.workbench.set_code_control(true).expect("enable locally");
    s.workbench.control_sessions_once().await;
    let request = approval(&s.workbench, &thread.id).await;
    let approve = backend.push(
        &sync,
        Action::Approve {
            request_id: request.clone(),
            decision: Decision::Allow,
            message: None,
            answers: None,
        },
    );
    s.workbench.control_sessions_once().await;
    let events = wait_for(&s.workbench, &thread.id, |events| turn_ends(events).len() == 2).await;
    assert!(events.iter().any(|event|matches!(&event.event,WbEvent::ApprovalResolved{request_id,decision:Decision::Allow,..} if request_id==&request)));
    let slow = backend.push(&sync, Action::Send { text: "slow".into() });
    s.workbench.control_sessions_once().await;
    wait_for(&s.workbench, &thread.id, |events| {
        events
            .iter()
            .filter(|event| matches!(event.event, WbEvent::TurnStart { .. }))
            .count()
            == 3
    })
    .await;
    let stop = backend.push(&sync, Action::Stop);
    s.workbench.control_sessions_once().await;
    let events = wait_for(&s.workbench, &thread.id, |events| turn_ends(events).len() == 3).await;
    assert_eq!(
        users(&events).into_iter().map(|(text, _)| text).collect::<Vec<_>>(),
        ["Hello", "tool", "slow"]
    );
    assert_eq!(turn_ends(&events).last(), Some(&TurnStatus::Interrupted));
    // As gateway_e2e/control.rs reads it: the interrupted turn's end is the log's last event.
    assert!(matches!(
        events.last().map(|event| &event.event),
        Some(WbEvent::TurnEnd {
            status: TurnStatus::Interrupted,
            ..
        })
    ));
    assert!(
        s.workbench.is_live(&thread.id),
        "the phone's Stop is the desktop's: the turn ends and the agent keeps the conversation"
    );
    assert_eq!(
        notices(&events),
        [
            "Your phone sent a message.",
            "Your phone allowed Bash.",
            "Your phone sent a message.",
            "Your phone stopped the turn."
        ]
    );
    assert_eq!(backend.results.lock().expect("results").len(), 4);
    for id in [send, approve, slow, stop] {
        assert_eq!(backend.results.lock().expect("results").get(&id), Some(&true));
    }
    let count = events.len();
    s.workbench.shutdown().await;
    let reopened = Workbench::new(
        Store::open(&s.root.join("workbench.sqlite3")).expect("reopen"),
        s.host.clone(),
        Config {
            scope: "gw|org".into(),
            shell: nexus_workbench::process::Shell::sh(),
            legacy_mailbox: true,
            ..Config::default()
        },
    )
    .expect("workbench");
    assert!(reopened.code_control().expect("durable opt-in").enabled);
    reopened.control_sessions_once().await;
    assert_eq!(
        reopened.events(&thread.id, 0).expect("events").len(),
        count,
        "a replay after restart has no new side effect"
    );
    reopened.set_code_control(false).expect("disable");
    backend.push(
        &sync,
        Action::Send {
            text: "must not arrive".into(),
        },
    );
    reopened.control_sessions_once().await;
    assert_eq!(reopened.events(&thread.id, 0).expect("events").len(), count);
    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The phone's notices: each names its action, or why it didn't run, never what was sent.
fn notices(events: &[nexus_workbench::event::StoredEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match &event.event {
            WbEvent::Notice { text, .. } if text.starts_with("Your phone") || text.starts_with("A phone command") => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect()
}

/// A synced session with Phone control on, its first turn ended: the synced thread's id.
async fn controlled(s: &Setup, backend: &Arc<Mailbox>) -> (String, String) {
    *s.host.sync.lock().expect("sync") = Some(backend.clone());
    let thread = root(s, new_root(&s.project, "Hello")).await;
    assert!(s.workbench.sync_sessions_once().await.failures.is_empty());
    s.workbench.set_code_control(true).expect("enable locally");
    let sync = backend
        .heads
        .lock()
        .expect("heads")
        .keys()
        .next()
        .expect("synced")
        .clone();
    (thread.id, sync)
}

fn result(backend: &Mailbox, id: &str) -> Option<bool> {
    backend.results.lock().expect("results").get(id).copied()
}

#[tokio::test]
async fn allow_for_this_session_from_the_phone_keeps_the_agent_s_session_rule() {
    let s = mailbox_setup("phone-control-session");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    backend.push(&sync, Action::Send { text: "tool".into() });
    s.workbench.control_sessions_once().await;
    let request = approval(&s.workbench, &thread).await;
    let allow = backend.push(
        &sync,
        Action::Approve {
            request_id: request.clone(),
            decision: Decision::AllowSession,
            message: None,
            answers: None,
        },
    );
    s.workbench.control_sessions_once().await;
    let events = wait_for(&s.workbench, &thread, |events| turn_ends(events).len() == 2).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(&event.event, WbEvent::ToolResult { output, .. } if output == "hi (remembered)")),
        "the stand-in agent got the session rule: {events:#?}"
    );
    assert!(events.iter().any(|event| matches!(&event.event,
        WbEvent::ApprovalResolved { request_id, decision: Decision::AllowSession, .. } if *request_id == request)));
    assert_eq!(
        notices(&events),
        [
            "Your phone sent a message.",
            "Your phone allowed Bash for this session."
        ]
    );
    assert_eq!(result(&backend, &allow), Some(true));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn every_claimed_command_gets_a_result_and_stop_on_an_idle_session_succeeds() {
    let s = mailbox_setup("phone-control-results");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    let before = s.workbench.events(&thread, 0).expect("events").len();
    let gone = backend.push(&uuid::Uuid::new_v4().to_string(), Action::Stop);
    let expired = backend.push(
        &sync,
        Action::Approve {
            request_id: "perm-1".into(),
            decision: Decision::Expired,
            message: None,
            answers: None,
        },
    );
    let unknown = backend.push(
        &sync,
        Action::Approve {
            request_id: "no-such-request".into(),
            decision: Decision::Allow,
            message: None,
            answers: None,
        },
    );
    s.workbench.control_sessions_once().await;
    assert_eq!(
        result(&backend, &gone),
        Some(false),
        "a thread this computer no longer has"
    );
    assert_eq!(
        result(&backend, &expired),
        Some(false),
        "an action the runner never runs"
    );
    assert_eq!(result(&backend, &unknown), Some(false), "an approval already answered");
    let events = s.workbench.events(&thread, 0).expect("events");
    assert_eq!(
        notices(&events[before..]),
        [
            "Your phone's command didn't run. This computer doesn't know that action.",
            "Your phone's command didn't run. The session couldn't apply it.",
        ],
        "each rejection says why, in fixed words; a thread gone from here has no session to say it in"
    );
    backend.commands.lock().expect("commands").clear();
    // The turn ended before the phone's Stop arrived: nothing to stop is no failure.
    let idle = backend.push(&sync, Action::Stop);
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &idle), Some(true));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A command that ran here names its verified sender: the session says which device controlled it, and Settings when
/// that device was last used here. A rejected command changes neither.
#[tokio::test]
async fn a_command_that_ran_names_the_device_that_sent_it() {
    let s = mailbox_setup("phone-control-who");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    assert_eq!(s.workbench.controlled_from(&thread), None, "nothing sent yet");
    let rejected = backend.push(
        &sync,
        Action::Approve {
            request_id: "perm-1".into(),
            decision: Decision::Expired,
            message: None,
            answers: None,
        },
    );
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &rejected), Some(false));
    assert_eq!(
        s.workbench.controlled_from(&thread),
        None,
        "a rejected command controlled nothing"
    );
    let unused = s.workbench.code_control().expect("settings");
    assert_eq!(unused.controllers.len(), 1);
    assert_eq!(unused.controllers[0].last_used, None);
    backend.commands.lock().expect("commands").clear();
    let before = nexus_workbench::now_ms();
    let stop = backend.push(&sync, Action::Stop);
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &stop), Some(true));
    let from = s.workbench.controlled_from(&thread).expect("controlled from the phone");
    assert_eq!(from.device_id, "dev_phone");
    assert_eq!(from.name.as_deref(), Some("Test iPhone"));
    assert!(from.at >= before);
    assert_eq!(
        from.line(from.at + 2 * 60_000).as_deref(),
        Some("Controlled from Test iPhone · 2 min ago")
    );
    let settings = s.workbench.code_control().expect("settings");
    assert_eq!(settings.controllers[0].last_used, Some(from.at));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Settings' "Last used" is the latest across this computer's runners: a `nexus claude` run or `nexus devices serve`
/// that ran the phone's command later is read from its own file, for this account only, and that file is not written.
#[tokio::test]
async fn last_used_is_the_latest_across_the_other_runners_records() {
    let s = mailbox_setup("phone-control-records");
    let backend = Mailbox::new();
    let (_thread, sync) = controlled(&s, &backend).await;
    let stop = backend.push(&sync, Action::Stop);
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &stop), Some(true));
    let here = s.workbench.code_control().expect("settings").controllers[0]
        .last_used
        .expect("used here");
    s.workbench.shutdown().await;
    // The CLI's session log: the phone ran a command there later, and another account's device later still.
    let cli = s.root.join("cli");
    std::fs::create_dir_all(&cli).expect("cli folder");
    let log = nexus_workbench::session_sync::control_records::cli_log(&cli);
    drop(Store::open(&log).expect("the CLI's log"));
    let insert = |scope: &str, owner: &str, at: i64| {
        rusqlite::Connection::open(&log)
            .expect("open")
            .execute(
                "insert into code_control_devices(scope,owner,device_id,last_used) values(?1,?2,'dev_phone',?3)",
                rusqlite::params![scope, owner, at],
            )
            .expect("record");
    };
    insert("gw|org", "person-a", here + 60_000);
    insert("gw|org", "person-b", here + 120_000);
    let written = std::fs::metadata(&log)
        .and_then(|meta| meta.modified())
        .expect("modified");
    let reopen = |records: Vec<std::path::PathBuf>| {
        Workbench::new(
            Store::open(&s.root.join("workbench.sqlite3")).expect("reopen"),
            s.host.clone(),
            Config {
                scope: "gw|org".into(),
                shell: nexus_workbench::process::Shell::sh(),
                legacy_mailbox: true,
                control_records: records,
                ..Config::default()
            },
        )
        .expect("workbench")
    };
    let own = reopen(Vec::new());
    assert_eq!(
        own.code_control().expect("settings").controllers[0].last_used,
        Some(here),
        "its own store alone"
    );
    own.shutdown().await;
    let missing = nexus_workbench::session_sync::control_records::serve_store(&cli);
    let both = reopen(vec![log.clone(), missing.clone()]);
    assert_eq!(
        both.code_control().expect("settings").controllers[0].last_used,
        Some(here + 60_000),
        "the CLI's later use, of this account"
    );
    both.shutdown().await;
    assert!(!missing.exists(), "a missing store stays missing");
    assert_eq!(
        std::fs::metadata(&log)
            .and_then(|meta| meta.modified())
            .expect("modified"),
        written,
        "read only"
    );
    let _ = std::fs::remove_dir_all(s.root);
}

/// Messages the phone sent while this computer slept run once each, in send order, and say so. A Stop or an
/// approval answer that waited past the normal minute is rejected: a late one is wrong.
#[tokio::test]
async fn waited_messages_run_once_in_order_and_a_late_stop_or_answer_is_rejected() {
    let s = mailbox_setup("phone-control-waited");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    let asleep = nexus_workbench::now_ms() - 2 * 60 * 60 * 1000;
    let late_stop = backend.push_sent(&sync, Action::Stop, Some(asleep));
    let late_answer = backend.push_sent(
        &sync,
        Action::Approve {
            request_id: "perm-1".into(),
            decision: Decision::Allow,
            message: None,
            answers: None,
        },
        Some(asleep),
    );
    let first = backend.push_sent(&sync, Action::Send { text: "first".into() }, Some(asleep));
    let second = backend.push_sent(&sync, Action::Send { text: "second".into() }, Some(asleep + 1));
    let stale = backend.push_sent(&sync, Action::Send { text: "too old".into() }, Some(asleep - DAY));
    s.workbench.control_sessions_once().await;
    let events = wait_for(&s.workbench, &thread, |events| users(events).len() == 3).await;
    assert_eq!(
        users(&events).into_iter().map(|(text, _)| text).collect::<Vec<_>>(),
        ["Hello", "first", "second"]
    );
    let all = notices(&events);
    let waited: Vec<_> = all
        .iter()
        .filter(|notice| notice.starts_with("Your phone's message"))
        .collect();
    assert_eq!(waited.len(), 2, "{all:?}");
    let late = "Your phone's command didn't run. It was too old when it arrived.";
    assert_eq!(
        all.iter().filter(|notice| *notice == late).count(),
        2,
        "the late Stop and answer say why: {all:?}"
    );
    for notice in &waited {
        assert!(
            notice.starts_with("Your phone's message from ")
                && notice.ends_with(" arrived while this computer was asleep."),
            "{notice}"
        );
    }
    for (id, completed) in [(late_stop, false), (late_answer, false), (first, true), (second, true)] {
        assert_eq!(result(&backend, &id), Some(completed));
    }
    assert_eq!(result(&backend, &stale), None, "past its day: never claimed, never run");
    // Gateway's claim lies on replay here: the local receipt still runs each one once.
    s.workbench.control_sessions_once().await;
    assert_eq!(users(&s.workbench.events(&thread, 0).expect("events")).len(), 3);
    // A Stop the phone let wait still runs within the normal minute.
    backend.commands.lock().expect("commands").clear();
    let fresh_stop = backend.push_sent(&sync, Action::Stop, Some(nexus_workbench::now_ms()));
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &fresh_stop), Some(true));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A claim can land at Gateway while its answer is lost. Gateway then no longer lists the command, so a later pass
/// never sees it: it is claimed again at once, runs once, and its result is delivered.
#[tokio::test]
async fn a_command_whose_claim_answer_was_lost_still_runs_once() {
    let s = mailbox_setup("phone-control-lost-claim");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    backend.lose_claim.store(true, Ordering::SeqCst);
    let send = backend.push(
        &sync,
        Action::Send {
            text: "after a lost claim".into(),
        },
    );
    s.workbench.control_sessions_once().await;
    assert_eq!(
        backend.claims.load(Ordering::SeqCst),
        2,
        "claimed again after the lost answer"
    );
    assert!(
        backend.commands.lock().expect("commands").is_empty(),
        "Gateway no longer lists it"
    );
    assert_eq!(
        result(&backend, &send),
        Some(true),
        "the claimed command ran and says so"
    );
    let events = wait_for(&s.workbench, &thread, |events| users(events).len() == 2).await;
    assert_eq!(
        users(&events).into_iter().map(|(text, _)| text).collect::<Vec<_>>(),
        ["Hello", "after a lost claim"]
    );
    s.workbench.control_sessions_once().await;
    assert_eq!(
        users(&s.workbench.events(&thread, 0).expect("events")).len(),
        2,
        "it runs once"
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_command_read_before_phone_control_is_turned_off_is_rejected_not_run() {
    let s = mailbox_setup("phone-control-off");
    let mut backend = Mailbox::new();
    Arc::get_mut(&mut backend).expect("only owner").delay = Duration::from_millis(300);
    let (thread, sync) = controlled(&s, &backend).await;
    let before = s.workbench.events(&thread, 0).expect("events").len();
    let send = backend.push(
        &sync,
        Action::Send {
            text: "must not arrive".into(),
        },
    );
    let workbench = s.workbench.clone();
    let pass = tokio::spawn(async move { workbench.control_sessions_once().await });
    backend.entered.notified().await;
    s.workbench
        .set_code_control(false)
        .expect("turn off while the read is out");
    pass.await.expect("pass ends");
    assert_eq!(result(&backend, &send), Some(false));
    let events = s.workbench.events(&thread, 0).expect("events");
    assert!(users(&events).iter().all(|(text, _)| text != "must not arrive"));
    assert_eq!(
        notices(&events[before..]),
        ["Your phone's command didn't run. Remote control is off on this computer."]
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A command this computer refuses before it opens is claimed and rejected at once, so the phone does not wait for it
/// to expire. Nothing runs, Gateway learns only `rejected`, and the session says why.
#[tokio::test]
async fn a_refused_command_is_claimed_rejected_and_the_session_says_why() {
    let s = mailbox_setup("phone-control-refused");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    let before = s.workbench.events(&thread, 0).expect("events").len();
    let invalid = backend.refuse(&sync, Refusal::InvalidAction, true);
    let gone = backend.refuse(&uuid::Uuid::new_v4().to_string(), Refusal::WrongVersion, true);
    let expired = Refused {
        id: uuid::Uuid::new_v4().to_string(),
        thread_id: sync.clone(),
        expires_at: nexus_workbench::now_ms() - 1,
        reason: Refusal::Expired,
        verified: true,
    };
    backend.refused.lock().expect("refused").push(expired.clone());
    s.workbench.control_sessions_once().await;
    assert_eq!(result(&backend, &invalid), Some(false), "claimed, then rejected");
    assert_eq!(
        result(&backend, &gone),
        Some(false),
        "a thread gone from here is still rejected"
    );
    assert_eq!(
        result(&backend, &expired.id),
        None,
        "Gateway refuses an expired claim: it is left to expire"
    );
    assert_eq!(backend.claims.load(Ordering::SeqCst), 2);
    let events = s.workbench.events(&thread, 0).expect("events");
    assert_eq!(
        notices(&events[before..]),
        ["Your phone's command didn't run. This computer doesn't know that action."]
    );
    assert_eq!(users(&events).len(), 1, "nothing ran");
    // Gateway lists it again: the receipt keeps it to one rejection and one notice.
    s.workbench.control_sessions_once().await;
    assert_eq!(
        notices(&s.workbench.events(&thread, 0).expect("events")[before..]).len(),
        1
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A hostile Gateway can list commands no trusted device signed. Each is rejected, but its notice comes at most once
/// per thread in ten minutes. A command the person's device signed always says why.
#[tokio::test]
async fn notices_for_an_unverified_sender_come_at_most_once_per_thread_in_ten_minutes() {
    let s = mailbox_setup("phone-control-refused-limit");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    let before = s.workbench.events(&thread, 0).expect("events").len();
    let first = backend.refuse(&sync, Refusal::UnknownSender, false);
    let second = backend.refuse(&sync, Refusal::BadSignature, false);
    let third = backend.refuse(&sync, Refusal::UnknownSender, false);
    let signed = backend.refuse(&sync, Refusal::ClockOff, true);
    s.workbench.control_sessions_once().await;
    for id in [&first, &second, &third, &signed] {
        assert_eq!(result(&backend, id), Some(false));
    }
    assert_eq!(
        notices(&s.workbench.events(&thread, 0).expect("events")[before..]),
        [
            "A phone command didn't run. This computer doesn't trust the device that sent it.",
            "Your phone's command didn't run. The phone's clock and this computer's are too far apart.",
        ]
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Command expiry is judged by Gateway's clock: a computer whose own clock runs five minutes fast still runs a
/// command Gateway still holds.
#[tokio::test]
async fn a_command_is_judged_by_gateways_clock() {
    let s = mailbox_setup("phone-control-clock");
    let backend = Mailbox::new();
    let (thread, sync) = controlled(&s, &backend).await;
    let offset = -5 * 60_000;
    backend.offset.store(offset, Ordering::SeqCst);
    let id = backend.push(
        &sync,
        Action::Send {
            text: "by Gateway's clock".into(),
        },
    );
    for command in backend.commands.lock().expect("commands").iter_mut() {
        command.expires_at = nexus_workbench::now_ms() + offset + 60_000;
    }
    s.workbench.control_sessions_once().await;
    assert_eq!(
        result(&backend, &id),
        Some(true),
        "expired by this computer's clock, alive by Gateway's"
    );
    wait_for(&s.workbench, &thread, |events| {
        users(events).iter().any(|(text, _)| text == "by Gateway's clock")
    })
    .await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The same-network path stays off until the person turns it on, and the choice is the computer's: it outlives a
/// restart, and Remote control being unavailable does not stop the person from choosing it ahead of time.
#[tokio::test]
async fn the_same_network_path_is_off_until_turned_on_and_kept_across_a_restart() {
    let s = setup("same-network", bounded());
    assert!(
        !s.workbench.code_control().expect("settings").same_network,
        "off by default"
    );
    assert!(s.workbench.set_same_network(true).expect("on").same_network);
    s.workbench.shutdown().await;
    let reopened = Workbench::new(
        Store::open(&s.root.join("workbench.sqlite3")).expect("reopen"),
        s.host.clone(),
        Config {
            scope: "gw|org".into(),
            shell: nexus_workbench::process::Shell::sh(),
            ..Config::default()
        },
    )
    .expect("workbench");
    assert!(reopened.same_network(), "kept on this computer");
    assert!(!reopened.set_same_network(false).expect("off").same_network);
    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

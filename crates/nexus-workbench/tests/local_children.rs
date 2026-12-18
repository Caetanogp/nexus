//! A start that Gateway queues for this computer runs here, and its parent messages, waits for and stops it: a fake Gateway queues a local child, one pass takes it,
//! runs it in a new worktree with the stand-in agent, and confirms the start with its thread. A session that is not
//! this computer's is confirmed with an error and runs nothing.

use crate::support;

use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use nexus_workbench::event::{PermissionMode, WbEvent};
use nexus_workbench::linked::cloud::CloudRefusal;
use nexus_workbench::linked::local_child::{Delivered, LocalChildren, Pass, Queued, Turn, thread_request_id};
use serde_json::{Value, json};

#[derive(Default)]
struct FakeGateway {
    computer: String,
    queue: Mutex<Vec<Value>>,
    takes: Mutex<Vec<(String, String)>>,
    delivered: Mutex<Vec<(String, Delivered)>>,
    turns: Mutex<Vec<(String, Turn)>>,
    refuse_take: Mutex<bool>,
    /// The queue read's refusal, as a Gateway without the route answers it.
    refusal: Option<CloudRefusal>,
}

impl LocalChildren for FakeGateway {
    fn queue(&self, computer: String) -> BoxFuture<'static, Result<Vec<Queued>, CloudRefusal>> {
        assert_eq!(computer, self.computer, "this computer reads its own queue");
        let queue = Value::Array(self.queue.lock().expect("queue").clone());
        let refusal = self.refusal.clone();
        Box::pin(async move {
            match refusal {
                Some(refusal) => Err(refusal),
                None => Ok(serde_json::from_value(queue).expect("queue")),
            }
        })
    }
    fn take(&self, session: String, computer: String) -> BoxFuture<'static, Result<i64, CloudRefusal>> {
        self.takes.lock().expect("takes").push((session, computer));
        if *self.refuse_take.lock().expect("lease") {
            return Box::pin(async {
                Err(CloudRefusal {
                    status: 409,
                    code: None,
                    message: "lease refused".into(),
                })
            });
        }
        Box::pin(async { Ok(41) })
    }
    fn delivered(&self, session: String, delivered: Delivered) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        let mut queue = self.queue.lock().expect("queue");
        for entry in queue
            .iter_mut()
            .filter(|entry| entry["session"]["id"] == session.as_str())
        {
            if let Some(inputs) = entry["inputs"].as_array_mut() {
                inputs.retain(|input| input["seq"] != delivered.seq);
            }
        }
        queue.retain(|entry| entry["inputs"].as_array().is_some_and(|inputs| !inputs.is_empty()));
        self.delivered.lock().expect("delivered").push((session, delivered));
        Box::pin(async { Ok(()) })
    }
    fn turn(&self, session: String, turn: Turn) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        self.turns.lock().expect("turns").push((session, turn));
        Box::pin(async { Ok(()) })
    }
}

fn session(id: &str, computer: &str) -> Value {
    json!({"id": id, "state": "starting", "location": "local", "computer": {"id": computer, "name": "here"},
           "repo": "acme/site", "agent": "claude", "title": "Child", "payer": "nexus", "machine": null})
}

fn start(id: &str, computer: &str, prompt: &str) -> Value {
    json!({"session": session(id, computer), "inputs": [{"seq": 1, "kind": "start", "text": prompt}]})
}

#[tokio::test]
async fn a_start_from_gateway_runs_here_in_a_worktree_and_is_confirmed_once() {
    let s = support::setup("local-child-start", support::bounded());
    let repo = s.root.join("repo");
    support::git(&repo, &["remote", "add", "origin", "https://github.com/Acme/Site.git"]);
    let computer = s.workbench.computer_id().expect("this computer's id");
    let gateway = Arc::new(FakeGateway {
        computer: computer.clone(),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    gateway.queue.lock().expect("queue").extend([
        start("cs_mine", &computer, "Write the login tests."),
        start("cs_theirs", "another-computer", "Not for here."),
    ]);

    s.workbench.local_children_once().await;

    let delivered = gateway.delivered.lock().expect("delivered").clone();
    assert_eq!(delivered.len(), 2, "each start is confirmed");
    let (_, mine) = delivered.iter().find(|(id, _)| id == "cs_mine").expect("mine");
    let thread = mine.thread_id.clone().expect("a thread for this computer's child");
    assert_eq!((mine.fencing_token, mine.seq, mine.error.as_deref()), (41, 1, None));
    assert_eq!(thread, format!("t_{}", thread_request_id("cs_mine")));
    let (_, theirs) = delivered.iter().find(|(id, _)| id == "cs_theirs").expect("theirs");
    assert_eq!(theirs.thread_id, None);
    assert!(theirs.error.is_some(), "another computer's child is refused");
    assert_eq!(
        gateway.takes.lock().expect("takes").first().map(|(_, c)| c.as_str()),
        Some(computer.as_str()),
        "this computer takes the session as its runner"
    );

    // The child runs: the stand-in agent answers the prompt in a worktree, with Auto permissions.
    let events = support::wait_for(&s.workbench, &thread, |events| {
        events.iter().any(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
    })
    .await;
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, WbEvent::User { text, .. } if text == "Write the login tests."))
    );
    let summary = support::thread(&s.workbench, &thread);
    assert_eq!(summary.permission_mode, PermissionMode::Auto);
    assert!(summary.worktree.is_some(), "a worktree of its own");
    assert_eq!(s.workbench.local_child_session(&thread).as_deref(), Some("cs_mine"));

    let switched = Arc::new(FakeGateway {
        computer: computer.clone(),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(switched.clone());
    s.workbench.set_scope("other-gateway|other-org");
    s.workbench.local_children_once().await;
    switched
        .queue
        .lock()
        .expect("queue")
        .push(start("cs_mine", &computer, "replay"));
    s.workbench.local_children_once().await;
    assert!(switched.takes.lock().expect("takes").is_empty());
    assert!(switched.turns.lock().expect("turns").is_empty());
    assert!(switched.delivered.lock().expect("deliveries").is_empty());
    s.workbench.set_scope("gw|org");
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());

    // A start sent again (its confirmation was lost) is the same thread.
    gateway
        .queue
        .lock()
        .expect("queue")
        .push(start("cs_mine", &computer, "Write the login tests."));
    s.workbench.local_children_once().await;
    let again = gateway
        .delivered
        .lock()
        .expect("delivered")
        .last()
        .cloned()
        .expect("again");
    assert_eq!(again.1.thread_id.as_deref(), Some(thread.as_str()));
    let threads = s.workbench.threads().expect("threads");
    assert_eq!(threads.iter().filter(|t| t.id == thread).count(), 1);
}

#[tokio::test]
async fn invalid_incoming_payer_is_confirmed_once_without_launch() {
    let s = support::setup("local-child-invalid-payer", support::bounded());
    let computer = s.workbench.computer_id().expect("computer");
    let mut entry = start("cs_invalid", &computer, "do not launch");
    entry["session"]["payer"] = json!("untrusted");
    let gateway = Arc::new(FakeGateway {
        computer,
        queue: Mutex::new(vec![entry]),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    s.workbench.local_children_once().await;
    s.workbench.local_children_once().await;
    assert!(s.workbench.threads().expect("threads").is_empty());
    assert_eq!(gateway.takes.lock().expect("takes").len(), 1);
    let delivered = gateway.delivered.lock().expect("delivered");
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].1.thread_id, None);
    assert_eq!(
        delivered[0].1.error.as_deref(),
        Some("This computer cannot run this session.")
    );
}

fn input(id: &str, computer: &str, seq: i64, kind: &str, text: Option<&str>) -> Value {
    json!({"session": session(id, computer), "inputs": [{"seq": seq, "kind": kind, "text": text}]})
}

/// Runs passes until `done` holds, for up to 20 s.
async fn passes_until(s: &support::Setup, what: &str, done: impl Fn() -> bool) {
    for _ in 0..200 {
        s.workbench.local_children_once().await;
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_bind_failure_reports_the_error_to_gateway_after_progress_text() {
    let s = support::setup("local-child-grok-bind-failure", support::bounded());
    support::git(
        &s.root.join("repo"),
        &["remote", "add", "origin", "https://github.com/Acme/Site.git"],
    );
    s.host
        .extra
        .lock()
        .expect("agent environment")
        .insert("FAKE_GROK_BIND_FAILURE".into(), "1".into());
    let computer = s.workbench.computer_id().expect("this computer's id");
    let gateway = Arc::new(FakeGateway {
        computer: computer.clone(),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());

    let mut queued = start("cs_grok", &computer, "Read the changelog");
    queued["session"]["agent"] = json!("grok");
    queued["session"]["payer"] = json!("plan");
    gateway.queue.lock().expect("queue").push(queued);
    passes_until(&s, "Grok's reported turn", || {
        !gateway.turns.lock().expect("turns").is_empty()
    })
    .await;

    let (_, turn) = gateway.turns.lock().expect("turns")[0].clone();
    assert_eq!(turn.status, "error");
    let thread = format!("t_{}", thread_request_id("cs_grok"));
    let events = s.workbench.events(&thread, 0).expect("Grok events");
    let notice = events
        .iter()
        .find_map(|event| match &event.event {
            WbEvent::Notice { text, .. } if text.starts_with("Grok could not set up its session") => Some(text),
            _ => None,
        })
        .expect("the Grok setup failure notice");
    assert_eq!(&turn.text, notice);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn the_parent_messages_waits_for_and_stops_a_local_child_through_gateway() {
    let s = support::setup("local-child-io", support::bounded());
    let repo = s.root.join("repo");
    support::git(&repo, &["remote", "add", "origin", "https://github.com/Acme/Site.git"]);
    let computer = s.workbench.computer_id().expect("this computer's id");
    let gateway = Arc::new(FakeGateway {
        computer: computer.clone(),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    let turns = |gateway: &FakeGateway| gateway.turns.lock().expect("turns").clone();

    // Start: its first turn's result goes back to Gateway, where the parent waits for it.
    gateway
        .queue
        .lock()
        .expect("queue")
        .push(start("cs_child", &computer, "Write the login tests."));
    passes_until(&s, "the first turn", || !turns(&gateway).is_empty()).await;
    let first = turns(&gateway)[0].1.clone();
    assert_eq!((first.fencing_token, first.status.as_str()), (41, "completed"));
    assert!(!first.text.is_empty(), "the turn's last answer: {first:?}");
    let thread = format!("t_{}", thread_request_id("cs_child"));

    // A message: the thread's next turn, confirmed, and its result reported with a higher seq.
    gateway.queue.lock().expect("queue").push(input(
        "cs_child",
        &computer,
        2,
        "message",
        Some("Now the logout tests."),
    ));
    passes_until(&s, "the second turn", || turns(&gateway).len() >= 2).await;
    let events = s.workbench.events(&thread, 0).expect("events");
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, WbEvent::User { text, .. } if text == "Now the logout tests."))
    );
    let second = turns(&gateway)[1].1.clone();
    assert!(second.seq > first.seq, "each turn reports once, newest after");
    let confirmed = |seq: i64| {
        gateway
            .delivered
            .lock()
            .expect("delivered")
            .iter()
            .any(|(id, d)| id == "cs_child" && d.seq == seq && d.error.is_none())
    };
    assert!(confirmed(2), "the message is confirmed");

    // No new turn: nothing more is reported.
    s.workbench.local_children_once().await;
    assert_eq!(turns(&gateway).len(), 2);

    // Stop: confirmed, and the agent no longer runs.
    gateway
        .queue
        .lock()
        .expect("queue")
        .push(input("cs_child", &computer, 3, "stop", None));
    s.workbench.local_children_once().await;
    assert!(confirmed(3), "the stop is confirmed");
    support::until_stopped(&s.workbench, &thread).await;

    // A message for a session that never started here is confirmed with an error.
    gateway
        .queue
        .lock()
        .expect("queue")
        .push(input("cs_unknown", &computer, 1, "message", Some("Hello?")));
    s.workbench.local_children_once().await;
    let unknown = gateway
        .delivered
        .lock()
        .expect("delivered")
        .last()
        .cloned()
        .expect("answered");
    assert_eq!(unknown.0, "cs_unknown");
    assert!(unknown.1.error.is_some());
}

#[tokio::test]
async fn a_gateway_without_the_queue_route_is_read_again_only_every_five_minutes() {
    let s = support::setup("local-child-not-offered", support::bounded());
    let computer = s.workbench.computer_id().expect("this computer's id");
    let refused = |status: u16, code: Option<&str>| {
        Arc::new(FakeGateway {
            computer: computer.clone(),
            refusal: Some(CloudRefusal {
                status,
                code: code.map(str::to_string),
                message: "refused".into(),
            }),
            ..FakeGateway::default()
        })
    };
    let pass = |gateway: Arc<FakeGateway>| {
        *s.host.local_children.lock().expect("host") = Some(gateway);
        s.workbench.local_children_once()
    };

    assert_eq!(pass(refused(405, Some("method_not_allowed"))).await, Pass::NotOffered);
    assert_eq!(pass(refused(404, Some("not_found"))).await, Pass::NotOffered);
    assert_eq!(Pass::NotOffered.wait(false), std::time::Duration::from_secs(300));
    assert_eq!(Pass::NotOffered.wait(true), std::time::Duration::from_secs(300));
    assert_eq!(
        pass(refused(404, Some("computer_not_found"))).await,
        Pass::Offered,
        "a computer Gateway does not know is not a missing route"
    );
    assert_eq!(pass(refused(503, None)).await, Pass::Offered, "an outage polls on");
    assert_eq!(Pass::Offered.wait(false), std::time::Duration::from_secs(20));
    assert_eq!(
        Pass::Offered.wait(true),
        std::time::Duration::from_secs(15),
        "the live stream wakes each pass, so the poll only backs it up"
    );
}

/// [`start`] for a session that names the session which started it.
fn start_under(id: &str, computer: &str, prompt: &str, parent: &str) -> Value {
    let mut entry = start(id, computer, prompt);
    entry["session"]["parentSessionId"] = json!(parent);
    entry
}

#[tokio::test]
async fn a_child_of_a_session_here_links_through_the_store_and_a_root_leaves_it_to_the_sidebar() {
    let s = support::setup("local-child-parent", support::bounded());
    let repo = s.root.join("repo");
    support::git(&repo, &["remote", "add", "origin", "https://github.com/Acme/Site.git"]);
    let computer = s.workbench.computer_id().expect("this computer's id");
    let gateway = Arc::new(FakeGateway {
        computer: computer.clone(),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    // A session of this computer: its thread keeps the Gateway session it runs as.
    let lead = support::root(&s, support::new_root(&s.project, "Lead the work.")).await;
    let lead_session = lead.nexus_sessions.last().cloned().expect("the lead's Nexus session");
    gateway.queue.lock().expect("queue").extend([
        start_under("cs_away", &computer, "A parent on another device.", "cs_not_here"),
        start_under("cs_under", &computer, "A parent this computer runs.", "cs_away"),
        start_under("cs_here", &computer, "Write the login tests.", &lead_session),
    ]);

    s.workbench.local_children_once().await;

    let thread = |session: &str| support::thread(&s.workbench, &format!("t_{}", thread_request_id(session)));
    let away = thread("cs_away");
    assert_eq!(
        away.parent_thread_id, None,
        "a parent this computer does not run leaves the link to the sidebar"
    );
    assert_eq!(
        thread("cs_under").parent_thread_id.as_deref(),
        Some(away.id.as_str()),
        "the store's row for the parent names its thread"
    );
    assert_eq!(
        thread("cs_here").parent_thread_id,
        None,
        "a thread that merely lists the session is no link: the sidebar files it from Gateway's tree"
    );
}

#[tokio::test]
async fn redelivered_unknown_child_is_refused_only_in_its_own_scope() {
    let s = support::setup("local-child-downgrade", support::bounded());
    let computer = s.workbench.computer_id().expect("computer");
    let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("store");
    db.execute_batch("insert into threads(id,project_id,scope,title,agent,permission_mode,via,status,native_id,created_at,updated_at)
        values ('saved','p','gw|org','child','future','default','nexus','idle','native',1,2);
        insert into local_children(session_id,thread_id) values ('cs_saved','saved');").expect("persisted child");
    let store = nexus_workbench::store::Store::open(&s.root.join("workbench.sqlite3")).expect("store");
    pending_turn(&store, "saved", "private");
    let mut retry = start("cs_saved", &computer, "retry");
    retry["session"]["agent"] = json!("future");
    let gateway = Arc::new(FakeGateway {
        computer,
        queue: Mutex::new(vec![retry]),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    s.workbench.set_scope("other|org");
    s.workbench.local_children_once().await;
    assert!(gateway.takes.lock().expect("takes").is_empty());
    assert!(gateway.delivered.lock().expect("deliveries").is_empty());
    s.workbench.set_scope("gw|org");
    s.workbench.local_children_once().await;
    s.workbench.local_children_once().await;
    assert_eq!(gateway.takes.lock().expect("takes").len(), 1);
    assert!(gateway.turns.lock().expect("turns").is_empty());
    assert!(s.host.launches.lock().expect("launches").is_empty());
    let delivered = gateway.delivered.lock().expect("deliveries");
    assert_eq!(delivered.len(), 1);
    let result = &delivered[0].1;
    assert_eq!((result.seq, result.fencing_token), (1, 41));
    assert_eq!(result.thread_id, None);
    assert_eq!(result.error.as_deref(), Some("This computer cannot run this session."));
}

#[tokio::test]
async fn invalid_message_and_stop_are_refused_but_read_errors_retry() {
    let s = support::setup("local-child-undeliverable", support::bounded());
    let computer = s.workbench.computer_id().expect("computer");
    let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("store");
    db.execute_batch("insert into threads(id,project_id,scope,title,agent,permission_mode,via,status,native_id,created_at,updated_at)
        values ('unknown','p','gw|org','child','future','default','nexus','idle','native',1,2),
               ('known','p','gw|org','child','claude','default','nexus','idle','native2',1,2);
        insert into local_children(session_id,thread_id) values ('cs_unknown','unknown'),('cs_known','known'),('cs_deleted','deleted');
        alter table local_children rename to unavailable;").expect("unavailable mappings");
    let entries = ["cs_deleted", "cs_unknown", "cs_known"].map(|id| {
        let mut entry = input(id, &computer, 2, "message", Some("private"));
        entry["inputs"]
            .as_array_mut()
            .expect("inputs")
            .push(json!({"seq":3,"kind":"stop"}));
        if id == "cs_known" {
            entry["session"]["payer"] = json!("unsupported");
        }
        entry
    });
    let gateway = Arc::new(FakeGateway {
        computer,
        queue: Mutex::new(entries.into()),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    s.workbench.local_children_once().await;
    assert!(gateway.takes.lock().expect("takes").is_empty());
    assert!(gateway.delivered.lock().expect("deliveries").is_empty());
    db.execute_batch("alter table unavailable rename to local_children")
        .expect("restore mappings");
    s.workbench.local_children_once().await;
    s.workbench.local_children_once().await;
    assert!(gateway.queue.lock().expect("queue").is_empty());
    assert_eq!(gateway.takes.lock().expect("takes").len(), 3);
    assert!(gateway.turns.lock().expect("turns").is_empty());
    assert!(s.host.launches.lock().expect("launches").is_empty());
    let delivered = gateway.delivered.lock().expect("deliveries");
    assert_eq!(delivered.len(), 6);
    for (index, (_, result)) in delivered.iter().enumerate() {
        assert_eq!((result.seq, result.fencing_token), (2 + (index % 2) as i64, 41));
        assert_eq!(result.thread_id, None);
        assert_eq!(result.error.as_deref(), Some("This computer cannot run this session."));
    }
}

fn pending_turn(store: &nexus_workbench::store::Store, id: &str, text: &str) {
    store
        .append(
            id,
            1,
            &WbEvent::Text {
                id: "msg".into(),
                text: text.into(),
                parent: None,
            },
        )
        .expect("text");
    store
        .append(
            id,
            2,
            &WbEvent::TurnEnd {
                turn_id: "t".into(),
                status: nexus_workbench::event::TurnStatus::Completed,
                cost_usd: None,
                duration_ms: 1,
                error: None,
                cursor: None,
            },
        )
        .expect("turn");
}

#[tokio::test]
async fn rejected_child_reports_wait_for_a_matching_lease_across_restart() {
    let s = support::setup("local-child-report-block", support::bounded());
    let computer = s.workbench.computer_id().expect("computer");
    let path = s.root.join("workbench.sqlite3");
    let db = rusqlite::Connection::open(&path).expect("store");
    db.execute_batch("insert into threads(id,project_id,scope,title,agent,permission_mode,via,status,native_id,created_at,updated_at)
        values ('saved','p','gw|org','child','claude','default','nexus','idle','native',1,2),
               ('control','p','gw|org','control','claude','default','nexus','idle','native2',1,2);
        insert into local_children(session_id,thread_id,reported_seq) values ('cs_saved','saved',1),('cs_control','control',0);
        create trigger refuse_block before update of reports_blocked on local_children
            begin select raise(abort,'cannot persist'); end;").expect("mappings");
    let store = nexus_workbench::store::Store::open(&path).expect("store");
    pending_turn(&store, "saved", "private");
    pending_turn(&store, "control", "public");
    drop(store);
    let state = || {
        db.query_row(
            "select reports_blocked,reported_seq from local_children where thread_id='saved'",
            [],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?)),
        )
        .expect("state")
    };
    let mut invalid = input("cs_saved", &computer, 3, "message", Some("reject"));
    invalid["session"]["payer"] = json!("unsupported");
    let gateway = Arc::new(FakeGateway {
        computer: computer.clone(),
        queue: Mutex::new(vec![invalid]),
        ..FakeGateway::default()
    });
    *s.host.local_children.lock().expect("host") = Some(gateway.clone());
    let reports = || {
        gateway
            .turns
            .lock()
            .expect("turns")
            .iter()
            .map(|(_, turn)| turn.text.clone())
            .collect::<Vec<_>>()
    };
    s.workbench.local_children_once().await;
    assert!(gateway.delivered.lock().expect("deliveries").is_empty());
    assert_eq!(reports(), ["public"]);
    db.execute_batch("drop trigger refuse_block")
        .expect("allow persistence");
    s.workbench.set_scope("foreign|org");
    s.workbench.local_children_once().await;
    assert_eq!(state(), (false, 1));
    s.workbench.set_scope("gw|org");
    s.workbench.local_children_once().await;
    assert_eq!(state(), (true, 1));
    assert!(gateway.queue.lock().expect("queue").is_empty());
    assert_eq!(gateway.delivered.lock().expect("deliveries").len(), 1);
    s.workbench.local_children_once().await;
    let reopened = support::reopen(&s, support::bounded());
    reopened.local_children_once().await;
    assert_eq!(reports(), ["public"]);
    assert_eq!(gateway.takes.lock().expect("takes").len(), 2);
    gateway
        .queue
        .lock()
        .expect("queue")
        .push(input("cs_saved", &computer, 4, "stop", None));
    *gateway.refuse_take.lock().expect("lease") = true;
    reopened.local_children_once().await;
    assert_eq!(state(), (true, 1));
    assert_eq!(reports(), ["public"]);
    *gateway.refuse_take.lock().expect("lease") = false;
    reopened.local_children_once().await;
    reopened.local_children_once().await;
    assert_eq!(reports(), ["public", "private"]);
    assert_eq!(state(), (false, 2));
    assert!(s.host.launches.lock().expect("launches").is_empty());
}

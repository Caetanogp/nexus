//! Real in-memory store, registered producers, handle/append and coherent read; no agent process/toolchain fixtures.

mod codex_child_stop;
mod receipts;
mod send_now;

use super::Partial;
use crate::driver::{Out, Protocol, Say};
use crate::event::{SessionAgent, ThreadSummary, TurnStatus, Usage, WbEvent};
use crate::store::{Store, ThreadRecord};
use crate::{Config, Emit, Host, Launch, LaunchRequest, Live, ProcessEnd, Result, Workbench};
use futures::future::BoxFuture;
use serde_json::json;
use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock, TryLockError, Weak, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};
#[derive(Default)]
struct Owner {
    identity: Mutex<String>,
    ended: Mutex<Vec<String>>,
    emitted: Mutex<Vec<Emit>>,
    delta_published: tokio::sync::Notify,
    locked_delta_producer: OnceLock<Weak<Live>>,
    delta_registry: OnceLock<Weak<crate::Inner>>,
}
impl Host for Owner {
    fn session_choice_identity(&self) -> Option<String> {
        Some(self.identity.lock().expect("fixture identity lock").clone())
    }
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { panic!("snapshot fixture never launches") })
    }
    fn ended(&self, id: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        self.ended.lock().expect("fixture ended-session lock").push(id);
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, emit: Emit) {
        if matches!(emit, Emit::Delta(_))
            && let Some(live) = self.locked_delta_producer.get().and_then(Weak::upgrade)
        {
            assert!(
                matches!(live.state.try_lock(), Err(TryLockError::WouldBlock)),
                "a timer delta must reach the host while the live state is locked"
            );
        }
        if matches!(emit, Emit::Delta(_))
            && let Some(inner) = self.delta_registry.get().and_then(Weak::upgrade)
        {
            assert!(
                inner.live.try_lock().is_ok(),
                "the host can access the registry on emission"
            );
        }
        let delta = matches!(emit, Emit::Delta(_));
        self.emitted.lock().expect("fixture emissions").push(emit);
        if delta {
            self.delta_published.notify_one();
        }
    }
}
struct Silent;
impl Protocol for Silent {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }
    fn say_with_seq(&mut self, _: Say, _seq: Option<i64>) -> Vec<Out> {
        vec![]
    }
    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}
fn producer() -> Arc<Live> {
    crate::test_live::test_live(Silent).0
}

fn fixture() -> (Workbench, Arc<Owner>, Arc<Live>) {
    fixture_for(SessionAgent::Claude)
}

fn fixture_for(agent: SessionAgent) -> (Workbench, Arc<Owner>, Arc<Live>) {
    let store = Store::in_memory().expect("in-memory fixture store");
    let project = store
        .add_project(Path::new("/fixture/snapshot"), 100)
        .expect("fixture project insertion");
    let summary:ThreadSummary=serde_json::from_value(json!({"id":"side","projectId":project.id,"title":"Side","agent":agent,"model":null,"permissionMode":"default","via":"nexus","status":"idle","costUsd":0.,"nexusSessions":[],"createdAt":100,"updatedAt":100,"archived":false,"sideChat":true,"sourceThreadId":"parent"})).expect("valid fixture thread summary");
    store
        .insert_thread(&ThreadRecord {
            summary,
            native_id: "native".into(),
            native_started: false,
            scope: "scope-a".into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("fixture thread insertion");
    let owner = Arc::new(Owner {
        identity: Mutex::new("person-a".into()),
        ..Owner::default()
    });
    let wb = Workbench::new(
        store,
        owner.clone(),
        Config {
            scope: "scope-a".into(),
            ..Config::default()
        },
    )
    .expect("fixture workbench initialization");
    let live = producer();
    wb.inner
        .live
        .lock()
        .expect("fixture live-producer registry")
        .insert("side".into(), live.clone());
    (wb, owner, live)
}
impl Workbench {
    fn partial_delta(&self, thread: &str, live: &Live, id: &str, parent: Option<&str>, text: &str) {
        self.reply_delta(thread, live, (id.into(), parent.map(str::to_owned)), text);
    }
}

mod producer;

fn text(id: &str) -> WbEvent {
    WbEvent::Text {
        id: id.into(),
        parent: None,
        text: "complete".into(),
    }
}

#[tokio::test(start_paused = true)]
async fn a_steered_turn_cannot_flush_its_draft_after_completion() {
    let (wb, owner, live) = fixture();
    let delta = |id: &str, parent: Option<&str>| Out::Delta {
        id: id.into(),
        parent: parent.map(str::to_string),
        text: "Some unfinished text".into(),
    };
    wb.handle("side", &live, delta("abandoned", None))
        .expect("initial stream");
    let seq = wb
        .send_logged(
            "side",
            "Follow up",
            vec![],
            None,
            true,
            crate::SendContext {
                queued: true,
                ..Default::default()
            },
        )
        .await
        .expect("queue follow-up")
        .expect("queued row");
    wb.queue_steer("side", seq).expect("send queued follow-up now");
    wb.handle(
        "side",
        &live,
        Out::Taken {
            texts: vec!["Follow up".into()],
        },
    )
    .expect("agent takes the steer");
    wb.handle("side", &live, delta("abandoned", Some("task")))
        .expect("concurrent child stream");
    wb.handle("side", &live, Out::Event(text("answer")))
        .expect("final answer lands");
    wb.handle(
        "side",
        &live,
        Out::Result {
            total_cost_usd: None,
            duration_ms: 0,
            error: None,
            interrupted: false,
            context_window: None,
        },
    )
    .expect("turn completes");

    let saved = wb.reader().events_after("side", 0).expect("saved transcript");
    assert!(
        saved
            .iter()
            .any(|stored| matches!(stored.event, WbEvent::Read { seq: read } if read == seq))
    );
    let saved_texts: Vec<_> = saved
        .iter()
        .filter_map(|stored| match &stored.event {
            WbEvent::Text { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(saved_texts, ["answer"]);

    // Run the timer's work at its deadline without waiting for wall time.
    owner
        .locked_delta_producer
        .set(Arc::downgrade(&live))
        .expect("one timer producer");
    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);

    let emitted = owner.emitted.lock().expect("fixture emissions");
    let end = emitted
        .iter()
        .position(|emit| {
            matches!(emit,
                Emit::Event(stored) if matches!(stored.event, WbEvent::TurnEnd { .. })
            )
        })
        .expect("live turn end");
    let late: Vec<_> = emitted[end + 1..]
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.parent.as_deref())),
            _ => None,
        })
        .collect();
    assert_eq!(late, [("abandoned", Some("task"))]);
    assert!(!emitted[..end].iter().any(|emit| matches!(emit,
        Emit::Delta(delta) if delta.id == "abandoned" && delta.parent.is_none()
    )));
}
#[tokio::test(start_paused = true)]
async fn withdrawal_clears_one_published_draft_and_its_pending_flush() {
    let (wb, owner, live) = fixture();
    owner
        .locked_delta_producer
        .set(Arc::downgrade(&live))
        .expect("one timer producer");
    for (id, parent, text) in [
        ("same-id", None, "First paragraph.\n\nHeld tail"),
        ("same-id", Some("child"), "Child draft"),
        ("another", None, "Another lead draft"),
    ] {
        wb.handle(
            "side",
            &live,
            Out::Delta {
                id: id.into(),
                parent: parent.map(str::to_owned),
                text: text.into(),
            },
        )
        .expect("stream draft");
    }
    let before = wb.thread_stream("side", 0).expect("initial snapshot");
    assert_eq!(before.messages.len(), 3);

    wb.handle(
        "side",
        &live,
        Out::WithdrawDraft {
            id: "same-id".into(),
            parent: None,
        },
    )
    .expect("withdraw only the lead item");
    let after = wb.thread_stream("side", 0).expect("snapshot after withdrawal");
    assert!(after.revision > before.revision);
    assert_eq!(after.through_seq, before.through_seq);
    let remaining: Vec<_> = after
        .messages
        .iter()
        .map(|draft| (draft.id.as_str(), draft.parent.as_deref()))
        .collect();
    assert_eq!(remaining, [("same-id", Some("child")), ("another", None)]);

    wb.flush_due_replies("side", &live, Instant::now() + crate::reply_stream::IDLE_FLUSH);
    let emitted = owner.emitted.lock().expect("fixture emissions");
    let mut target = Vec::new();
    let mut others = Vec::new();
    for emit in emitted.iter() {
        if let Emit::Delta(delta) = emit {
            if delta.id == "same-id" && delta.parent.is_none() {
                target.push((delta.text.as_str(), delta.offset));
            } else {
                others.push(delta.text.as_str());
            }
        }
    }
    assert_eq!(target, [("First paragraph.\n\n", None), ("", None)]);
    others.sort_unstable();
    assert_eq!(others, ["Another lead draft", "Child draft"]);
}

#[test]
fn a_task_end_flushes_only_its_held_reply() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(crate::reply_stream::ReplyStreaming::Whole);
    for parent in ["child", "other"] {
        wb.handle(
            "side",
            &live,
            Out::Delta {
                id: "same-id".into(),
                parent: Some(parent.into()),
                text: parent.into(),
            },
        )
        .expect("hold the child reply");
    }
    let task = |status| {
        Out::Event(
            serde_json::from_value(json!({
                "kind": "task", "taskId": "task", "toolUseId": "child", "taskType": "local_agent",
                "status": status, "description": ""
            }))
            .expect("task event"),
        )
    };
    wb.handle("side", &live, task("running")).expect("task progress");
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .all(|emit| !matches!(emit, Emit::Delta(_)))
    );

    wb.handle("side", &live, task("completed")).expect("task completes");
    let emitted = owner.emitted.lock().expect("fixture emissions");
    let flushed: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.parent.as_deref(), delta.text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(flushed, [(Some("child"), "child")]);
}

#[test]
fn coherent_snapshot_survives_log_reads_and_final_text_removes_exact_partial() {
    let (wb, _, live) = fixture();
    // Full cumulative text is kept even inside the ordinary50ms sent-delta throttle.
    live.state().last_delta.insert(
        Some("child".into()),
        Instant::now() + std::time::Duration::from_secs(60),
    );
    wb.handle(
        "side",
        &live,
        Out::Delta {
            id: "m".into(),
            parent: Some("child".into()),
            text: "Hé😀".into(),
        },
    )
    .expect("child delta handled before throttle");
    wb.partial_delta("side", &live, "main", None, "main partial");
    assert!(crate::api::COMMANDS.contains(&"wb_thread_stream"));
    let snapshot = wb.thread_stream("side", 0).expect("initial coherent stream snapshot");
    assert_eq!(snapshot.messages.len(), 2);
    wb.events("side", 0).expect("durable event read");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("logical snapshot after durable read")
            .messages,
        snapshot.messages
    );
    let final_row = wb
        .append_from("side", &live, text("main"))
        .expect("main final text appended");
    let snapshot = wb.thread_stream("side", 0).expect("snapshot after main final text");
    assert_eq!(snapshot.through_seq, final_row.seq);
    assert!(
        snapshot
            .events
            .iter()
            .any(|event| matches!(&event.event,WbEvent::Text{id,..} if id=="main"))
    );
    assert!(snapshot.messages.iter().all(|message| message.id != "main"));
    assert_eq!(snapshot.messages[0].parent.as_deref(), Some("child"));
    wb.partial_delta("side", &live, "main", None, "late same message");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after late finalized delta")
            .messages
            .iter()
            .all(|message| message.id != "main")
    );
    let wire = serde_json::to_string(&snapshot).expect("snapshot serializes without credentials");
    assert!(!wire.contains("person-a") && !wire.contains("scope-a"));
    assert!(live.state().nexus_session.is_none()); // plan/no Nexus session ID does not prevent a run incarnation.
}
#[test]
fn restart_calls_release_the_registry_when_live_state_is_held() {
    let (wb, _, live) = fixture();
    let state = live.state();
    let store = wb.store();
    let (result, complete) = mpsc::channel();

    let restart = wb.clone();
    let worker = std::thread::spawn(move || {
        result
            .send((
                restart.reserve_update_restart(),
                restart.update_restart_sessions(),
                restart.reserve_confirmed_update_restart(&[]),
            ))
            .expect("return restart results");
    });

    let while_contended = complete.recv_timeout(Duration::from_secs(5));
    let append_can_take_registry = wb.inner.live.try_lock().is_ok();
    let reserved_while_contended = wb.inner.update_restart.load(Ordering::SeqCst);
    // Release the locks before joining so a blocking regression fails instead of hanging the test.
    drop(store);
    drop(state);
    worker.join().expect("restart worker returns");

    let (idle, preview, confirmed) = while_contended.expect("restart calls return while the session state is held");
    assert!(
        append_can_take_registry,
        "an append holding the store can take the registry"
    );
    assert!(!reserved_while_contended);
    let retry = "A session is changing. Wait a moment, then try restarting again.";
    assert_eq!(idle.expect_err("idle reservation refuses contention"), retry);
    assert_eq!(preview.expect_err("preview refuses contention"), retry);
    assert_eq!(confirmed.expect_err("confirmed reservation refuses contention"), retry);

    let sessions = wb.update_restart_sessions().expect("preview after contention");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "side");
    assert_eq!(
        wb.reserve_confirmed_update_restart(&sessions)
            .expect("reserve after contention"),
        sessions
    );
    wb.cancel_update_restart();
    live.state().initialized = true;
    wb.reserve_update_restart().expect("reserve once the session is idle");
}

#[test]
fn old_producer_delta_and_final_event_cannot_mutate_replacement_cut() {
    let (wb, _, old) = fixture();
    wb.partial_delta("side", &old, "m", None, "old");
    let old_incarnation = wb.thread_stream("side", 0).expect("old producer snapshot").incarnation;
    let fresh = producer();
    wb.inner
        .live
        .lock()
        .expect("replacement producer registry")
        .insert("side".into(), fresh.clone());
    wb.partial_delta("side", &fresh, "m", None, "current");
    wb.partial_delta("side", &old, "m", None, "old late delta");
    assert!(wb.append_from("side", &old, text("m")).is_err());
    wb.handle("side", &old, Out::Event(text("m")))
        .expect("retired producer output ignored");
    let cut = wb.thread_stream("side", 0).expect("replacement coherent snapshot");
    assert_ne!(cut.incarnation, old_incarnation);
    assert_eq!(cut.messages[0].text, "current");
    assert!(cut.events.is_empty());
}
#[test]
fn frozen_identity_scope_and_cursor_are_checked_by_the_owner() {
    let (wb, owner, live) = fixture();
    wb.partial_delta("side", &live, "m", None, "private");
    *owner.identity.lock().expect("fixture identity revocation lock") = "person-b".into();
    assert!(wb.thread_stream("side", 0).is_err());
    *owner.identity.lock().expect("fixture identity restoration lock") = "person-a".into();
    wb.set_scope("scope-b");
    assert!(wb.thread_stream("side", 0).is_err());
    wb.set_scope("scope-a");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("authorized snapshot after scope restoration")
            .messages[0]
            .text,
        "private"
    );
    assert!(wb.thread_stream("side", -1).is_err());
    assert!(wb.thread_stream("side", 99).is_err());
}
#[test]
fn interrupt_then_new_turn_on_same_producer_resumes_partials() {
    let (wb, _, live) = fixture();
    live.state().spawned = true;
    wb.partial_delta("side", &live, "old", None, "before stop");
    wb.interrupt("side").expect("fixture interrupt succeeds");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after interrupt")
            .messages
            .is_empty()
    );
    // An interactive process can remain alive after an interrupt. The next authorized turn starts
    // on its first delta, which must survive the TurnStart/reset boundary in the real handler.
    live.state().stop = None;
    wb.person_turn_begins("side");
    wb.handle(
        "side",
        &live,
        Out::Delta {
            id: "next".into(),
            parent: None,
            text: "next partial".into(),
        },
    )
    .expect("first resumed delta handled");
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("first resumed partial snapshot")
            .messages[0]
            .text,
        "next partial"
    );
    wb.append_from(
        "side",
        &live,
        WbEvent::TurnEnd {
            turn_id: "next-turn".into(),
            status: TurnStatus::Interrupted,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        },
    )
    .expect("resumed turn final event appended");
    assert!(
        wb.thread_stream("side", 0)
            .expect("snapshot after resumed turn completion")
            .messages
            .is_empty()
    );
}
#[test]
fn catchup_is_incremental_and_withholds_partials_until_all_completions_are_read() {
    let (wb, _, live) = fixture();
    for _ in 0..260 {
        wb.append_from("side", &live, WbEvent::notice("row"))
            .expect("catchup notice appended");
    }
    wb.partial_delta("side", &live, "m", None, "current");
    let first = wb.thread_stream("side", 0).expect("first bounded catchup snapshot");
    assert!(first.more);
    assert_eq!(first.events.len(), 256);
    assert!(first.messages.is_empty());
    let next = wb
        .thread_stream("side", first.events.last().expect("first catchup page has events").seq)
        .expect("remaining catchup snapshot");
    assert!(!next.more);
    assert_eq!(next.events.len(), 4);
    assert_eq!(next.messages[0].text, "current");
}
#[tokio::test]
async fn retired_finish_still_disposes_its_own_session_without_publishing_over_replacement() {
    let (wb, owner, old) = fixture();
    old.state().nexus_session = Some("old-run-session".into());
    let fresh = producer();
    wb.inner
        .live
        .lock()
        .expect("replacement producer registry")
        .insert("side".into(), fresh.clone());
    wb.partial_delta("side", &fresh, "m", None, "new");
    wb.finish("side", &old, (0, None), Instant::now()).await;
    assert_eq!(
        &*owner.ended.lock().expect("ended-session receipt lock"),
        &["old-run-session"]
    );
    assert!(Arc::ptr_eq(
        &wb.live("side").expect("replacement producer remains registered"),
        &fresh
    ));
    assert_eq!(
        wb.thread_stream("side", 0)
            .expect("replacement snapshot after retired cleanup")
            .messages[0]
            .text,
        "new"
    );
}
#[test]
fn logical_partial_has_a_bounded_size_and_keeps_subagents_separate() {
    let mut partial = Partial::default();
    partial.delta("m", None, "main");
    partial.delta("m", Some("child"), "child");
    assert_eq!(partial.messages.len(), 2);
    partial.event(&text("m"));
    assert_eq!(partial.messages.len(), 1);
    partial.delta("huge", None, &"x".repeat(1024 * 1024 + 1));
    assert_eq!(partial.messages.len(), 1);
    partial.event(&serde_json::from_value::<WbEvent>(json!({"kind":"task","taskId":"t","toolUseId":"child","taskType":"local_agent","status":"completed","description":""})).expect("valid completed subagent task event"));
    assert!(partial.messages.is_empty());
}

#[test]
fn turn_start_preserves_snapshot_drafts_and_final_text_blocks_only_its_item() {
    let mut partial = Partial::default();
    partial.delta("active", None, "lead draft");
    partial.delta("active", Some("child"), "child draft");
    partial.event(&WbEvent::TurnStart { turn_id: "next".into() });
    assert_eq!(partial.messages.len(), 2);

    partial.event(&text("unseen"));
    partial.delta("unseen", None, "late");
    partial.delta("unseen", Some("child"), "same id from child");
    assert_eq!(
        partial
            .messages
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>(),
        ["lead draft", "child draft", "same id from child"]
    );
}

#[test]
fn finalized_overflow_stays_durable_only_for_the_rest_of_that_run() {
    let mut partial = Partial::default();
    for n in 0..4097 {
        partial.event(&text(&format!("m-{n}")));
    }
    assert!(partial.overflow);
    assert!(partial.finalized.is_empty());
    partial.event(&WbEvent::TurnStart { turn_id: "next".into() });
    partial.delta("m-0", None, "late finalized output");
    assert!(partial.messages.is_empty());
}

#[test]
fn concurrent_final_append_and_snapshot_never_describe_finalized_text_as_live() {
    let (wb, _, live) = fixture();
    for n in 0..32 {
        let id = format!("m-{n}");
        wb.partial_delta("side", &live, &id, None, "partial");
        let snapshot = std::thread::scope(|scope| {
            let final_row = scope.spawn(|| wb.append_from("side", &live, text(&id)).expect("append final text"));
            let read = scope.spawn(|| wb.thread_stream("side", 0).expect("concurrent coherent snapshot"));
            let snapshot = read.join().expect("snapshot reader thread completes");
            final_row.join().expect("final append thread completes");
            snapshot
        });
        let completed = snapshot
            .events
            .iter()
            .any(|row| matches!(&row.event,WbEvent::Text{id:done,..} if done==&id));
        if completed {
            assert!(snapshot.messages.iter().all(|message| message.id != id));
        }
    }
}

fn stream_word_reply(wb: &Workbench, live: &Live, text: &str) {
    wb.handle(
        "side",
        live,
        Out::Delta {
            id: "reply".into(),
            parent: None,
            text: text.into(),
        },
    )
    .expect("streamed reply");
}

#[test]
fn a_throttled_word_keeps_its_reconnect_resend() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(crate::reply_stream::ReplyStreaming::Word);
    stream_word_reply(&wb, &live, "One");
    wb.events("side", 0).expect("reload the transcript");
    owner.emitted.lock().expect("fixture emissions").clear();

    let deadline = Instant::now() + std::time::Duration::from_secs(60);
    live.state().last_delta.insert(None, deadline);
    stream_word_reply(&wb, &live, "One more");
    assert!(
        !owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .any(|emit| matches!(emit, Emit::Delta(_)))
    );
    wb.flush_due_replies("side", &live, deadline);
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .iter()
            .any(|emit| matches!(
                emit, Emit::Delta(delta) if delta.id == "reply" && delta.text == "One more" && delta.offset.is_none()
            ))
    );
}

#[test]
fn a_published_word_satisfies_its_reconnect_resend() {
    let (wb, owner, live) = fixture();
    wb.set_reply_streaming(crate::reply_stream::ReplyStreaming::Word);
    stream_word_reply(&wb, &live, "One");
    wb.events("side", 0).expect("reload the transcript");
    owner.emitted.lock().expect("fixture emissions").clear();

    live.state().last_delta.remove(&None);
    stream_word_reply(&wb, &live, "One more");
    assert_eq!(live.state().replies.next_due(), None);
    let emitted = owner.emitted.lock().expect("fixture emissions");
    let deltas: Vec<_> = emitted
        .iter()
        .filter_map(|emit| match emit {
            Emit::Delta(delta) => Some((delta.id.as_str(), delta.text.as_str(), delta.offset)),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, [("reply", "One more", None)]);
}

#[path = "service_page_tests.rs"]
mod service_page;

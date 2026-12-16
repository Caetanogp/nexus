use std::sync::Arc;

use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::driver::{Out, Protocol, Say};
use crate::event::{ThreadStatus, ThreadSummary, TurnStatus, Usage};
use crate::store::{Store, ThreadRecord};
use crate::test_live::test_live;
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, StartTurn, StopReason};

struct Quiet;

impl Host for Quiet {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        Box::pin(async { Err("test host refused a fresh launch".into()) })
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

impl Protocol for Quiet {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }

    fn say(&mut self, say: Say) -> Vec<Out> {
        assert!(matches!(say, Say::User { .. }));
        vec![]
    }

    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}

fn fixture() -> (Workbench, Arc<Live>) {
    let store = Store::in_memory().expect("store");
    let project = store.add_project(&std::env::temp_dir(), 1).expect("project");
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": "t", "projectId": project.id, "title": "Run it", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("summary");
    store
        .insert_thread(&ThreadRecord {
            summary,
            native_id: "native-t".into(),
            native_started: false,
            scope: "scope-a".into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("session");
    let config = Config {
        scope: "scope-a".into(),
        ..Config::default()
    };
    let workbench = Workbench::new(store, Arc::new(Quiet), config).expect("workbench");
    let (live, _input) = test_live(Quiet);
    workbench
        .inner
        .live
        .lock()
        .expect("live registry")
        .insert("t".into(), live.clone());
    (workbench, live)
}

fn user_input(text: &str) -> Say {
    Say::User {
        text: text.into(),
        images: vec![],
    }
}

fn result() -> Out {
    Out::Result {
        total_cost_usd: Some(0.01),
        duration_ms: 1,
        error: None,
        interrupted: false,
        context_window: None,
    }
}

#[tokio::test]
async fn a_reaped_run_drains_its_result_without_opening_the_queued_turn() {
    let (workbench, live) = fixture();
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
        assert!(!state.has_open_turn());
    }
    workbench.begin_turn("t", &live, false, None, true).expect("start turn");
    assert!(live.state().has_open_turn());
    workbench.queue("t", "queued message").await.expect("queue message");
    let seq = live
        .state()
        .turns
        .back()
        .and_then(|turn| turn.seq)
        .expect("queued sequence");

    // The reader has reaped the child, but the child's last result is still in stdout.
    live.mark_reaped();
    assert!(
        !workbench
            .begin_turn("t", &live, true, Some((user_input("late"), seq)), true)
            .expect("check admission")
    );
    assert!(workbench.steer_notice("t", "late notice").is_err());
    workbench.handle("t", &live, result()).expect("drain result");
    {
        let mut state = live.state();
        assert_eq!(state.turns.len(), 1);
        assert!(!state.has_open_turn());
        // A held input remains unopened even before the queue's paused flag changes.
        state.paused = false;
        assert!(!state.has_open_turn());
        state.paused = true;
    }
    workbench.queue_hold("t", seq, false).expect("release rewrite");
    assert!(workbench.queue_steer("t", seq).is_err());
    assert!(!live.state().has_open_turn());

    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let events = workbench.events("t", 0).expect("events");
    let lifecycle: Vec<_> = events
        .into_iter()
        .filter_map(|stored| match stored.event {
            WbEvent::TurnStart { .. } => Some("start".to_string()),
            WbEvent::TurnEnd {
                status: TurnStatus::Completed,
                ..
            } => Some("completed".to_string()),
            WbEvent::TurnEnd { status, .. } => Some(format!("{status:?}")),
            WbEvent::Notice { text } | WbEvent::Error { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        lifecycle,
        [
            "start",
            "completed",
            "The agent stopped before it read your last message. Send it again to continue."
        ]
    );
    assert_eq!(
        workbench.record("t").expect("session").summary.status,
        ThreadStatus::Idle
    );
}

#[tokio::test]
async fn stopping_before_the_launch_opens_a_turn_keeps_the_prompt_unread() {
    let (workbench, live) = fixture();
    workbench.stop_live(&live, StopReason::Stop, None);
    assert!(
        workbench
            .begin_turn("t", &live, false, Some((user_input("first"), 1)), true)
            .expect("record the launch turn")
    );
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let events = workbench.events("t", 0).expect("events");
    assert!(
        matches!(
            &events[..],
            [
                crate::event::StoredEvent { event: WbEvent::TurnStart { turn_id: start }, .. },
                crate::event::StoredEvent { event: WbEvent::TurnEnd { turn_id: end, status: TurnStatus::Interrupted, .. }, .. },
                crate::event::StoredEvent { event: WbEvent::Notice { text }, .. }
            ] if start == end && text == "The agent stopped before it read your last message. Send it again to continue."
        ),
        "{events:#?}"
    );
}

#[tokio::test]
async fn a_result_during_cleanup_does_not_close_a_turn_again() {
    let (workbench, live) = fixture();
    // Cleanup has taken the last turn and still owns the registered run while it writes the final events.
    live.state().done = true;
    workbench.handle("t", &live, result()).expect("late result");
    assert!(workbench.events("t", 0).expect("events").is_empty());
}

#[tokio::test]
async fn a_linked_message_waits_for_a_retiring_run_and_attempts_a_fresh_launch() {
    let (workbench, live) = fixture();
    live.mark_reaped();
    let record = workbench.record("t").expect("session");
    let retiring = workbench.clone();
    let finished = tokio::spawn(async move { retiring.finish("t", &live, (0, None), Instant::now()).await });
    let started = workbench
        .start(record, user_input("linked message"), 1, StartTurn::Linked, 0, None)
        .await
        .expect("wait for the reaped run");
    finished.await.expect("cleanup");
    assert!(!started, "the test host refused the fresh launch");
    let events = workbench.events("t", 0).expect("events");
    assert!(
        events.iter().any(|event| matches!(
            &event.event,
            WbEvent::Error { text, .. } if text == "test host refused a fresh launch"
        )),
        "{events:#?}"
    );
}

#[tokio::test]
async fn a_retry_that_cannot_launch_reports_the_original_prompt_unread() {
    let (workbench, live) = fixture();
    let say = user_input("the unread prompt");
    live.state().resend = crate::resume_recovery::Resend::keep(
        crate::event::SessionAgent::Claude,
        true,
        Some(say.clone()),
        1,
        StartTurn::Person,
    );
    assert!(
        workbench
            .begin_turn("t", &live, false, Some((say, 1)), true)
            .expect("begin resume")
    );
    {
        let mut state = live.state();
        assert!(
            state
                .turns
                .front()
                .is_some_and(|turn| turn.phase == crate::TurnPhase::Active)
        );
        assert!(state.unsent.is_empty());
        state.spawned = true;
    }
    live.mark_reaped();

    // The failed resume consumed the line but exited before initialization.
    workbench.finish("t", &live, (1, None), Instant::now()).await;
    let events = workbench.events("t", 0).expect("events");
    assert!(events.iter().any(|event| matches!(
        &event.event,
        WbEvent::Notice { text } if text == "The agent could not start, so it did not read your last message. Send it again to continue."
    )), "{events:#?}");
}

use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::driver::{Out, Protocol, Say};
use crate::event::{ThreadStatus, ThreadSummary, TurnStatus, Usage};
use crate::store::{Store, ThreadRecord};
use crate::test_live::test_live;
use crate::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, StartTurn, StopReason};

type BeforeFailedLaunch = Box<dyn FnOnce(&LaunchRequest) + Send>;
type DuringStarting = Box<dyn FnOnce() + Send>;

struct CallGate {
    entered: tokio::sync::oneshot::Sender<()>,
    release: tokio::sync::oneshot::Receiver<()>,
}

impl CallGate {
    async fn wait(self) {
        self.entered.send(()).expect("test still waiting");
        let _ = self.release.await;
    }
}

#[derive(Default)]
struct Quiet {
    before_failed_launch: Mutex<Option<BeforeFailedLaunch>>,
    during_starting: Mutex<Option<DuringStarting>>,
    launch_gate: Mutex<Option<CallGate>>,
    ended_gate: Mutex<Option<CallGate>>,
}

impl Host for Quiet {
    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        if let Some(before_failure) = self.before_failed_launch.lock().expect("launch hook").take() {
            before_failure(&request);
        }
        let gate = self.launch_gate.lock().expect("launch gate").take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.wait().await;
            }
            Err("test host refused a fresh launch".into())
        })
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        let gate = self.ended_gate.lock().expect("ended gate").take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.wait().await;
            }
            true
        })
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, event: Emit) {
        if matches!(event, Emit::Thread(summary) if summary.status == ThreadStatus::Starting)
            && let Some(during_starting) = self.during_starting.lock().expect("starting hook").take()
        {
            during_starting();
        }
    }
}

impl Protocol for Quiet {
    fn open(&mut self) -> Vec<Out> {
        vec![]
    }

    fn say_with_seq(&mut self, say: Say, _seq: Option<i64>) -> Vec<Out> {
        assert!(matches!(say, Say::User { .. }));
        vec![]
    }

    fn read(&mut self, _: &str) -> Vec<Out> {
        vec![]
    }
}

fn fixture() -> (Workbench, Arc<Live>) {
    fixture_with(Store::in_memory().expect("store"), Arc::new(Quiet::default()))
}

fn fixture_with(store: Store, host: Arc<Quiet>) -> (Workbench, Arc<Live>) {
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
    let workbench = Workbench::new(store, host, config).expect("workbench");
    let (live, _input) = test_live(Quiet::default());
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
    workbench
        .begin_turn(
            "t",
            &live,
            false,
            None,
            true,
            crate::steered_notices::TurnCause::Ordinary,
        )
        .expect("start turn");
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
            .begin_turn(
                "t",
                &live,
                true,
                Some((user_input("late"), seq)),
                true,
                crate::steered_notices::TurnCause::Ordinary
            )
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
            WbEvent::Notice { text, .. } | WbEvent::Error { text, .. } => Some(text),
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
            .begin_turn(
                "t",
                &live,
                false,
                Some((user_input("first"), 1)),
                true,
                crate::steered_notices::TurnCause::Ordinary
            )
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
                crate::event::StoredEvent { event: WbEvent::Notice { text, .. }, .. }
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
    let finished = nexus_task::spawn(async move { retiring.finish("t", &live, (0, None), Instant::now()).await });
    let started = workbench
        .start(record, user_input("linked message"), 1, StartTurn::LINKED, 0, None)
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
        StartTurn::PERSON,
    );
    assert!(
        workbench
            .begin_turn(
                "t",
                &live,
                false,
                Some((say, 1)),
                true,
                crate::steered_notices::TurnCause::Ordinary
            )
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
        WbEvent::Notice { text, .. } if text == "The agent could not start, so it did not read your last message. Send it again to continue."
    )), "{events:#?}");
}

fn queue_inbox_message(workbench: &Workbench) -> i64 {
    let now = crate::now_ms();
    workbench
        .store()
        .inbox_insert(&crate::store::NewInbox {
            thread_id: "t",
            sender_id: "sender",
            sender_title: "Sender",
            relation: crate::event::InboxRelation::Peer,
            body: "linked message",
            idem_key: None,
            created_at: now,
            expires_at: now + 60_000,
            counted: false,
            next_turn_only: false,
        })
        .expect("queue inbox message")
}

async fn checkpoint_held_inbox() -> (Workbench, Arc<Live>, tokio::sync::watch::Sender<bool>, i64, i64) {
    let (workbench, live) = fixture();
    let (hold, id, seq) = hold_inbox_at_checkpoint(&workbench, &live).await;
    (workbench, live, hold, id, seq)
}

async fn hold_inbox_at_checkpoint(workbench: &Workbench, live: &Live) -> (tokio::sync::watch::Sender<bool>, i64, i64) {
    let (hold, checkpoint) = tokio::sync::watch::channel(false);
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
        state.checkpoint = Some(checkpoint);
    }
    let id = queue_inbox_message(workbench);
    assert_eq!(workbench.pump_inbox("t").await.expect("pump inbox"), [id]);
    let carrier = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(carrier.state, crate::event::InboxStatus::Delivered);
    assert!(
        live.state()
            .turns
            .front()
            .is_some_and(|turn| turn.phase == crate::TurnPhase::Waiting)
    );
    (hold, id, carrier.delivered_seq.expect("carrier seq"))
}

#[tokio::test]
async fn quitting_before_checkpoint_delivery_restores_the_inbox_message() {
    let (workbench, live, _hold, id, seq) = checkpoint_held_inbox().await;
    live.state().stop = Some(StopReason::Quit);
    workbench.finish("t", &live, (0, None), Instant::now()).await;

    let message = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(message.state, crate::event::InboxStatus::Pending);
    assert_eq!(message.delivered_seq, None);
    let events = workbench.events("t", 0).expect("events");
    assert_eq!(
        events
            .iter()
            .filter(|stored| stored.event == WbEvent::QueueCancel { seq })
            .count(),
        1
    );
}

#[tokio::test]
async fn quitting_counts_only_the_persons_steer_on_a_waiting_linked_turn() {
    let (workbench, live, _hold, _, _) = checkpoint_held_inbox().await;
    workbench
        .send("t", "my follow-up")
        .await
        .expect("steer the linked turn");
    assert!(live.state().turns.front().is_some_and(|turn| turn.person));
    live.state().stop = Some(StopReason::Quit);
    workbench.finish("t", &live, (0, None), Instant::now()).await;

    let notices: Vec<_> = workbench
        .events("t", 0)
        .expect("events")
        .into_iter()
        .filter_map(|stored| match stored.event {
            WbEvent::Notice { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        ["The agent stopped before it read your last message. Send it again to continue."]
    );
}

#[tokio::test]
async fn an_approval_on_a_reaped_run_is_done_and_stays_pending_for_cleanup() {
    let (workbench, live) = fixture();
    live.state().pending.insert(
        "approval".into(),
        crate::Asked {
            tool: "Bash".into(),
            input: json!({}),
            owner: None,
            tool_use_id: None,
            at: 0,
        },
    );
    live.mark_reaped();
    assert_eq!(
        workbench.answer_approval("t", "approval", crate::event::Decision::Allow, None, None, None),
        Ok(())
    );
    assert!(live.state().pending.contains_key("approval"));
    assert!(workbench.events("t", 0).expect("events").is_empty());
}

#[tokio::test]
async fn a_reaped_run_asks_nothing_and_its_task_stop_is_done() {
    let (workbench, live) = fixture();
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
    }
    live.mark_reaped();
    // The task ended with its agent: nothing is left to stop, and nothing is asked.
    assert_eq!(workbench.task_stop("t", "task").await, Ok(()));
    assert!(live.state().task_asks.is_empty());
}

#[tokio::test]
async fn a_reaped_run_leaves_model_changes_for_the_next_launch() {
    let (workbench, live) = fixture();
    live.mark_reaped();
    let model = Some("test-model".to_string());
    assert!(
        !workbench
            .tell_change("t", &live, crate::Change::Model(model.clone()), |request| Say::Model {
                request,
                model
            })
            .expect("check the live change")
    );
    assert!(live.state().changes.is_empty());
}

#[tokio::test]
async fn quitting_after_the_carrier_was_sent_keeps_the_inbox_message_delivered() {
    let (workbench, live, hold, id, seq) = checkpoint_held_inbox().await;
    hold.send(true).expect("release checkpoint");
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while live
            .state()
            .turns
            .front()
            .is_some_and(|turn| turn.phase == crate::TurnPhase::Waiting)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("send the linked prompt");
    live.state().stop = Some(StopReason::Quit);
    workbench.finish("t", &live, (0, None), Instant::now()).await;

    let message = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(message.state, crate::event::InboxStatus::Delivered);
    assert_eq!(message.delivered_seq, Some(seq));
}

mod shutdown;

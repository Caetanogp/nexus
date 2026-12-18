//! The turn Claude Code owes after a background sub-agent ends is given up at [`OWED_GRACE`], on time: the session
//! stops showing as at work in the background then, not at the next minute's sweep.

use std::sync::Mutex;

use futures::future::BoxFuture;
use serde_json::json;

use super::*;
use crate::driver::{Out, Protocol};
use crate::event::Usage;
use crate::store::Store;
use crate::test_live::test_live;
use crate::{Config, Host, Launch, LaunchRequest, ProcessEnd};

/// Keeps each session summary the workbench sends.
#[derive(Default)]
struct Shown(Mutex<Vec<ThreadSummary>>);

impl Host for Shown {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { panic!("no agent starts here") })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, emit: Emit) {
        if let Emit::Thread(thread) = emit {
            self.0.lock().expect("shown").push(*thread);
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

/// A workbench with an idle Claude Code session `t`, its agent running.
fn fixture() -> (Workbench, Arc<Shown>, Arc<Live>) {
    let store = Store::in_memory().expect("a store");
    let project = store.add_project(&std::env::temp_dir(), 1).expect("a project");
    let summary: ThreadSummary = serde_json::from_value(json!({
        "id": "t", "projectId": project.id, "title": "Run it", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
    }))
    .expect("a summary");
    store
        .insert_thread(&ThreadRecord {
            summary,
            native_id: "native-t".into(),
            native_started: false,
            scope: "scope".into(),
            fork_from: None,
            seed: None,
            automatic_title: false,
            delivered_seq: 0,
            halt: None,
        })
        .expect("a session");
    let shown = Arc::new(Shown::default());
    let wb = Workbench::new(
        store,
        shown.clone(),
        Config {
            scope: "scope".into(),
            ..Config::default()
        },
    )
    .expect("a workbench");
    let (live, _input) = test_live(Silent);
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("t".into(), live.clone());
    (wb, shown, live)
}

fn last_in_background(shown: &Shown) -> bool {
    shown
        .0
        .lock()
        .expect("shown")
        .iter()
        .rev()
        .find(|thread| thread.id == "t")
        .expect("t was shown")
        .in_background
}

#[tokio::test(start_paused = true)]
async fn an_owed_turn_that_never_comes_ends_at_the_grace() {
    let (wb, shown, live) = fixture();
    wb.agent_task_ended("t", &live);
    assert_eq!(live.state().owed, 1);
    assert!(last_in_background(&shown), "it owes a turn: it still works");

    // A second sub-agent ends half way: the turn owed now ends a full grace after it.
    tokio::time::sleep(OWED_GRACE / 2).await;
    wb.agent_task_ended("t", &live);
    tokio::time::sleep(OWED_GRACE / 2 + Duration::from_millis(10)).await;
    assert_eq!(live.state().owed, 2, "the first end's grace was renewed");

    tokio::time::sleep(OWED_GRACE / 2).await;
    assert_eq!(live.state().owed, 0);
    assert!(!last_in_background(&shown), "the app is told at once");
}

#[tokio::test(start_paused = true)]
async fn a_notice_deadline_releases_the_persons_parked_prompt_without_a_sweep() {
    let (wb, _, live) = fixture();
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
        state.steered_notices.push(
            "unanswered notice".into(),
            crate::steered_notices::NoticeKind::Watch,
            None,
            Some("previous turn".into()),
            tokio::time::Instant::now().into_std(),
        );
        state.steered_notices.sent("unanswered notice");
    }
    wb.arm_notice_expiry("t", &live);
    let text = "Question from the person";
    let row = wb
        .append(
            "t",
            WbEvent::User {
                text: text.into(),
                images: vec![],
                from: None,
                inbox_ids: vec![],
            },
        )
        .expect("log the person's message");
    assert!(
        wb.begin_turn(
            "t",
            &live,
            true,
            Some((
                Say::User {
                    text: text.into(),
                    images: vec![]
                },
                row.seq
            )),
            true,
            crate::steered_notices::TurnCause::Ordinary,
        )
        .expect("accept the person's message")
    );
    tokio::time::sleep(OWED_GRACE - Duration::from_secs(1)).await;
    assert!(live.state().paused, "the notice still holds the prompt");
    assert!(live.state().turns.front().is_some_and(|turn| turn.held.is_some()));

    tokio::time::sleep(Duration::from_secs(2)).await;
    let state = live.state();
    assert!(!state.paused);
    assert!(state.turns.front().is_some_and(|turn| turn.held.is_none()));
    assert!(!state.steered_notices.holds());
}

#[tokio::test]
async fn a_wait_from_an_old_run_cannot_authorize_a_result_read() {
    let (wb, _, old_run) = fixture();
    let mut parent = wb.reader().thread("t").expect("read parent").expect("parent");
    parent.summary.orchestration = true;
    wb.store().save_thread(&parent).expect("save parent");
    let mut child = parent;
    child.summary.id = "child".into();
    child.summary.parent_thread_id = Some("t".into());
    child.native_id = "native-child".into();
    wb.store().insert_thread(&child).expect("save child");
    let answer = "&".repeat(2_000);
    let turn_id = "turn".to_owned();
    for event in [
        WbEvent::User {
            text: "Do the work".into(),
            images: vec![],
            from: Some(Sender::Session {
                thread_id: "t".into(),
                title: "Parent".into(),
            }),
            inbox_ids: vec![],
        },
        WbEvent::TurnStart {
            turn_id: turn_id.clone(),
        },
        WbEvent::Text {
            id: "answer".into(),
            text: answer.clone(),
            parent: None,
        },
        WbEvent::TurnEnd {
            turn_id,
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 0,
            error: None,
            cursor: None,
        },
    ] {
        wb.append("child", event).expect("child event");
    }
    let end = wb.last_end("child").expect("read end").expect("turn end");
    let view = wb.view(child).expect("child view");
    let result = wb.result_of(&view, &end, Some("t")).expect("result");
    wb.links().slots.insert(
        "t".into(),
        Slot {
            id: 1,
            run: Arc::downgrade(&old_run),
            receipt: "r_1".into(),
            covered: vec!["child".into()],
            open: false,
            results: vec![result.result.clone()],
            setup_authority: None,
            used: 0,
            notify: Arc::new(Notify::new()),
        },
    );
    let read = || wb.read_session_result("t", "child", end.seq, 0);
    assert_eq!(read().expect("current wait").text, answer);

    // Model a wait inserted by a request that resumed after its run was unregistered.
    let (new_run, _input) = test_live(Silent);
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("t".into(), new_run.clone());
    assert_eq!(read().expect_err("stale wait").code, OrchCode::BadInput);
    wb.links().slots.get_mut("t").expect("slot").run = Arc::downgrade(&new_run);
    assert_eq!(read().expect("replacement run's wait").text, answer);
    wb.links().slots.get_mut("t").expect("slot").run = Arc::downgrade(&old_run);

    let batch = wb
        .append(
            "t",
            WbEvent::User {
                text: batch_text(&[result.result]),
                images: vec![],
                from: Some(Sender::Session {
                    thread_id: "child".into(),
                    title: "Child".into(),
                }),
                inbox_ids: vec![],
            },
        )
        .expect("log a delivered batch");
    wb.append("t", WbEvent::Read { seq: batch.seq }).expect("log the read");
    assert_eq!(read().expect("kept delivery").text, answer);
}

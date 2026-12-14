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
    fn say(&mut self, _: Say) -> Vec<Out> {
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

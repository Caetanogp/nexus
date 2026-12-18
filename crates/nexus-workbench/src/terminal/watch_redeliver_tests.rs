//! A watch notice whose hold expires unread goes again as a turn of its own, and is given up after
//! [`RESENDS`] tries.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::json;

use super::{RESENDS, unread_notice};
use crate::driver::{Out, Protocol, Say};
use crate::event::{NoticeKind as RowKind, ThreadSummary, Usage, WatchEnd, WatchNotice, WbEvent};
use crate::linked::results::OWED_GRACE;
use crate::steered_notices::NoticeKind;
use crate::store::{Store, ThreadRecord};
use crate::test_live::test_live;
use crate::{Config, Emit, Host, Launch, LaunchRequest, Live, ProcessEnd, Workbench};

const NOTICE: &str =
    "The watched command \"cargo test\" (cmd-1) exited with code 0. Read its output with terminal_read.";

/// What [`NOTICE`]'s row says of the command.
fn watch() -> WatchNotice {
    WatchNotice {
        id: "cmd-1".into(),
        name: "cargo test".into(),
        end: WatchEnd::Exited(0),
        delivered: true,
    }
}

struct Quiet;

impl Host for Quiet {
    fn launch(&self, _: LaunchRequest) -> BoxFuture<'static, crate::Result<Launch>> {
        Box::pin(async { panic!("no agent starts here") })
    }
    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }
    fn emit(&self, _: Emit) {}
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

/// An idle Claude Code session `t` whose agent runs, with a watch notice steered into a turn that already ended.
fn fixture() -> (Workbench, Arc<Live>) {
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
    let config = Config {
        scope: "scope".into(),
        ..Config::default()
    };
    let wb = Workbench::new(store, Arc::new(Quiet), config).expect("a workbench");
    let (live, _input) = test_live(Silent);
    wb.inner
        .live
        .lock()
        .expect("live registry")
        .insert("t".into(), live.clone());
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
        let now = tokio::time::Instant::now().into_std();
        state.steered_notices.push(
            NOTICE.into(),
            NoticeKind::Watch,
            Some(RowKind::Watch(watch())),
            Some("ended turn".into()),
            now,
        );
        state.steered_notices.sent(NOTICE);
    }
    (wb, live)
}

fn notices(wb: &Workbench) -> Vec<WbEvent> {
    wb.events("t", 0)
        .expect("events")
        .into_iter()
        .filter(|stored| matches!(stored.event, WbEvent::Notice { .. }))
        .map(|stored| stored.event)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn an_unread_watch_notice_goes_again_as_a_turn_of_its_own() {
    let (wb, live) = fixture();
    wb.arm_notice_expiry("t", &live);
    tokio::time::sleep(OWED_GRACE - Duration::from_secs(1)).await;
    assert!(
        live.state().turns.is_empty(),
        "the hold still waits for the agent to read it"
    );

    tokio::time::sleep(Duration::from_secs(2)).await;
    let state = live.state();
    let turn = state.turns.front().expect("the notice opened a turn");
    assert!(
        turn.watch_turn,
        "it answers the watched command, as the first notice would have"
    );
    drop(state);
    assert_eq!(
        notices(&wb),
        [RowKind::Watch(watch()).notice(NOTICE)],
        "the notice is logged with its kind when it goes again"
    );
}

#[tokio::test(start_paused = true)]
async fn a_notice_sent_again_too_often_is_given_up_and_said() {
    let (wb, live) = fixture();
    for _ in 0..RESENDS {
        live.state().steered_notices.resend(NOTICE);
    }
    wb.arm_notice_expiry("t", &live);
    tokio::time::sleep(OWED_GRACE + Duration::from_secs(1)).await;
    assert!(live.state().turns.is_empty(), "no fourth try");
    let unread = unread_notice(&watch());
    assert_eq!(notices(&wb), std::slice::from_ref(&unread));
    let Some(RowKind::Watch(row)) = unread.notice_kind() else {
        panic!("not a watch row: {unread:?}");
    };
    assert_eq!((row.id.as_str(), row.delivered), ("cmd-1", false));
}

#[tokio::test(start_paused = true)]
async fn a_run_at_work_keeps_the_lost_notice_until_it_is_idle() {
    let (wb, live) = fixture();
    live.state().spawned = false;
    wb.arm_notice_expiry("t", &live);
    tokio::time::sleep(OWED_GRACE + Duration::from_secs(1)).await;
    assert!(live.state().steered_notices.has_lost());
    assert!(notices(&wb).is_empty());

    live.state().spawned = true;
    wb.redeliver_lost_notices("t", &live);
    assert!(!live.state().turns.is_empty());
    assert!(!live.state().steered_notices.has_lost());
}

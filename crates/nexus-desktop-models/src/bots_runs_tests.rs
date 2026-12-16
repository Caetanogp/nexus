//! What each run in a bot's chat did: its session's events from Gateway's history, and Stop. Shares `bots_tests.rs`'s
//! fake Gateway.

use gpui_kit::TestAppContext;
use nexus_client::error::CoreError;
use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::{Value, json};

use super::*;
use crate::bots::chat::FOLLOW_EVERY;
use crate::bots::runs::{Closed, READ_AT_OPEN, RunLog, can_stop};

const SESSIONS: &str = "/v1/bots/bot_a/sessions";
const SESSION: &str = "/v1/bots/bot_a/sessions/bss_1";
const CS: &str = "cs_0123456789abcdef0123456789abcdef01234567";
const RUN_SESSION: &str = "/v1/sessions/cs_0123456789abcdef0123456789abcdef01234567";
const EVENTS: &str = "/v1/cloud/machines/cm_1/history/t_1/events";

/// Run `id` in `status`, with its own session `CS` when `session` says so.
fn card(id: &str, status: &str, session: bool) -> Value {
    let sessions = if session {
        json!([{ "id": CS, "role": "run", "attempt": 1 }])
    } else {
        json!([])
    };
    json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z",
        "message": "check CI", "botSessionId": "bss_1", "sessions": sessions
    })
}

fn opened(cx: &mut TestAppContext, cards: Vec<Value>) -> Fixture {
    let f = fixture(cx);
    f.enter("acme", cx);
    f.gateway.answer("/v1/bots", Ok(listed()));
    cx.run_until_parked();
    f.bots.update(cx, |bots, cx| bots.open_chat("bot_a", cx));
    f.gateway
        .answer(SESSIONS, Ok(json!({ "id": "bss_1", "botId": "bot_a" })));
    cx.run_until_parked();
    f.gateway
        .answer(SESSION, Ok(json!({ "session": { "id": "bss_1" }, "runs": cards })));
    cx.run_until_parked();
    f
}

fn run_session(thread: bool) -> Value {
    let mut session = json!({ "id": CS, "state": "running", "machine": { "id": "cm_1" } });
    if thread {
        session["threadId"] = json!("t_1");
    }
    session
}

fn events(after: i64) -> String {
    format!("{EVENTS}?after={after}&limit=500")
}

/// A history page with `events` from `first`, numbered in order.
fn page(first: i64, events: &[WbEvent]) -> Value {
    let events: Vec<Value> = events
        .iter()
        .enumerate()
        .map(|(at, event)| {
            let seq = first + at as i64;
            json!({ "seq": seq, "at": seq * 1000, "body": serde_json::to_string(event).unwrap_or_default() })
        })
        .collect();
    let last = first + events.len() as i64 - 1;
    json!({ "enabled": true, "firstSeq": 1, "lastSeq": last, "events": events })
}

fn text(words: &str) -> WbEvent {
    WbEvent::Text {
        id: "m1".into(),
        text: words.into(),
        parent: None,
    }
}

fn turn_end() -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "u1".into(),
        status: TurnStatus::Completed,
        cost_usd: None,
        duration_ms: 1000,
        error: None,
        cursor: None,
    }
}

fn log(f: &Fixture, cx: &mut TestAppContext, run: &str) -> RunLog {
    f.bots.read_with(cx, |bots, _| bots.run_log(run).clone())
}

fn follow(f: &Fixture, cx: &mut TestAppContext) {
    f.bots.update(cx, |bots, cx| bots.follow_runs("bot_a", cx));
    cx.run_until_parked();
}

fn refused(status: u16) -> nexus_client::Result<Value> {
    Err(CoreError {
        status,
        message: "no".into(),
        code: None,
        interval: None,
        details: None,
    }
    .into())
}

#[gpui_kit::test]
fn a_finished_run_is_read_from_history_once_and_never_wakes_its_machine(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", true)]);
    follow(&f, cx);
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Reading);
    f.gateway.answer(RUN_SESSION, Ok(run_session(true)));
    cx.run_until_parked();
    f.gateway
        .answer(&events(0), Ok(page(1, &[text("All green."), turn_end()])));
    cx.run_until_parked();
    let RunLog::Read(read) = log(&f, cx, "brun_1") else {
        panic!("the run is read");
    };
    assert_eq!(read.session, CS);
    assert!(read.started);
    assert_eq!(read.events.len(), 2);
    // Its turn ended: nothing reads it again, and following again asks for nothing.
    cx.executor().advance_clock(FOLLOW_EVERY * 2);
    follow(&f, cx);
    let asked = f.gateway.paths();
    assert_eq!(asked.iter().filter(|path| path.starts_with(EVENTS)).count(), 1);
    assert!(
        asked.iter().all(|path| !path.contains("/wake")),
        "reading history never wakes the machine"
    );
}

#[gpui_kit::test]
fn a_session_the_person_may_not_read_closes_the_run(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", true)]);
    follow(&f, cx);
    f.gateway.answer(RUN_SESSION, refused(404));
    cx.run_until_parked();
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Closed(Closed::Refused));
    follow(&f, cx);
    assert_eq!(
        f.gateway.paths().iter().filter(|path| *path == RUN_SESSION).count(),
        1,
        "a closed run is not asked for again"
    );
}

#[gpui_kit::test]
fn a_session_whose_machine_keeps_no_history_closes_the_run_as_history_off(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", true)]);
    follow(&f, cx);
    f.gateway.answer(RUN_SESSION, Ok(run_session(true)));
    cx.run_until_parked();
    f.gateway
        .answer(&events(0), Ok(json!({ "enabled": false, "events": [] })));
    cx.run_until_parked();
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Closed(Closed::HistoryOff));
}

#[gpui_kit::test]
fn a_live_run_is_followed_and_stops_only_once_its_agent_started(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "running", true)]);
    follow(&f, cx);
    // The machine is still starting: no thread yet, so no Stop.
    f.gateway.answer(RUN_SESSION, Ok(run_session(false)));
    cx.run_until_parked();
    let stoppable = |f: &Fixture, cx: &mut TestAppContext| {
        f.bots.read_with(cx, |bots, _| {
            let chat = bots.chat("bot_a").ready().expect("the chat");
            can_stop(&chat.cards[0], bots.run_log("brun_1"))
        })
    };
    assert!(!stoppable(&f, cx));
    f.bots.update(cx, |bots, cx| bots.stop_run("bot_a", "brun_1", cx));
    assert!(
        !f.gateway.paths().iter().any(|path| path.ends_with("/stop")),
        "no stop before the agent started"
    );
    // The next read finds its thread and its first events.
    cx.executor().advance_clock(FOLLOW_EVERY);
    cx.run_until_parked();
    f.gateway.answer(RUN_SESSION, Ok(run_session(true)));
    cx.run_until_parked();
    f.gateway.answer(&events(0), Ok(page(1, &[text("Looking.")])));
    cx.run_until_parked();
    assert!(stoppable(&f, cx));
    f.bots.update(cx, |bots, cx| bots.stop_run("bot_a", "brun_1", cx));
    let stop = format!("{RUN_SESSION}/stop");
    assert!(f.gateway.paths().contains(&stop));
    f.bots
        .read_with(cx, |bots, _| assert_eq!(bots.stopping("brun_1"), &WriteState::Sending));
    f.gateway.answer(&stop, offline());
    cx.run_until_parked();
    f.bots.read_with(cx, |bots, _| {
        assert!(matches!(bots.stopping("brun_1"), WriteState::Failed(_)))
    });
    // It keeps following while it runs, from the last event held.
    cx.executor().advance_clock(FOLLOW_EVERY);
    cx.run_until_parked();
    f.gateway.answer(&events(1), Ok(page(2, &[text("Done.")])));
    cx.run_until_parked();
    assert_eq!(log(&f, cx, "brun_1").events().len(), 2);
}

#[gpui_kit::test]
fn an_older_run_is_read_only_when_asked(cx: &mut TestAppContext) {
    let cards: Vec<Value> = (0..=READ_AT_OPEN)
        .map(|at| card(&format!("brun_{at}"), "done", true))
        .collect();
    let oldest = format!("brun_{READ_AT_OPEN}");
    let f = opened(cx, cards);
    follow(&f, cx);
    assert_eq!(log(&f, cx, "brun_0"), RunLog::Reading);
    assert_eq!(log(&f, cx, &oldest), RunLog::Unread);
    f.bots.update(cx, |bots, cx| bots.read_run("bot_a", &oldest, cx));
    assert_eq!(log(&f, cx, &oldest), RunLog::Reading);
}

#[gpui_kit::test]
fn a_run_with_no_session_is_left_unread(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "queued", false)]);
    follow(&f, cx);
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Unread);
    assert!(!f.gateway.paths().contains(&RUN_SESSION.to_string()));
}

#[gpui_kit::test]
fn a_failed_read_of_an_ended_run_waits_for_the_person(cx: &mut TestAppContext) {
    let f = opened(cx, vec![card("brun_1", "done", true)]);
    // The page follows the chat's runs each time the chat changes, a failed read included.
    let _page = cx.update(|cx| {
        cx.subscribe(&f.bots, |bots, event: &BotsEvent, cx| {
            if let BotsEvent::Chat(id) = event {
                let id = id.clone();
                bots.update(cx, |bots, cx| bots.follow_runs(&id, cx));
            }
        })
    });
    let asked = |f: &Fixture| f.gateway.paths().iter().filter(|path| *path == RUN_SESSION).count();
    follow(&f, cx);
    f.gateway.answer(RUN_SESSION, offline());
    cx.run_until_parked();
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Failed);
    assert_eq!(asked(&f), 1, "the chat does not ask again by itself");
    f.bots.update(cx, |bots, cx| bots.read_run("bot_a", "brun_1", cx));
    assert_eq!(log(&f, cx, "brun_1"), RunLog::Reading);
    cx.run_until_parked();
    assert_eq!(asked(&f), 2, "the person asked again");
}

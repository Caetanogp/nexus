//! The bot page's chat is the session's transcript: each run's message, its session's rows, and its foot.

use std::rc::Rc;

use gpui_kit::TestAppContext;
use nexus_desktop_composer::transcript::TranscriptHost;
use nexus_desktop_models::code_blocks::Block;
use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::{Value, json};

use super::super::fixture::{self, Gateway, bot, draw, open_on};

const CS: &str = "cs_0123456789abcdef0123456789abcdef01234567";
const RUN_SESSION: &str = "/v1/sessions/cs_0123456789abcdef0123456789abcdef01234567";
const EVENTS: &str = "/v1/cloud/machines/cm_1/history/t_1/events?after=0&limit=500";

/// A model picked while a run works: the run keeps its model, and a line under it says what the next runs use.
#[gpui_kit::test]
fn a_pick_while_a_run_works_marks_where_the_next_runs_change(cx: &mut TestAppContext) {
    let cards = vec![fixture::card("brun_1", "running", Some("check CI"))];
    let (_, gateway, cx) = fixture::linked(cx, bot(None), cards);
    let mut sonnet = bot(None);
    sonnet["model"] = json!("claude-sonnet-5-5");
    gateway.set("/v1/bots/bot_a", sonnet);
    assert!(cx.debug_bounds("bot-model-mark").is_none(), "no mark before a pick");
    fixture::click(cx, "bot-model-chip");
    fixture::click(cx, "launch-row-1");
    let mark = cx.debug_bounds("bot-model-mark").expect("the mark shows");
    let live = cx.debug_bounds("bot-live-line").expect("the run still works");
    assert!(mark.top() >= live.bottom(), "the mark sits under the run at work");
}

/// Run `id` with its own session `CS`.
fn card(id: &str, status: &str, message: &str, outcome: Option<&str>) -> Value {
    json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z",
        "startedAt": "2026-12-12T12:00:05Z", "message": message, "outcomeLine": outcome,
        "botSessionId": "bss_1", "sessions": [{ "id": CS, "role": "run", "attempt": 1 }]
    })
}

fn body(event: WbEvent) -> String {
    serde_json::to_string(&event).unwrap_or_default()
}

/// A gateway whose run session `CS` has `events` in its history.
fn with_history(events: Vec<WbEvent>) -> Rc<Gateway> {
    let gateway = Rc::new(Gateway::default());
    gateway.set(
        RUN_SESSION,
        json!({ "id": CS, "state": "running", "threadId": "t_1", "machine": { "id": "cm_1" } }),
    );
    let events: Vec<Value> = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| json!({ "seq": at + 1, "at": at * 1000, "body": body(event) }))
        .collect();
    let last = events.len();
    gateway.set(
        EVENTS,
        json!({ "enabled": true, "firstSeq": 1, "lastSeq": last, "events": events }),
    );
    gateway
}

fn prompt() -> WbEvent {
    WbEvent::User {
        text: "You are Shepherd, a bot. The person wrote: check CI".into(),
        images: Vec::new(),
        from: None,
        inbox_ids: Vec::new(),
    }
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
        duration_ms: 4000,
        error: None,
        cursor: None,
    }
}

#[gpui_kit::test]
fn a_finished_run_is_the_persons_message_then_its_sessions_rows_and_no_more(cx: &mut TestAppContext) {
    let gateway = with_history(vec![prompt(), text("All green."), turn_end()]);
    let cards = vec![card("brun_1", "done", "check CI", Some("CI is green."))];
    let (page, _, cx) = open_on(cx, gateway, bot(None), cards);
    let blocks = page.read_with(cx, |page, _| page.blocks().to_vec());
    let user: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(user, ["check CI"], "the prompt Gateway put together does not show");
    assert!(blocks.contains(&Block::Text("All green.".into())));
    assert!(blocks.iter().any(|block| matches!(block, Block::Turn { .. })));
    // Its answer is the end: no state, no outcome line that would say it twice.
    assert!(cx.debug_bounds("bot-run-foot-brun_1").is_none());
    assert!(cx.debug_bounds("bot-live-line").is_none());
    assert!(cx.debug_bounds("user-read").is_some(), "the message has its checks");
    assert!(cx.debug_bounds("bot-chat-stop").is_none(), "a finished run has no Stop");
}

#[gpui_kit::test]
fn a_run_the_person_may_not_read_shows_its_outcome_line(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.refuse(RUN_SESSION, 404);
    let cards = vec![card("brun_1", "done", "check CI", Some("CI is green."))];
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), cards);
    // The run is its message alone, with its foot under it.
    let answer = page.read_with(cx, |page, cx| page.foot_at(0, cx).and_then(|foot| foot.answer));
    assert_eq!(answer.as_deref(), Some("CI is green."));
    assert!(
        !gateway.paths().iter().any(|path| path.contains("/history/")),
        "no history is asked for a session Gateway refused"
    );
    // Gateway does not say why: the generic line, and no button that would ask again.
    assert_eq!(
        closed(&page, cx, 0).as_deref(),
        Some("You can't open this run's steps.")
    );
    assert!(cx.debug_bounds("bot-run-closed").is_some());
    assert!(cx.debug_bounds("bot-run-show").is_none());
}

/// The reason line under the foot whose run ends at row `ix`.
fn closed(page: &gpui_kit::Entity<super::BotPage>, cx: &mut gpui_kit::VisualTestContext, ix: usize) -> Option<String> {
    page.read_with(cx, |page, cx| page.foot_at(ix, cx).and_then(|foot| foot.closed))
}

#[gpui_kit::test]
fn a_company_bots_run_says_only_its_owner_sees_the_steps(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.refuse(RUN_SESSION, 403);
    let mut company = bot(None);
    company["ownerKind"] = json!("company");
    let cards = vec![card("brun_1", "done", "check CI", Some("CI is green."))];
    let (page, _, cx) = open_on(cx, gateway, company, cards);
    assert_eq!(
        closed(&page, cx, 0).as_deref(),
        Some("Acme's bot did this run. Only its owner sees the steps.")
    );
}

#[gpui_kit::test]
fn a_run_whose_history_is_off_says_its_steps_were_not_kept(cx: &mut TestAppContext) {
    let gateway = with_history(Vec::new());
    gateway.set(EVENTS, json!({ "enabled": false, "events": [] }));
    let cards = vec![card("brun_1", "done", "check CI", Some("CI is green."))];
    let (page, _, cx) = open_on(cx, gateway, bot(None), cards);
    assert_eq!(
        closed(&page, cx, 0).as_deref(),
        Some("History is off on this bot's machine, so its steps were not kept.")
    );
}

#[gpui_kit::test]
fn a_live_run_the_person_may_not_read_has_no_stop(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    gateway.refuse(RUN_SESSION, 404);
    let cards = vec![card("brun_1", "running", "check CI", None)];
    let (page, _, cx) = open_on(cx, gateway, bot(None), cards);
    assert_eq!(
        closed(&page, cx, 0).as_deref(),
        Some("You can't open this run's steps. Its answer shows here when it ends.")
    );
    assert!(cx.debug_bounds("bot-chat-stop").is_none(), "Stop needs the session");
}

#[gpui_kit::test]
fn an_older_run_gateway_refuses_loses_its_button_and_says_why(cx: &mut TestAppContext) {
    let gateway = with_history(vec![prompt(), text("Old news."), turn_end()]);
    let cards: Vec<Value> = (0..=nexus_desktop_models::bots::runs::READ_AT_OPEN)
        .map(|at| card(&format!("brun_{at}"), "done", "check CI", None))
        .collect();
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), cards);
    page.update(cx, |page, _| {
        page.transcript.list().list.scroll_to(gpui_kit::ListOffset {
            item_ix: 0,
            offset_in_item: gpui_kit::px(0.),
        })
    });
    draw(cx);
    gateway.refuse(RUN_SESSION, 403);
    let show = cx.debug_bounds("bot-run-show").expect("Show this run");
    cx.simulate_click(show.center(), Default::default());
    draw(cx);
    let oldest = format!("brun_{}", nexus_desktop_models::bots::runs::READ_AT_OPEN);
    let refused = page.read_with(cx, |page, _| page.transcript.asked.get(&oldest).copied());
    assert!(
        matches!(refused, Some(Some(_))),
        "the chat saw the refusal it asked for"
    );
    assert_eq!(
        closed(&page, cx, 0).as_deref(),
        Some("You can't open this run's steps.")
    );
    assert!(
        cx.debug_bounds("bot-run-show").is_none(),
        "the button does not come back"
    );
}

#[gpui_kit::test]
fn stop_shows_while_the_agent_works_and_stops_its_session(cx: &mut TestAppContext) {
    let gateway = with_history(vec![prompt(), text("Looking.")]);
    let stop = format!("{RUN_SESSION}/stop");
    gateway.set(&stop, json!({ "ok": true }));
    let cards = vec![card("brun_1", "running", "check CI", None)];
    let (_, gateway, cx) = open_on(cx, gateway, bot(None), cards);
    let button = cx
        .debug_bounds("bot-chat-stop")
        .expect("Stop shows while the agent works");
    cx.simulate_click(button.center(), Default::default());
    draw(cx);
    assert!(gateway.paths().contains(&stop));
}

#[gpui_kit::test]
fn an_older_run_is_shown_when_asked(cx: &mut TestAppContext) {
    let gateway = with_history(vec![prompt(), text("Old news."), turn_end()]);
    let cards: Vec<Value> = (0..=nexus_desktop_models::bots::runs::READ_AT_OPEN)
        .map(|at| card(&format!("brun_{at}"), "done", "check CI", None))
        .collect();
    let (page, gateway, cx) = open_on(cx, gateway, bot(None), cards);
    let reads = |gateway: &Gateway| gateway.paths().iter().filter(|path| *path == RUN_SESSION).count();
    let before = reads(&gateway);
    // The oldest run is at the top: its foot offers to show it.
    page.update(cx, |page, _| {
        page.transcript.list().list.scroll_to(gpui_kit::ListOffset {
            item_ix: 0,
            offset_in_item: gpui_kit::px(0.),
        })
    });
    draw(cx);
    let show = cx.debug_bounds("bot-run-show").expect("Show this run");
    cx.simulate_click(show.center(), Default::default());
    draw(cx);
    assert_eq!(reads(&gateway), before + 1);
}

#[gpui_kit::test]
fn a_message_the_bot_takes_next_starts_in_the_chat(cx: &mut TestAppContext) {
    let gateway = Rc::new(Gateway::default());
    let mut next = card("brun_1", "queued", "check CI", None);
    next["startedAt"] = json!(null);
    next["queuedAt"] = json!(chrono::Utc::now().to_rfc3339());
    let (page, _, cx) = open_on(cx, gateway, bot(None), vec![next]);
    assert!(cx.debug_bounds("bot-live-line").is_some(), "Starting…");
    let live = page.read_with(cx, |page, cx| page.live(cx).map(|live| live.starting));
    assert_eq!(live, Some(true));
    assert!(cx.debug_bounds("bot-run-note").is_none());
}

#[gpui_kit::test]
fn the_live_line_says_starting_until_the_agent_reads_the_message(cx: &mut TestAppContext) {
    for (events, starting) in [(vec![prompt()], true), (vec![prompt(), text("Looking.")], false)] {
        let gateway = with_history(events);
        let cards = vec![card("brun_1", "running", "check CI", None)];
        let (page, _, cx) = open_on(cx, gateway, bot(None), cards);
        let live = page.read_with(cx, |page, cx| page.live(cx).map(|live| live.starting));
        assert_eq!(live, Some(starting));
    }
}

#[gpui_kit::test]
fn send_again_sends_the_failed_runs_message(cx: &mut TestAppContext) {
    let gateway = with_history(vec![prompt()]);
    let cards = vec![card("brun_1", "failed", "check CI", None)];
    let (_, gateway, cx) = open_on(cx, gateway, bot(None), cards);
    gateway.set(
        super::super::fixture::MESSAGES,
        card("brun_2", "queued", "check CI", None),
    );
    let again = cx.debug_bounds("bot-run-send-again").expect("Send again");
    cx.simulate_click(again.center(), Default::default());
    draw(cx);
    assert_eq!(gateway.messages(), ["check CI"]);
}

#[gpui_kit::test]
fn a_run_the_person_stopped_has_no_trouble_note(cx: &mut TestAppContext) {
    let mut end = turn_end();
    if let WbEvent::TurnEnd { status, .. } = &mut end {
        *status = TurnStatus::Interrupted;
    }
    let gateway = with_history(vec![prompt(), text("Looking."), end]);
    let cards = vec![card("brun_1", "failed", "check CI", None)];
    let (_, _, cx) = open_on(cx, gateway, bot(None), cards);
    assert!(cx.debug_bounds("bot-run-note").is_none(), "its turn says Stopped");
}

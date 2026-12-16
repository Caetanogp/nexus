use std::collections::HashMap;

use nexus_client::bot_sessions::{RunCard, read_card};
use nexus_desktop_models::bots::runs::{RunEvents, RunLog};
use nexus_desktop_models::code_blocks::Block;
use nexus_workbench::event::{TurnStatus, WbEvent};
use serde_json::json;

use super::{TRIGGERED, chat_blocks};

fn card(id: &str, status: &str, message: Option<&str>) -> RunCard {
    read_card(&json!({
        "id": id, "botId": "bot_a", "status": status, "queuedAt": "2026-12-12T12:00:00Z", "message": message,
        "botSessionId": "bss_1", "sessions": []
    }))
    .expect("a card")
}

fn user(text: &str) -> WbEvent {
    WbEvent::User {
        text: text.into(),
        images: Vec::new(),
        from: None,
        inbox_ids: Vec::new(),
    }
}

fn text(words: &str) -> WbEvent {
    WbEvent::Text {
        id: words.into(),
        text: words.into(),
        parent: None,
    }
}

fn turn_end() -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "u".into(),
        status: TurnStatus::Completed,
        cost_usd: None,
        duration_ms: 1000,
        error: None,
        cursor: None,
    }
}

fn read(events: Vec<Option<WbEvent>>) -> RunLog {
    RunLog::Read(RunEvents {
        session: "cs_1".into(),
        started: true,
        events: events
            .into_iter()
            .enumerate()
            .map(|(at, event)| (at as i64 + 1, at as i64 * 1000, event))
            .collect(),
    })
}

fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::User { text, .. } => Some(format!("you: {text}")),
            Block::Text(text) => Some(text.clone()),
            Block::Notice(text) => Some(format!("notice: {text}")),
            Block::Omitted => Some("omitted".into()),
            _ => None,
        })
        .collect()
}

#[test]
fn runs_read_oldest_first_with_the_persons_message_in_place_of_the_prompt() {
    let cards = vec![
        card("brun_2", "running", Some("and now?")),
        card("brun_1", "done", Some("check CI")),
    ];
    let logs = HashMap::from([
        (
            "brun_1".to_string(),
            read(vec![
                Some(user("You are Shepherd. check CI")),
                Some(text("All green.")),
                Some(turn_end()),
            ]),
        ),
        (
            "brun_2".to_string(),
            read(vec![Some(user("You are Shepherd. and now?")), Some(text("Looking."))]),
        ),
    ]);
    let unread = RunLog::Unread;
    let chat = chat_blocks(&cards, |run| logs.get(run).unwrap_or(&unread));
    assert_eq!(
        texts(&chat.blocks),
        ["you: check CI", "All green.", "you: and now?", "Looking."]
    );
    let runs: Vec<(&str, bool)> = chat
        .segments
        .iter()
        .map(|segment| (segment.run.as_str(), segment.live))
        .collect();
    assert_eq!(runs, [("brun_1", false), ("brun_2", true)]);
    let first = &chat.segments[0];
    assert!(
        matches!(chat.blocks[first.last], Block::Turn { .. }),
        "the foot goes under the run's last row"
    );
    assert_eq!(chat.segments[1].first, first.last + 1);
    assert_eq!(
        chat.foot(first.last).map(|segment| segment.run.as_str()),
        Some("brun_1")
    );
    assert_eq!(
        chat.segment(first.last + 1).map(|segment| segment.run.as_str()),
        Some("brun_2")
    );
}

#[test]
fn a_triggered_run_says_so_and_a_run_not_read_is_its_message_alone() {
    let cards = vec![card("brun_2", "queued", Some("later")), card("brun_1", "done", None)];
    let unread = RunLog::Unread;
    let chat = chat_blocks(&cards, |_| &unread);
    assert_eq!(
        texts(&chat.blocks),
        [format!("notice: {TRIGGERED}"), "you: later".into()]
    );
    assert_eq!(
        chat.segments.iter().map(|segment| segment.last).collect::<Vec<_>>(),
        [0, 1]
    );
}

#[test]
fn an_event_gateway_did_not_keep_holds_its_place_and_runs_never_share_a_number() {
    let cards = vec![card("brun_2", "done", Some("b")), card("brun_1", "done", Some("a"))];
    let log = read(vec![Some(user("prompt")), None, Some(text("Kept."))]);
    let chat = chat_blocks(&cards, |_| &log);
    assert_eq!(
        texts(&chat.blocks),
        ["you: a", "omitted", "Kept.", "you: b", "omitted", "Kept."]
    );
    let seqs: Vec<i64> = chat
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::User { seq, .. } => Some(*seq),
            _ => None,
        })
        .collect();
    assert_eq!(seqs.len(), 2);
    assert_ne!(seqs[0], seqs[1]);
}

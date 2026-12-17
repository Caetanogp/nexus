use nexus_workbench::event::{SessionConnection, TurnStatus, Via, WbEvent};

use crate::code::{Block, blocks};

fn on(account: Option<&str>, via: Via) -> WbEvent {
    WbEvent::Connection {
        connection: Box::new(SessionConnection {
            via: Some(via),
            selected_account: account.map(String::from),
            ..SessionConnection::default()
        }),
    }
}

fn plan(account: Option<&str>) -> WbEvent {
    on(account, Via::Subscription)
}

fn said(text: &str) -> WbEvent {
    WbEvent::User {
        text: text.into(),
        images: Vec::new(),
        from: None,
        inbox_ids: Vec::new(),
    }
}

fn notice(text: &str) -> WbEvent {
    WbEvent::Notice { text: text.into() }
}

/// A turn: message `text`, then what its processes reported, and its end.
fn turn(text: &str, then: Vec<WbEvent>) -> Vec<WbEvent> {
    let end = WbEvent::TurnEnd {
        turn_id: "t".into(),
        status: TurnStatus::Completed,
        cost_usd: None,
        duration_ms: 1,
        error: None,
        cursor: None,
    };
    let start = WbEvent::TurnStart { turn_id: "t".into() };
    [vec![said(text), start], then, vec![end]].concat()
}

/// The moves and notices the transcript shows, in order, with the messages between them.
fn lines(turns: Vec<Vec<WbEvent>>) -> Vec<String> {
    blocks((1..).zip(turns.concat()))
        .into_iter()
        .filter_map(|block| match block {
            Block::User { text, .. } => Some(text),
            Block::Notice(text) => Some(format!("notice: {text}")),
            Block::AccountMove { account, name } => Some(format!("move: {account:?} {name:?}")),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pick_while_the_machine_slept_is_marked_at_its_turn() {
    // No process ran when the account was picked, so the workbench wrote no line.
    let shown = lines(vec![
        turn("one", vec![plan(None), plan(None)]),
        turn("two", vec![plan(Some("c_1"))]),
        turn("three", vec![plan(Some("c_1"))]),
        turn("four", vec![plan(None)]),
    ]);
    assert_eq!(
        shown,
        [
            "one",
            "two",
            "move: Some(\"c_1\") None",
            "three",
            "four",
            "move: None None"
        ]
    );
}

#[test]
fn the_workbenchs_line_for_a_pick_gives_way_to_the_move_and_lends_it_the_email() {
    let shown = lines(vec![
        turn("one", vec![plan(None)]),
        vec![notice("Moved to ana@personal.dev's Claude plan.")],
        turn("two", vec![plan(Some("a_1"))]),
        vec![notice("Moved to another Claude account's Claude plan.")],
        turn("three", vec![plan(Some("c_1"))]),
    ]);
    assert_eq!(
        shown,
        [
            "one",
            "two",
            "move: Some(\"a_1\") Some(\"ana@personal.dev\")",
            "three",
            "move: Some(\"c_1\") None",
        ]
    );
}

#[test]
fn a_pick_whose_agent_never_started_keeps_the_workbenchs_line() {
    let line = "Moved to ana@personal.dev's Claude plan.";
    let shown = lines(vec![
        turn("one", vec![plan(None)]),
        vec![notice(line)],
        turn("two", vec![]),
    ]);
    assert_eq!(
        shown,
        ["one", "notice: Moved to ana@personal.dev's Claude plan.", "two"]
    );
}

#[test]
fn a_move_near_a_limit_keeps_its_reason_and_gets_no_second_line() {
    let line = "Running on ana@personal.dev's Claude plan: ana@acme.dev has used 92% of its session or weekly limit.";
    let shown = lines(vec![
        turn("one", vec![plan(None)]),
        turn("two", vec![notice(line), plan(Some("a_1"))]),
    ]);
    assert_eq!(shown, ["one".to_string(), "two".into(), format!("notice: {line}")]);
}

#[test]
fn a_process_nexus_pays_for_is_no_account_move() {
    let shown = lines(vec![vec![plan(Some("a_1")), on(None, Via::Nexus), plan(Some("a_1"))]]);
    assert!(shown.is_empty(), "{shown:?}");
}

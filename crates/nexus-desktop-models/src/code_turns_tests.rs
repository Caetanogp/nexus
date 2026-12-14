use super::{EditCall, edit_calls, restored_draft, turn_answer, turn_of};
use crate::code_blocks::Block;
use nexus_workbench::event::TurnStatus;

fn user(seq: i64, text: &str) -> Block {
    Block::User {
        seq,
        at: 0,
        text: text.into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: Vec::new(),
    }
}

fn turn_end(seq: i64) -> Block {
    Block::Turn {
        seq,
        at: 0,
        status: TurnStatus::Completed,
        duration_ms: 1000,
        cost_usd: None,
        tokens: 0,
        model: None,
        agent: None,
        reverted: false,
    }
}

#[test]
fn every_row_of_an_answer_hovers_its_turn() {
    let blocks = vec![
        user(1, "first"),
        Block::Text("answer".into()),
        turn_end(2),
        user(3, "second"),
        Block::Text("still working".into()),
    ];
    assert_eq!(turn_of(&blocks, 0), None);
    assert_eq!(turn_of(&blocks, 1), Some(2));
    assert_eq!(turn_of(&blocks, 2), Some(2));
    assert_eq!(turn_of(&blocks, 3), None);
    assert_eq!(turn_of(&blocks, 4), None);
    assert_eq!(turn_of(&blocks, 5), None);
}

#[test]
fn a_rewind_puts_the_message_back_under_what_is_typed() {
    assert_eq!(restored_draft("", "fix the bug"), "fix the bug");
    assert_eq!(restored_draft("  ", "fix the bug"), "fix the bug");
    assert_eq!(
        restored_draft("also this \n", "fix the bug"),
        "also this\n\nfix the bug"
    );
}

#[test]
fn an_edit_rewinds_then_sends_the_new_text() {
    assert_eq!(
        edit_calls("t-1", 7, "fix the bug, gently", 0),
        Some([
            EditCall::Rewind {
                thread: "t-1".into(),
                seq: 7
            },
            EditCall::Send {
                thread: "t-1".into(),
                text: "fix the bug, gently".into()
            },
        ])
    );
    // An empty edit sends nothing, and rewinds nothing.
    assert_eq!(edit_calls("t-1", 7, "  \n", 0), None);
}

#[test]
fn a_turns_answer_is_its_text_since_the_message() {
    let blocks = vec![
        user(1, "first"),
        Block::Text("one".into()),
        Block::Text("two".into()),
        turn_end(2),
        user(3, "second"),
        turn_end(4),
    ];
    assert_eq!(turn_answer(&blocks, 3).as_deref(), Some("one\n\ntwo"));
    // A turn with no text has no answer to copy.
    assert_eq!(turn_answer(&blocks, 5), None);
}

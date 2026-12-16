use nexus_workbench::event::{InboxRelation, InboxStatus, Sender, SessionAgent, WbEvent};

use crate::code::{Block, Transcript, blocks};
use crate::models::inbox_message::InboxMessage;

fn sent(id: i64, text: &str) -> WbEvent {
    WbEvent::InboxSent {
        inbox_id: id,
        from: Sender::Session {
            thread_id: "t_ci".into(),
            title: "Fix CI".into(),
        },
        relation: InboxRelation::Peer,
        text: text.into(),
        at: 1_000 + id,
        agent: Some(SessionAgent::Codex),
    }
}

fn state(id: i64, state: InboxStatus, reason: Option<&str>, delivered_seq: Option<i64>) -> WbEvent {
    WbEvent::InboxState {
        inbox_id: id,
        state,
        reason: reason.map(str::to_string),
        delivered_seq,
    }
}

fn person(text: &str) -> WbEvent {
    WbEvent::User {
        text: text.into(),
        images: Vec::new(),
        from: None,
        inbox_ids: vec![],
    }
}

/// The framed row the pump logs to carry `ids` to the agent.
fn carrier(ids: Vec<i64>) -> WbEvent {
    WbEvent::User {
        text: "<inbox frame>".into(),
        images: Vec::new(),
        from: Some(Sender::Session {
            thread_id: "t_ci".into(),
            title: "Fix CI".into(),
        }),
        inbox_ids: ids,
    }
}

fn said(text: &str) -> WbEvent {
    WbEvent::Text {
        id: text.into(),
        text: text.into(),
        parent: None,
    }
}

fn start() -> WbEvent {
    WbEvent::TurnStart { turn_id: "t".into() }
}

fn end() -> WbEvent {
    serde_json::from_value(serde_json::json!({
        "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
    }))
    .expect("a turn end")
}

fn numbered(events: Vec<WbEvent>) -> Vec<(i64, WbEvent)> {
    events
        .into_iter()
        .enumerate()
        .map(|(ix, event)| (ix as i64 + 1, event))
        .collect()
}

fn inbox(blocks: &[Block]) -> Vec<(usize, &InboxMessage)> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(ix, block)| match block {
            Block::Inbox(message) => Some((ix, message.as_ref())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_message_to_a_busy_session_waits_pinned_and_never_queues() {
    let events = numbered(vec![
        person("Update the notes"),
        start(),
        said("Rewriting the headings"),
        sent(1, "Keep the anchors"),
    ]);
    let shown = blocks(events.clone());
    let messages = inbox(&shown);
    assert_eq!(messages.len(), 1);
    let (ix, message) = messages[0];
    assert_eq!(ix, shown.len() - 1, "pinned after every other block");
    assert_eq!(message.state, InboxStatus::Pending);
    assert!(message.pinned());
    assert!(!shown.iter().any(|block| matches!(block, Block::Queued { .. })));
    let events: Vec<_> = events.into_iter().map(|(seq, event)| (seq, 0, event)).collect();
    assert!(Transcript::of(events).queue.waiting.is_empty());
}

#[test]
fn pending_messages_stay_last_in_id_order_as_the_turn_goes_on() {
    let events = numbered(vec![
        person("go"),
        start(),
        sent(2, "second"),
        sent(1, "first"),
        said("more work"),
    ]);
    let shown = blocks(events);
    let ids: Vec<i64> = inbox(&shown).iter().map(|(_, message)| message.inbox_id).collect();
    assert_eq!(ids, vec![1, 2]);
    assert!(matches!(shown[shown.len() - 3], Block::Text(_)));
}

#[test]
fn a_delivered_message_sits_at_its_carrying_row_which_draws_nothing() {
    let events = numbered(vec![
        person("go"),
        start(),
        sent(1, "Keep the anchors"),
        end(),
        carrier(vec![1]),
        state(1, InboxStatus::Delivered, None, Some(5)),
        start(),
        said("On it"),
    ]);
    let shown = blocks(events);
    let messages = inbox(&shown);
    assert_eq!(messages.len(), 1);
    let (ix, message) = messages[0];
    assert_eq!(message.state, InboxStatus::Delivered);
    assert_eq!(message.anchor, Some(5));
    assert!(!message.during_turn);
    // Its turn follows it.
    assert!(matches!(shown.get(ix + 1), Some(Block::Text(text)) if text == "On it"));
    // The carrying row draws no second block.
    assert!(
        !shown
            .iter()
            .any(|block| matches!(block, Block::User { from: Some(_), .. }))
    );
}

#[test]
fn a_batch_is_delivered_together_at_one_row() {
    let events = numbered(vec![
        sent(1, "a"),
        sent(2, "b"),
        carrier(vec![1, 2]),
        state(1, InboxStatus::Delivered, None, Some(3)),
        state(2, InboxStatus::Delivered, None, Some(3)),
        start(),
    ]);
    let shown = blocks(events);
    let messages = inbox(&shown);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].0, messages[0].0 + 1, "consecutive");
    assert!(messages.iter().all(|(_, message)| message.anchor == Some(3)));
}

#[test]
fn a_steer_into_the_running_turn_is_delivered_during_the_turn() {
    let events = numbered(vec![
        person("go"),
        start(),
        sent(1, "a"),
        carrier(vec![1]),
        state(1, InboxStatus::Delivered, None, Some(4)),
    ]);
    let shown = blocks(events);
    let message = inbox(&shown)[0].1;
    assert!(message.during_turn);
    assert!(!message.pinned());
}

#[test]
fn an_inbox_row_never_waits_on_the_composer() {
    // Steered into the running turn, its carrying row is never one of the person's sent or queued rows.
    let events: Vec<_> = numbered(vec![person("go"), start(), sent(1, "a"), carrier(vec![1])])
        .into_iter()
        .map(|(seq, event)| (seq, seq, event))
        .collect();
    let transcript = Transcript::of(events);
    assert!(transcript.queue.sending.iter().all(|message| message.seq != 4));
    assert!(transcript.queue.waiting.is_empty());
    assert!(
        !transcript
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Queued { .. }))
    );
}

#[test]
fn read_keeps_its_place_and_records_when() {
    let events = vec![
        (1, 10, sent(1, "a")),
        (2, 20, carrier(vec![1])),
        (3, 20, state(1, InboxStatus::Delivered, None, Some(2))),
        (4, 30, start()),
        (5, 99, state(1, InboxStatus::Read, None, None)),
    ];
    let shown = crate::code::blocks_at(events);
    let message = inbox(&shown)[0].1;
    assert_eq!(message.state, InboxStatus::Read);
    assert_eq!(message.anchor, Some(2));
    assert_eq!(message.state_at, 99);
}

#[test]
fn cancelled_and_expired_sit_at_their_state_event_with_the_reason() {
    for (status, reason) in [
        (InboxStatus::Cancelled, "sender"),
        (InboxStatus::Expired, "ttl"),
        (InboxStatus::Expired, "target_archived"),
    ] {
        let events = numbered(vec![
            person("go"),
            start(),
            sent(1, "a"),
            said("before"),
            state(1, status, Some(reason), None),
            said("after"),
        ]);
        let shown = blocks(events);
        let (ix, message) = inbox(&shown)[0];
        assert_eq!(message.state, status);
        assert_eq!(message.reason.as_deref(), Some(reason));
        assert_eq!(message.anchor, Some(5));
        assert!(matches!(&shown[ix - 1], Block::Text(text) if text == "before"));
        assert!(matches!(&shown[ix + 1], Block::Text(text) if text == "after"));
    }
}

#[test]
fn an_edit_replaces_the_text_and_says_so() {
    let events = numbered(vec![
        sent(1, "old"),
        WbEvent::InboxEdited {
            inbox_id: 1,
            text: "new".into(),
        },
    ]);
    let shown = blocks(events);
    let message = inbox(&shown)[0].1;
    assert_eq!(message.text, "new");
    assert!(message.edited);
    assert_eq!(message.state, InboxStatus::Pending);
}

#[test]
fn a_delivery_no_turn_took_waits_again() {
    let events = numbered(vec![
        sent(1, "a"),
        carrier(vec![1]),
        state(1, InboxStatus::Delivered, None, Some(2)),
        state(1, InboxStatus::Pending, None, None),
        WbEvent::QueueCancel { seq: 2 },
        said("later"),
    ]);
    let shown = blocks(events);
    let (ix, message) = inbox(&shown)[0];
    assert!(message.pinned());
    assert_eq!(ix, shown.len() - 1);
}

#[test]
fn a_message_keeps_the_agent_that_wrote_it() {
    let shown = blocks(numbered(vec![sent(1, "Check the anchors.")]));
    assert_eq!(inbox(&shown)[0].1.agent, Some(SessionAgent::Codex));
}

#[test]
fn a_notice_bounce_folds_as_the_same_block() {
    let mut notice = sent(1, "Your message to Review expired.");
    if let WbEvent::InboxSent { relation, .. } = &mut notice {
        *relation = InboxRelation::Notice;
    }
    let shown = blocks(numbered(vec![notice]));
    assert_eq!(inbox(&shown)[0].1.relation, InboxRelation::Notice);
}

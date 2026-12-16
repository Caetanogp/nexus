use nexus_workbench::event::{InboxRelation, InboxStatus, Sender};

use super::*;

fn msg(id: i64, state: InboxStatus, anchor: Option<i64>) -> InboxMessage {
    InboxMessage {
        inbox_id: id,
        from: Sender::Session {
            thread_id: "t_ci".into(),
            title: "Fix CI".into(),
        },
        agent: None,
        relation: InboxRelation::Peer,
        text: "CI fails on the link check.\nPlease keep the anchors.".into(),
        at: 0,
        state,
        reason: None,
        edited: false,
        state_at: 0,
        anchor,
        during_turn: false,
    }
}

#[test]
fn three_messages_from_one_agent_draw_one_disc() {
    let (shown, more) = stack_agents([Some('C'), Some('C'), Some('C')], STACK_SHOWN);
    assert_eq!(shown, vec![Some('C')]);
    assert_eq!(more, 0);
}

#[test]
fn the_stack_keeps_each_agent_once_in_first_seen_order() {
    let (shown, more) = stack_agents([Some('X'), Some('C'), Some('X'), None, Some('C'), None], STACK_SHOWN);
    assert_eq!(
        shown,
        vec![Some('X'), Some('C'), None],
        "an unknown agent is one disc too"
    );
    assert_eq!(more, 0);
}

#[test]
fn plus_n_counts_only_distinct_agents_past_the_room() {
    let agents = ['a', 'b', 'a', 'c', 'd', 'e', 'b', 'f'].map(Some);
    let (shown, more) = stack_agents(agents, STACK_SHOWN);
    assert_eq!(shown, ['a', 'b', 'c', 'd'].map(Some).to_vec());
    assert_eq!(more, 2, "e and f");
    let (shown, more) = stack_agents(agents, 2);
    assert_eq!(shown.len(), 2);
    assert_eq!(more, 4);
    assert_eq!(stack_agents([Some('a'), Some('a')], 2), (vec![Some('a')], 0));
}

fn block(message: InboxMessage) -> Block {
    Block::Inbox(Box::new(message))
}

fn clock(_: i64) -> String {
    "14:06".into()
}

#[test]
fn consecutive_messages_group_and_pinned_ones_stay_apart() {
    let blocks = vec![
        Block::Text("a".into()),
        block(msg(1, InboxStatus::Delivered, Some(5))),
        block(msg(2, InboxStatus::Read, Some(5))),
        Block::Text("b".into()),
        block(msg(3, InboxStatus::Cancelled, Some(9))),
        block(msg(4, InboxStatus::Pending, None)),
        block(msg(5, InboxStatus::Pending, None)),
    ];
    assert_eq!(
        groups(&blocks),
        vec![
            Group {
                start: 1,
                len: 2,
                pinned: false
            },
            Group {
                start: 4,
                len: 1,
                pinned: false
            },
            Group {
                start: 5,
                len: 2,
                pinned: true
            },
        ]
    );
    for group in groups(&blocks) {
        for ix in group.range() {
            assert_eq!(group_at(&blocks, ix), Some(group));
        }
    }
    assert_eq!(group_at(&blocks, 0), None);
    assert!(has_pinned(&blocks));
    assert!(!has_pinned(&blocks[..5]));
    assert_eq!(groups(&blocks)[0].key(&blocks), 5);
    assert_eq!(groups(&blocks)[2].key(&blocks), PINNED);
}

#[test]
fn the_most_urgent_state_names_the_group() {
    use InboxStatus::*;
    let summary = |states: &[InboxStatus]| group_summary(states).map(|summary| summary.words);
    assert_eq!(summary(&[Cancelled, Pending, Pending]), Some("2 waiting".into()));
    assert_eq!(summary(&[Read, Expired, Cancelled]), Some("1 expired".into()));
    assert_eq!(summary(&[Read, Cancelled, Delivered]), Some("1 taken back".into()));
    assert_eq!(summary(&[Read, Delivered]), Some("delivered".into()));
    assert_eq!(summary(&[Read, Read]), Some("read".into()));
    assert_eq!(group_summary(&[]), None);
    assert!(urgency(Pending) > urgency(Expired));
    assert!(urgency(Expired) > urgency(Cancelled));
    assert!(urgency(Cancelled) > urgency(Delivered));
    assert!(urgency(Delivered) > urgency(Read));
}

#[test]
fn the_group_counts_the_persons_queue_that_goes_first() {
    use InboxStatus::*;
    let waiting = group_summary(&[Pending, Pending, Pending]).expect("a summary");
    assert_eq!(pinned_summary(&waiting, 2, true), "3 waiting, after your 2");
    assert_eq!(pinned_summary(&waiting, 0, true), "3 waiting, after this turn");
    assert_eq!(pinned_summary(&waiting, 0, false), "3 waiting");
    let delivered = group_summary(&[Delivered, Delivered]).expect("a summary");
    assert_eq!(pinned_summary(&delivered, 2, true), "delivered");
}

#[test]
fn narrow_boxes_follow_the_strips_steps() {
    let wide = row_parts(720.);
    assert!(wide.state_words && wide.relation && wide.first_line && !wide.short_head);
    assert_eq!(wide.stack, 4);
    // Under 600 px the relation tag moves to the logo's tooltip.
    let where_icons = row_parts(599.);
    assert!(!where_icons.relation && where_icons.state_words && where_icons.first_line);
    assert_eq!(row_parts(600.), wide);
    // At 520 px and under the words and the first line go, and the group says "3 messages".
    let control = row_parts(520.);
    assert!(!control.state_words && !control.first_line && control.short_head);
    assert_eq!(control.stack, 4);
    // Under 360 px the stack shows 2.
    assert_eq!(row_parts(359.).stack, 2);
    assert_eq!(row_parts(360.).stack, 4);
    assert_eq!(group_label(3, false), "3 messages from sessions");
    assert_eq!(group_label(3, true), "3 messages");
}

#[test]
fn each_state_has_its_words_and_mark() {
    let words = |message: &InboxMessage, wait| state_words(message, wait, clock);
    let pending = msg(1, InboxStatus::Pending, None);
    assert_eq!(words(&pending, Wait::Turn), "Waits for this turn");
    assert_eq!(words(&pending, Wait::YourMessage), "Waits for your message");
    assert_eq!(words(&pending, Wait::Resume), "Waits until you resume");
    assert_eq!(state_mark(&pending), Mark::Clock);

    let mut delivered = msg(1, InboxStatus::Delivered, Some(3));
    assert_eq!(words(&delivered, Wait::Turn), "Delivered");
    delivered.during_turn = true;
    assert_eq!(words(&delivered, Wait::Turn), "Delivered during the turn");
    assert_eq!(state_mark(&delivered), Mark::Check);
    assert!(words_on_hover(InboxStatus::Delivered));

    let read = msg(1, InboxStatus::Read, Some(3));
    assert_eq!(words(&read, Wait::Turn), "Read 14:06");
    assert_eq!(state_mark(&read), Mark::DoubleCheck);

    let mut cancelled = msg(1, InboxStatus::Cancelled, Some(3));
    cancelled.reason = Some("sender".into());
    assert_eq!(words(&cancelled, Wait::Turn), "Taken back by Fix CI");
    assert_eq!(state_mark(&cancelled), Mark::Ban);
    assert!(!words_on_hover(InboxStatus::Cancelled));

    let mut ttl = msg(1, InboxStatus::Expired, Some(3));
    ttl.reason = Some("ttl".into());
    assert_eq!(words(&ttl, Wait::Turn), "Expired: not delivered in 24 h");
    assert_eq!(state_mark(&ttl), Mark::TimerOff);

    let mut archived = msg(1, InboxStatus::Expired, Some(3));
    archived.reason = Some("target_archived".into());
    assert_eq!(words(&archived, Wait::Turn), "Expired: this session was archived");
    assert_eq!(state_mark(&archived), Mark::Archive);

    let mut edited = msg(1, InboxStatus::Pending, None);
    edited.edited = true;
    assert_eq!(words(&edited, Wait::Turn), "Waits for this turn · Edited");
}

#[test]
fn labels_read_who_what_and_the_fold() {
    assert_eq!(
        row_aria(
            "Fix CI",
            Some("Codex"),
            InboxRelation::Peer,
            "Waits for this turn",
            false
        ),
        "Message from Fix CI, Codex, peer session. Waits for this turn. Collapsed"
    );
    assert_eq!(
        group_aria(5, "4 waiting", true),
        "5 messages from other sessions, 4 waiting, expanded"
    );
    assert_eq!(relation_word(InboxRelation::Child), "subsession");
    assert_eq!(first_line("\n  CI fails.\nMore"), "CI fails.");
}

#[test]
fn a_rows_fold_follows_it_from_pinned_to_delivered() {
    let mut turned = Turned::new();
    assert!(!row_open(&turned, PINNED, 7));
    toggle_row(&mut turned, PINNED, 7);
    assert!(row_open(&turned, PINNED, 7));
    // Delivered at row 12, it is still open there.
    assert!(row_open(&turned, 12, 7));
    toggle_row(&mut turned, 12, 7);
    assert!(!row_open(&turned, 12, 7));
    assert!(turned.is_empty());
    assert!(!group_open(&turned, PINNED));
    toggle_group(&mut turned, PINNED);
    assert!(group_open(&turned, PINNED));
}

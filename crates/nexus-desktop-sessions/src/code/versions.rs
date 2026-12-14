//! Which of the person's messages are versions of one message. Edit rewinds the conversation to before the message
//! (`wb_rewind_message`, a [`WbEvent::Rewind`]) and sends the new text (`wb_send`), so the old message stays in the
//! log, taken back with what followed it, and the new one comes after. Those two, and every later edit of the newest,
//! are one message's versions, oldest first.
//!
//! The log does not tell Edit from Rewind: Rewind writes the same event and puts the message back in the composer, and
//! whatever the person sends next is logged as a plain message. Either way the next message stands where the old one
//! stood, and the agent never saw the old one after it, so it is read as the next version. A Rewind with nothing sent
//! after it leaves a single version, which gets no switcher: the message stays, dimmed, as before.

use nexus_workbench::event::WbEvent;

/// The person's messages that are versions of one message, by their `User` events, each group oldest first. Only
/// groups of two or more: a message nobody replaced has no versions.
pub fn message_versions<'a>(events: impl IntoIterator<Item = (i64, &'a WbEvent)>) -> Vec<Vec<i64>> {
    let mut groups: Vec<Vec<i64>> = Vec::new();
    // The group a rewind just went back before: the next message the person sends is its next version.
    let mut open: Option<usize> = None;
    for (seq, event) in events {
        match event {
            // A rewind names the message it goes back before. One at or past its own event is an empty cut (a native
            // conversation started again, `restart_conversation`): it takes nothing back.
            WbEvent::Rewind { before, .. } if *before < seq => {
                let at = match groups.iter().position(|group| group.contains(before)) {
                    Some(at) => at,
                    None => {
                        groups.push(vec![*before]);
                        groups.len() - 1
                    }
                };
                open = Some(at);
            }
            // Restore to here takes back whole turns, not one message: what follows is a new message.
            WbEvent::Revert { .. } => open = None,
            WbEvent::User { text, images, from, .. } if !text.trim().is_empty() || !images.is_empty() => {
                // A linked session's message is not the person's edit, and it takes the place the edit would have.
                if from.is_none()
                    && let Some(at) = open
                {
                    groups[at].push(seq);
                }
                open = None;
            }
            _ => {}
        }
    }
    groups.retain(|group| group.len() > 1);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> WbEvent {
        WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        }
    }

    fn rewind(before: i64) -> WbEvent {
        WbEvent::Rewind { before, cursor: None }
    }

    fn turn_end() -> WbEvent {
        serde_json::from_value(serde_json::json!({
            "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 10, "error": null
        }))
        .unwrap()
    }

    fn versions(events: &[(i64, WbEvent)]) -> Vec<Vec<i64>> {
        message_versions(events.iter().map(|(seq, event)| (*seq, event)))
    }

    #[test]
    fn an_edit_makes_the_message_sent_after_it_the_next_version() {
        let events = vec![
            (1, user("first")),
            (2, turn_end()),
            (3, user("slide 17, with the walkthrough")),
            (
                4,
                WbEvent::Text {
                    id: "a".into(),
                    text: "Done.".into(),
                    parent: None,
                },
            ),
            (5, turn_end()),
            (6, rewind(3)),
            (7, user("slide 17, without the walkthrough")),
            (8, turn_end()),
        ];
        assert_eq!(versions(&events), vec![vec![3, 7]]);
    }

    #[test]
    fn editing_the_newest_version_again_adds_to_the_same_message() {
        let events = vec![
            (1, user("v1")),
            (2, turn_end()),
            (3, rewind(1)),
            (4, user("v2")),
            (5, turn_end()),
            (6, rewind(4)),
            (7, user("v3")),
        ];
        assert_eq!(versions(&events), vec![vec![1, 4, 7]]);
    }

    #[test]
    fn a_rewind_with_nothing_sent_after_it_has_no_versions() {
        // Rewind puts the message back in the composer. Until the person sends, nothing replaced it.
        let events = vec![(1, user("first")), (2, turn_end()), (3, user("second")), (4, rewind(3))];
        assert!(versions(&events).is_empty());
    }

    #[test]
    fn a_later_rewind_to_another_message_leaves_the_first_one_alone() {
        // Rewound and then rewound further back: the first rewind never got its message, so only the second groups.
        let events = vec![
            (1, user("one")),
            (2, user("two")),
            (3, rewind(2)),
            (4, rewind(1)),
            (5, user("one, again")),
        ];
        assert_eq!(versions(&events), vec![vec![1, 5]]);
    }

    #[test]
    fn an_empty_cut_and_a_restore_make_no_versions() {
        let events = vec![
            (1, user("one")),
            (2, turn_end()),
            // A native conversation started again: the cut is past the event itself and takes nothing back.
            (3, rewind(4)),
            (4, user("two")),
            (5, turn_end()),
            // Restore to here takes back turns, not a message the person rewrote.
            (6, WbEvent::Revert { turn: 2, files: 1 }),
            (7, user("three")),
        ];
        assert!(versions(&events).is_empty());
    }

    #[test]
    fn a_restore_between_the_rewind_and_the_send_ends_the_edit() {
        let events = vec![
            (1, user("one")),
            (2, turn_end()),
            (3, user("two")),
            (4, rewind(3)),
            (5, WbEvent::Revert { turn: 2, files: 0 }),
            (6, user("three")),
        ];
        assert!(versions(&events).is_empty());
    }

    #[test]
    fn a_linked_sessions_message_after_a_rewind_is_not_a_version() {
        let linked = WbEvent::User {
            text: "The work is ready.".into(),
            images: Vec::new(),
            from: Some(nexus_workbench::event::Sender::Session {
                thread_id: "t_child".into(),
                title: "Builder".into(),
            }),
            inbox_ids: vec![],
        };
        let events = vec![(1, user("one")), (2, rewind(1)), (3, linked), (4, user("two"))];
        assert!(versions(&events).is_empty());
    }

    #[test]
    fn edits_of_two_messages_make_two_groups() {
        let events = vec![
            (1, user("a")),
            (2, turn_end()),
            (3, user("b")),
            (4, rewind(3)),
            (5, user("b2")),
            (6, turn_end()),
            (7, rewind(1)),
            (8, user("a2")),
        ];
        assert_eq!(versions(&events), vec![vec![3, 5], vec![1, 8]]);
    }

    #[test]
    fn an_empty_message_does_not_count_as_the_edit() {
        let events = vec![(1, user("one")), (2, rewind(1)), (3, user("  ")), (4, user("two"))];
        assert_eq!(versions(&events), vec![vec![1, 4]]);
    }
}

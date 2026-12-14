use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::workspace::page_comment_rules::{self as rules, threads};

/// A thread: Ruy's comment, an older build's Ask Nexus marker, Ana's note, then Ruy's follow-up to Nexus.
fn comments() -> Vec<Comment> {
    serde_json::from_value(json!([
        { "id": "pcm_1", "author": "Ruy", "mine": true, "body": "Wrong logo.", "createdAt": "2026-12-09T13:52:00Z" },
        { "id": "pcm_2", "threadId": "pcm_1", "author": "Ruy", "mine": true, "body": "Asked Nexus to make this change.",
          "chatSessionId": "ses_1", "createdAt": "2026-12-09T13:52:01Z" },
        { "id": "pcm_3", "threadId": "pcm_1", "author": "Ana", "body": "Thanks!", "createdAt": "2026-12-09T14:00:00Z" },
        { "id": "pcm_4", "threadId": "pcm_1", "author": "Ruy", "mine": true, "body": "Now the title too.",
          "createdAt": "2026-12-09T14:01:00Z" },
    ]))
    .expect("reads")
}

fn page() -> Page<'static> {
    Page {
        id: "pag_1",
        title: "Launch plan",
        version: Some(3),
    }
}

fn user(text: &str) -> Block {
    Block::User {
        seq: 0,
        at: 0,
        text: text.into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: vec![],
    }
}

fn turn(status: TurnStatus) -> Block {
    Block::Turn {
        seq: 0,
        at: 0,
        status,
        duration_ms: 0,
        cost_usd: None,
        tokens: 0,
        model: None,
        agent: None,
        reverted: false,
    }
}

#[test]
fn the_marker_hides_and_answers_follow_the_comments_they_answer() {
    let answers = HashMap::from([
        ("pcm_1".to_string(), Answer::Answered("I swapped the logo.".into())),
        ("pcm_4".to_string(), Answer::Working),
    ]);
    let all = with_answers(&comments(), &answers);
    let thread = &threads(&all)[0];
    let replies: Vec<(String, &str, bool)> = thread
        .replies
        .iter()
        .map(|reply| (rules::byline(reply), reply.body.as_str(), reply.working))
        .collect();
    assert_eq!(
        replies,
        [
            ("Nexus".to_string(), "I swapped the logo.", false),
            ("Ana".to_string(), "Thanks!", false),
            ("Ruy".to_string(), "Now the title too.", false),
            ("Nexus".to_string(), WORKING, true),
        ]
    );
    // Nexus's answer is not on Gateway, so nobody deletes it there.
    assert!(!rules::can_delete(&thread.replies[0], true));
}

#[test]
fn a_message_names_its_comment_and_the_page() {
    let sent = prompt(&page(), "pcm_4", "Now the title too.", Some("Q3 launch"));
    assert_eq!(asked_comment(&sent), Some("pcm_4"));
    assert!(sent.contains("\"Launch plan\" (pag_1, version 3)"));
    assert!(sent.contains("\"Q3 launch\""));
    assert!(sent.ends_with("\n\nNow the title too."));
    // The side chat's own note may come first.
    assert_eq!(asked_comment(&format!("(Note.)\n\n{sent}")), Some("pcm_4"));
    assert_eq!(asked_comment("How does this work?"), None);
    assert_eq!(asked_comment("[page comment ]"), None);
}

#[test]
fn a_side_chat_reads_as_answers_to_the_comments_it_was_sent() {
    let ask = |comment: &str, text: &str| user(&prompt(&page(), comment, text, None));
    let blocks = vec![
        user("Something the session said before the fork."),
        Block::Text("Copied history.".into()),
        turn(TurnStatus::Completed),
        ask("pcm_1", "Wrong logo."),
        Block::Text("The logo is the old one.".into()),
        Block::Text(format!("I'll swap it for the new mark.\n{CHANGE_LINE}")),
        turn(TurnStatus::Completed),
        user("A question the person typed in the side chat."),
        Block::Text("An answer to it.".into()),
        turn(TurnStatus::Completed),
        ask("pcm_3", "Is it final?"),
        Block::Error("The agent stopped.".into(), None),
        turn(TurnStatus::Error),
        ask("pcm_4", "Now the title too."),
        Block::Text("Looking…".into()),
    ];
    assert_eq!(
        side_answers(&blocks),
        [
            SideAnswer {
                comment: "pcm_1".into(),
                answer: Answer::Answered("The logo is the old one.\n\nI'll swap it for the new mark.".into()),
                change: true,
            },
            SideAnswer {
                comment: "pcm_3".into(),
                answer: Answer::Failed("The agent stopped.".into()),
                change: false,
            },
            SideAnswer {
                comment: "pcm_4".into(),
                answer: Answer::Working,
                change: false,
            },
        ]
    );
    let stopped = side_answers(&[ask("pcm_1", "Hi"), turn(TurnStatus::Interrupted)]);
    assert!(matches!(stopped[0].answer, Answer::Failed(_)));
}

#[test]
fn a_change_goes_to_the_session_with_the_comment_quoted() {
    let asked = change_request(
        &page(),
        "Make it blue.\nAnd bigger.",
        "The header turns blue and larger.",
    );
    assert!(asked.contains("(pag_1, version 3)"));
    assert!(asked.contains("writePageVersion"));
    assert!(asked.contains("> Make it blue.\n> And bigger."));
    assert!(asked.ends_with("The header turns blue and larger."));
    // No tag: the session's history copied into a later side chat answers no comment.
    assert_eq!(asked_comment(&asked), None);
}

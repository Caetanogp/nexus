use serde_json::json;

use super::*;
use crate::workspace::page_comment_anchors::Anchor;

fn comment(id: &str, thread: Option<&str>) -> Comment {
    Comment {
        id: id.into(),
        thread_id: thread.map(Into::into),
        author: Some("Ana Ruiz".into()),
        mine: false,
        body: "Which deploy was it?".into(),
        quote: None,
        prefix: None,
        suffix: None,
        pin: None,
        version: 7,
        resolved_at: None,
        created_at: "2026-12-02T10:00:00Z".into(),
        chat_session_id: None,
        nexus: false,
        working: false,
    }
}

#[test]
fn nexus_replies_name_who_asked() {
    let mut reply = comment("pcm_2", Some("pcm_1"));
    assert!(!by_nexus(&reply));
    assert_eq!(byline(&reply), "Ana Ruiz");
    reply = serde_json::from_value(json!({
        "id": "pcm_2", "threadId": "pcm_1", "author": "Ruy", "body": "Asked Nexus to make this change.",
        "chatSessionId": "ses_1", "createdAt": "2026-12-02T10:05:00Z"
    }))
    .expect("reads");
    assert!(by_nexus(&reply));
    assert_eq!(byline(&reply), "Nexus · via Ruy");
}

#[test]
fn a_typed_mention_is_taken_out() {
    assert_eq!(take_mention("@Nexus fix the title"), Some("fix the title".into()));
    assert_eq!(
        take_mention("fix it @nexus"),
        None,
        "not ended yet: it may become @nexusbot"
    );
    assert_eq!(take_mention("fix it @nexus "), Some("fix it ".into()));
    assert_eq!(take_mention("ask @NEXUS, please"), Some("ask , please".into()));
    assert_eq!(take_mention("mail me@nexus.example"), None, "inside a word");
    assert_eq!(take_mention("@Nexusbot"), None);
    assert_eq!(take_mention("café @Nexus ok"), Some("café ok".into()));
    assert_eq!(take_mention("no mention"), None);
}

#[test]
fn reads_gateways_answer() {
    let answer = json!({
        "owner": true,
        "comments": [
            {"id": "pcm_1", "pageId": "pag_1", "author": "Ana Ruiz", "mine": false, "body": "Link the change.",
             "quote": "The p99 rose", "prefix": "", "suffix": " after", "version": 7, "createdAt": "2026-12-02T10:00:00Z"},
            {"id": "pcm_2", "pageId": "pag_1", "threadId": "pcm_1", "mine": true, "body": "Done.", "version": 7,
             "createdAt": "2026-12-02T10:05:00Z"}
        ]
    });
    let read: Comments = serde_json::from_value(answer).expect("reads");
    assert!(read.owner);
    assert_eq!(read.comments.len(), 2);
    assert_eq!(read.comments[0].quote.as_deref(), Some("The p99 rose"));
    assert_eq!(read.comments[1].thread_id.as_deref(), Some("pcm_1"));
    assert_eq!(read.comments[1].author, None);
}

#[test]
fn replies_join_their_thread_and_orphans_drop() {
    let comments = [
        comment("a", None),
        comment("b", None),
        comment("a1", Some("a")),
        comment("x1", Some("gone")),
        comment("a2", Some("a")),
    ];
    let threads = threads(&comments);
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].root.id, "a");
    let replies: Vec<_> = threads[0].replies.iter().map(|reply| reply.id.as_str()).collect();
    assert_eq!(replies, ["a1", "a2"]);
    assert!(threads[1].replies.is_empty());
}

#[test]
fn the_count_and_the_filters_follow_resolution() {
    let mut resolved = comment("b", None);
    resolved.resolved_at = Some("2026-12-02T11:00:00Z".into());
    let threads = threads(&[comment("a", None), resolved]);
    assert_eq!(open_count(&threads), 1);
    let shown = |filter: Filter| threads.iter().filter(|thread| filter.shows(thread)).count();
    // Show resolved is off by default: the list shows the open thread only.
    assert_eq!(Filter::default(), Filter::Open);
    assert_eq!(shown(Filter::showing_resolved(false)), 1);
    assert_eq!(shown(Filter::showing_resolved(true)), 2);
    assert!(Filter::showing_resolved(true).shows_resolved());
    assert!(!Filter::Open.shows_resolved());
    assert_eq!(empty_list(&threads), "No open comments.");
    assert_eq!(empty_list(&[]), "No comments yet.");
}

#[test]
fn a_row_counts_its_replies() {
    let threads = threads(&[
        comment("a", None),
        comment("a1", Some("a")),
        comment("b", None),
        comment("b1", Some("b")),
        comment("b2", Some("b")),
        comment("c", None),
    ]);
    let labels: Vec<_> = threads.iter().map(replies_label).collect();
    assert_eq!(labels, [Some("1 reply".into()), Some("2 replies".into()), None]);
}

#[test]
fn the_owner_may_resolve_and_delete_anything_others_only_their_own() {
    let theirs = Thread {
        root: comment("a", None),
        replies: Vec::new(),
    };
    assert!(!can_resolve(&theirs, false));
    assert!(can_resolve(&theirs, true));
    assert!(!can_delete(&theirs.root, false));
    let mut mine = comment("b", None);
    mine.mine = true;
    assert!(can_delete(&mine, false));
    assert!(can_resolve(
        &Thread {
            root: mine,
            replies: Vec::new()
        },
        false
    ));
}

#[test]
fn only_the_owner_asks_nexus_and_only_on_open_threads() {
    let mut resolved = comment("b", None);
    resolved.resolved_at = Some("2026-12-02T11:00:00Z".into());
    let threads = threads(&[comment("a", None), resolved, comment("c", None)]);
    assert!(can_ask(&threads[0], true));
    assert!(!can_ask(&threads[0], false));
    assert!(!can_ask(&threads[1], true));
}

#[test]
fn names_and_initials() {
    let mut someone = comment("a", None);
    assert_eq!(author(&someone), "Ana Ruiz");
    someone.author = None;
    assert_eq!(author(&someone), "Someone outside your organization");
    someone.mine = true;
    assert_eq!(author(&someone), "You");
    assert_eq!(initials("Ana Ruiz"), "AR");
    assert_eq!(initials("ana@acme.com"), "A");
    assert_eq!(initials("Maya van der Berg"), "MV");
    assert_eq!(initials(""), "");
}

#[test]
fn a_new_comment_is_trimmed_and_names_its_thread_or_version() {
    assert_eq!(
        new_comment("  Link it. ", None, None, Some(7)),
        Ok(json!({"body": "Link it.", "version": 7}))
    );
    assert_eq!(
        new_comment("Link it.", None, None, None),
        Ok(json!({"body": "Link it."}))
    );
    let quote = Anchor::Quote {
        quote: "The p99 rose".into(),
        prefix: "".into(),
        suffix: " after".into(),
    };
    assert_eq!(
        new_comment("Link it.", None, Some(&quote), Some(7)),
        Ok(json!({"body": "Link it.", "version": 7, "quote": "The p99 rose", "suffix": " after"}))
    );
    let pin = Anchor::Pin {
        pin: json!({"board": "L1", "x": 4, "y": 5}),
        name: "Home".into(),
    };
    assert_eq!(
        new_comment("Tighter.", None, Some(&pin), None),
        Ok(json!({"body": "Tighter.", "pin": {"board": "L1", "x": 4, "y": 5}}))
    );
    // A reply has no version or anchor of its own: it joins its thread's.
    assert_eq!(
        new_comment("Done.", Some("pcm_1"), Some(&pin), Some(7)),
        Ok(json!({"body": "Done.", "threadId": "pcm_1"}))
    );
    assert_eq!(new_comment("   ", None, None, None), Err(Draft::Empty));
    let long = "a".repeat(MAX_BODY + 1);
    assert_eq!(new_comment(&long, None, None, None), Err(Draft::TooLong(MAX_BODY + 1)));
}

#[test]
fn refusals_word_gateways_codes() {
    assert!(refusal(Some("page_comment_limit")).is_some_and(|text| text.contains("1,000")));
    assert!(refusal(Some("page_owner_only")).is_some_and(|text| text.contains("owner")));
    assert_eq!(refusal(Some("something_else")), None);
    assert_eq!(refusal(None), None);
    assert!(hides_comments(404, Some("page_not_found")));
    assert!(hides_comments(403, Some("pages_off")));
    assert!(!hides_comments(403, Some("page_comment_forbidden")));
    assert!(!hides_comments(500, None));
}

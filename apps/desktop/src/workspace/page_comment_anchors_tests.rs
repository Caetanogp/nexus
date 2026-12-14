use serde_json::json;

use super::*;
use crate::workspace::page_comment_rules::{Comment, threads};

fn comment(id: &str) -> Comment {
    Comment {
        id: id.into(),
        thread_id: None,
        author: None,
        mine: false,
        body: "Secret text".into(),
        quote: None,
        prefix: None,
        suffix: None,
        pin: None,
        version: 3,
        resolved_at: None,
        created_at: "2026-12-02T10:00:00Z".into(),
        chat_session_id: None,
        nexus: false,
        working: false,
    }
}

#[test]
fn a_selection_becomes_a_quote_within_gateways_limits() {
    let anchor = quote_of(&json!({"quote": "p99 rose", "prefix": "The ", "suffix": " after"}));
    assert_eq!(
        anchor,
        Some(Anchor::Quote {
            quote: "p99 rose".into(),
            prefix: "The ".into(),
            suffix: " after".into()
        })
    );
    assert_eq!(quote_of(&json!({"quote": "   "})), None);
    assert_eq!(quote_of(&json!({})), None);
    assert_eq!(quote_of(&json!({"quote": "a".repeat(MAX_QUOTE + 1)})), None);
    assert_eq!(quote_of(&json!({"quote": "a\0b"})), None);
    // Context too long is dropped; the passage stays.
    let long = quote_of(&json!({"quote": "p99", "prefix": "x".repeat(MAX_CONTEXT + 1)}));
    assert!(matches!(long, Some(Anchor::Quote { prefix, .. }) if prefix.is_empty()));
}

#[test]
fn a_pin_keeps_gateways_shape_or_is_refused_whole() {
    let full = json!({"board": "L1", "x": 10, "y": 20.5, "at": 310, "tag": "h1", "layer": "Headline",
                      "path": "0.2.1", "px": 0.5, "py": 0.25});
    assert_eq!(pin_of(&full), Some(full.clone()));
    assert_eq!(
        pin_of(&json!({"board": "L1", "x": 1, "y": 2})),
        Some(json!({"board": "L1", "x": 1, "y": 2}))
    );
    for refused in [
        json!({"board": "L1", "x": 1, "y": 2, "body": "x"}),
        json!({"board": " ", "x": 1, "y": 2}),
        json!({"board": "L1", "x": -1, "y": 2}),
        json!({"board": "L1", "x": 1, "y": 100_001}),
        json!({"board": "L1", "x": 1, "y": 2, "at": 1.5}),
        json!({"board": "L1", "x": 1, "y": 2, "tag": "H1"}),
        json!({"board": "L1", "x": 1, "y": 2, "path": "0..1"}),
        json!({"board": "L1", "x": 1, "y": 2, "px": 0.5}),
        json!({"board": "L1", "x": 1, "y": 2, "px": 2, "py": 0}),
        json!(["L1"]),
    ] {
        assert_eq!(pin_of(&refused), None, "{refused}");
    }
}

#[test]
fn pins_are_numbered_by_age_and_carry_no_text() {
    let mut first = comment("a");
    first.pin = Some(json!({"board": "L1", "x": 1, "y": 2}));
    let page = comment("b");
    let mut resolved = comment("c");
    resolved.pin = Some(json!({"board": "L1", "x": 3, "y": 4}));
    resolved.resolved_at = Some("2026-12-02T11:00:00Z".into());
    let mut later = comment("d");
    later.pin = Some(json!({"board": "L2", "x": 5, "y": 6, "layer": "Hero"}));
    later.version = 4;
    let threads = threads(&[first, page, resolved, later]);
    let draft = json!({"board": "L3", "x": 7, "y": 8});
    let message = pins_message(&threads, Some(4), Some(&draft), Some("d"));
    assert_eq!(
        message,
        json!({"nexusDesign": 1, "type": "pins", "active": "d", "pins": [
            {"board": "L1", "x": 1, "y": 2, "id": "a", "n": 1, "exact": false, "avatars": ["SO"]},
            {"board": "L2", "x": 5, "y": 6, "layer": "Hero", "id": "d", "n": 3, "exact": true, "avatars": ["SO"]},
            {"board": "L3", "x": 7, "y": 8, "id": "new", "n": 0, "exact": true},
        ]})
    );
    assert!(!message.to_string().contains("Secret"));
    assert_eq!(pin_number(&threads, "d"), Some(3));
    assert_eq!(pin_number(&threads, "b"), None);
    assert_eq!(pin_place(threads[3].root.pin.as_ref().unwrap()), "L2 · Hero");
}

#[test]
fn a_doc_marks_its_open_quotes() {
    let mut quoted = comment("a");
    quoted.quote = Some("p99 rose".into());
    quoted.prefix = Some("The ".into());
    let mut resolved = comment("b");
    resolved.quote = Some("gone".into());
    resolved.resolved_at = Some("2026-12-02T11:00:00Z".into());
    let marks = quote_marks(&threads(&[quoted, resolved, comment("c")]));
    assert_eq!(
        marks,
        json!([{"id": "a", "quote": "p99 rose", "prefix": "The ", "suffix": "", "avatars": ["SO"]}])
    );
}

#[test]
fn a_pin_shows_who_wrote_in_its_thread_once_each() {
    let mut root = comment("a");
    root.author = Some("Ana Lima".into());
    let reply = |id: &str, author: &str, nexus: bool| {
        let mut reply = comment(id);
        reply.thread_id = Some("a".into());
        reply.author = Some(author.into());
        reply.chat_session_id = nexus.then(|| "ses_1".into());
        reply
    };
    let all = threads(&[
        root,
        reply("b", "Bo Chen", false),
        reply("c", "Ana Lima", false),
        reply("d", "Ana Lima", true),
        reply("e", "Cy Diaz", false),
        reply("f", "Di Eve", false),
    ]);
    // Nexus's reply is `N*`; a fourth face is left out.
    assert_eq!(avatars(&all[0]), ["AL", "BC", "N*"]);
}

#[test]
fn labels_and_ids() {
    let quote = Anchor::Quote {
        quote: "a".repeat(80),
        prefix: String::new(),
        suffix: String::new(),
    };
    assert_eq!(quote.label(), format!("On “{}…”", "a".repeat(60)));
    let pin = Anchor::Pin {
        pin: json!({}),
        name: "Home".into(),
    };
    assert_eq!(pin.label(), "Pinned on Home");
    assert!(thread_id("pcm_a-1"));
    assert!(!thread_id("../x"));
    assert!(!thread_id(""));
}

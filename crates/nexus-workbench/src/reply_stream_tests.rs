use super::*;

fn key() -> Key {
    ("m:0".into(), None)
}

/// Streams `pieces` in paragraph mode, each `PARAGRAPH_EVERY` after the last, and returns what reached the screen.
fn paragraphs(pieces: &[&str]) -> Vec<String> {
    let mut filter = ReplyFilter::default();
    let start = Instant::now();
    let mut text = String::new();
    let mut shown = Vec::new();
    for (n, piece) in pieces.iter().enumerate() {
        text.push_str(piece);
        let now = start + PARAGRAPH_EVERY * n as u32;
        shown.extend(filter.delta(ReplyStreaming::Paragraph, &key(), &text, now));
    }
    shown
}

#[test]
fn a_blank_line_ends_a_paragraph() {
    assert_eq!(
        paragraphs(&["First para", "graph.\n", "\nSecond", " one"]),
        vec!["First paragraph.\n\n"]
    );
}

#[test]
fn nothing_shows_before_the_first_paragraph_ends() {
    assert!(paragraphs(&["Just one line", " still going"]).is_empty());
}

#[test]
fn a_code_fence_holds_until_it_closes() {
    let shown = paragraphs(&[
        "Run this:\n\n",
        "```sh\nnpm test\n",
        "\nnpm run lint\n",
        "```\n",
        "After.",
    ]);
    assert_eq!(
        shown,
        vec![
            "Run this:\n\n".to_string(),
            "Run this:\n\n```sh\nnpm test\n\nnpm run lint\n```\n".to_string(),
        ]
    );
}

#[test]
fn inline_backticks_open_no_fence() {
    assert_eq!(
        paragraphs(&["```npm test``` runs.\n", "\nNext"]),
        vec!["```npm test``` runs.\n\n"]
    );
}

#[test]
fn a_fence_inside_a_list_item_ends_with_the_item() {
    // The item's fence never closes: the next unindented line ends it, and the blank line after counts again.
    let shown = paragraphs(&["- ```sh\n", "  ls\n", "Done\n", "\nMore"]);
    assert_eq!(shown, vec!["- ```sh\n  ls\nDone\n\n"]);
}

#[test]
fn each_list_item_is_a_boundary() {
    let shown = paragraphs(&["Steps:\n", "- one\n", "- tw", "o\n- th", "ree"]);
    assert_eq!(
        shown,
        vec![
            "Steps:\n".to_string(),
            "Steps:\n- one\n".to_string(),
            "Steps:\n- one\n- two\n".to_string(),
        ]
    );
}

#[test]
fn a_bare_list_marker_is_not_an_item_yet() {
    // "- " alone may still become "---": it waits for text after the marker.
    assert!(paragraphs(&["Intro\n- "]).is_empty());
    assert_eq!(paragraphs(&["Intro\n1. x"]), vec!["Intro\n"]);
}

#[test]
fn a_heading_starts_a_new_paragraph() {
    assert_eq!(paragraphs(&["Some text\n", "## Next\n", "Body"]), vec!["Some text\n"]);
}

#[test]
fn a_heading_waits_for_its_content() {
    // The blank line after a heading does not cut it from the text under it.
    let shown = paragraphs(&["Intro.\n\n", "## Plan\n", "\n", "Do it.\n", "\nNext"]);
    assert_eq!(
        shown,
        vec!["Intro.\n\n".to_string(), "Intro.\n\n## Plan\n\nDo it.\n\n".to_string()]
    );
}

#[test]
fn a_bold_title_waits_for_its_content() {
    let shown = paragraphs(&["Intro.\n\n", "**Next steps:**\n", "\n", "- one\n", "- two"]);
    assert_eq!(
        shown,
        vec![
            "Intro.\n\n".to_string(),
            "Intro.\n\n**Next steps:**\n\n- one\n".to_string(),
        ]
    );
}

#[test]
fn section_titles() {
    assert!(section_title("**Next steps:**"));
    assert!(section_title("**Next steps**:"));
    assert!(section_title("### Plan"));
    assert!(section_title("   #"));
    assert!(!section_title("**bold** and more"));
    assert!(!section_title("****"));
    assert!(!section_title("#hashtag"));
    assert!(!section_title("    # code"));
}

#[test]
fn text_is_shown_at_most_every_400_ms() {
    let mut filter = ReplyFilter::default();
    let start = Instant::now();
    let first = filter.delta(ReplyStreaming::Paragraph, &key(), "A.\n\n", start);
    assert_eq!(first.as_deref(), Some("A.\n\n"));
    let soon = start + Duration::from_millis(100);
    assert_eq!(
        filter.delta(ReplyStreaming::Paragraph, &key(), "A.\n\nB.\n\n", soon),
        None
    );
    let later = start + PARAGRAPH_EVERY;
    assert_eq!(
        filter
            .delta(ReplyStreaming::Paragraph, &key(), "A.\n\nB.\n\nC", later)
            .as_deref(),
        Some("A.\n\nB.\n\n")
    );
}

#[test]
fn held_text_shows_after_800_ms_without_new_text() {
    let mut filter = ReplyFilter::default();
    let start = Instant::now();
    assert_eq!(
        filter.delta(ReplyStreaming::Paragraph, &key(), "Looking at", start),
        None
    );
    let at = start + Duration::from_millis(300);
    assert_eq!(
        filter.delta(ReplyStreaming::Paragraph, &key(), "Looking at the code", at),
        None
    );
    // The clock restarts with each new piece of text.
    assert_eq!(filter.next_due(), Some(at + IDLE_FLUSH));
    assert!(filter.due(at + IDLE_FLUSH - Duration::from_millis(1)).is_empty());
    assert_eq!(
        filter.due(at + IDLE_FLUSH),
        vec![(key(), "Looking at the code".to_string())]
    );
    assert_eq!(filter.next_due(), None);
    // What the idle flush showed is never taken back by a shorter boundary.
    let next = at + IDLE_FLUSH + PARAGRAPH_EVERY;
    assert_eq!(
        filter
            .delta(ReplyStreaming::Paragraph, &key(), "Looking at the code\n\nNow", next)
            .as_deref(),
        Some("Looking at the code\n\n")
    );
}

#[test]
fn the_turn_end_flushes_what_is_held() {
    let mut filter = ReplyFilter::default();
    let start = Instant::now();
    let sub: Key = ("s:0".into(), Some("toolu_1".into()));
    filter.delta(ReplyStreaming::Paragraph, &key(), "Main half", start);
    filter.delta(ReplyStreaming::Paragraph, &sub, "Sub half", start);
    // The main answer's turn ends: its text shows, the sub-agent's stays held.
    assert_eq!(filter.finish(DraftTarget::Lead), vec![(key(), "Main half".to_string())]);
    assert_eq!(filter.finish(DraftTarget::All), vec![(sub, "Sub half".to_string())]);
    assert!(filter.finish(DraftTarget::All).is_empty());
}

#[test]
fn a_final_text_forgets_its_message() {
    let mut filter = ReplyFilter::default();
    filter.delta(ReplyStreaming::Paragraph, &key(), "Half", Instant::now());
    let (id, parent) = key();
    filter.discard(DraftTarget::Item {
        id: &id,
        parent: parent.as_deref(),
    });
    assert_eq!(filter.next_due(), None);
    assert!(filter.finish(DraftTarget::All).is_empty());
}

#[test]
fn a_reloaded_screen_gets_the_shown_text_again() {
    let mut filter = ReplyFilter::default();
    let start = Instant::now();
    filter.delta(ReplyStreaming::Paragraph, &key(), "A.\n\nB", start);
    filter.screen_reloaded(start);
    let resent = filter.due(start + RESEND_AFTER);
    assert_eq!(resent, vec![(key(), "A.\n\n".to_string())]);
    // "B" is still held, for its own idle flush.
    assert!(filter.next_due().is_some());
}

#[test]
fn paragraph_mode() {
    let mut filter = ReplyFilter::default();
    let now = Instant::now();
    assert_eq!(filter.delta(ReplyStreaming::Paragraph, &key(), "One", now), None);
    assert_eq!(
        filter
            .delta(ReplyStreaming::Paragraph, &key(), "One.\n\nTwo", now)
            .as_deref(),
        Some("One.\n\n")
    );
}

#[test]
fn whole_reply_mode() {
    let mut filter = ReplyFilter::default();
    let now = Instant::now();
    assert_eq!(filter.delta(ReplyStreaming::Whole, &key(), "One.\n\nTwo", now), None);
    // No idle flush: the reply shows at its end.
    assert_eq!(filter.next_due(), None);
    assert!(filter.due(now + IDLE_FLUSH * 10).is_empty());
    // A stop or an error shows what was written.
    assert_eq!(
        filter.finish(DraftTarget::All),
        vec![(key(), "One.\n\nTwo".to_string())]
    );
}

#[test]
fn word_by_word_mode() {
    let mut filter = ReplyFilter::default();
    let now = Instant::now();
    assert_eq!(
        filter.delta(ReplyStreaming::Word, &key(), "On", now).as_deref(),
        Some("On")
    );
    assert_eq!(
        filter.delta(ReplyStreaming::Word, &key(), "One t", now).as_deref(),
        Some("One t")
    );
    assert_eq!(filter.next_due(), None);
    assert!(filter.finish(DraftTarget::All).is_empty());
}

#[test]
fn a_mode_change_applies_to_the_next_text() {
    let mut filter = ReplyFilter::default();
    let now = Instant::now();
    assert_eq!(filter.delta(ReplyStreaming::Paragraph, &key(), "Half", now), None);
    assert_eq!(
        filter.delta(ReplyStreaming::Word, &key(), "Half more", now).as_deref(),
        Some("Half more")
    );
}

#[test]
fn the_stored_ids_read_back() {
    for mode in ReplyStreaming::ALL {
        let id = serde_json::to_value(mode).unwrap_or_default();
        assert_eq!(ReplyStreaming::parse(id.as_str().unwrap_or_default()), Some(mode));
        assert_eq!(ReplyStreaming::from_u8(mode.to_u8()), mode);
    }
    assert_eq!(ReplyStreaming::parse("token"), None);
}

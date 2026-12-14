use super::{Mentioned, content, display, spans, token_of};

#[test]
fn finds_sessions_files_and_folders_as_the_menu_writes_them() {
    let text = "Go on from [Fix the login](session:t_9f2c) with @src/app.ts, @\"my notes/\" and @here.";
    let found: Vec<(&str, Mentioned)> = spans(text)
        .into_iter()
        .map(|span| (&text[span.range.clone()], span.mentioned))
        .collect();
    assert_eq!(
        found,
        [
            ("[Fix the login](session:t_9f2c)", Mentioned::Session("t_9f2c".into())),
            ("@src/app.ts", Mentioned::File("src/app.ts".into())),
            ("@\"my notes/\"", Mentioned::Folder("my notes/".into())),
        ]
    );
}

#[test]
fn an_email_a_name_and_a_broken_link_are_not_mentions() {
    assert!(spans("mail me@acme.test or @alice").is_empty());
    assert!(spans("[x](session:) and [y](session:t_1 more)").is_empty());
    assert!(spans("@\"never closed").is_empty());
}

#[test]
fn labels_are_names_and_folders_keep_their_slash() {
    let labels: Vec<String> = spans("@apps/desktop/ @a/b/c.rs [Fix it](session:t_1)")
        .into_iter()
        .map(|span| span.label)
        .collect();
    assert_eq!(labels, ["desktop/", "c.rs", "Fix it"]);
}

#[test]
fn a_pick_becomes_one_token_and_a_number_does_not() {
    let token = token_of("@src/").unwrap();
    assert_eq!(
        (token.id().as_ref(), token.text().as_ref(), token.label().as_ref()),
        ("folder:src/", "@src/", "src/")
    );
    assert!(token_of("#12").is_none());
    assert!(token_of("@src/a.rs @b.rs").is_none());
}

#[test]
fn restored_text_gets_its_pills_back() {
    let text = "see @a/b.rs and [Run](session:t_2)";
    let restored = content(text);
    assert_eq!(restored.text().as_ref(), text);
    assert_eq!(restored.tokens().len(), 2);
    assert_eq!(restored.tokens()[0].range(), 4..11);
}

#[test]
fn a_sent_message_shows_labels_where_the_mentions_were() {
    let (shown, pills) = display("compare @src/a.rs with [Fix](session:t_1) now");
    assert_eq!(
        shown,
        "compare \u{202F}\u{2007}\u{2007}a.rs\u{202F} with \u{202F}\u{2007}\u{2007}Fix\u{202F} now"
    );
    assert_eq!(
        pills
            .iter()
            .map(|pill| shown[pill.range.clone()].trim_matches(['\u{202F}', '\u{2007}']))
            .collect::<Vec<_>>(),
        ["a.rs", "Fix"]
    );
    assert_eq!(
        pills.iter().map(|pill| pill.mentioned.clone()).collect::<Vec<_>>(),
        [Mentioned::File("src/a.rs".into()), Mentioned::Session("t_1".into())]
    );
}

#[test]
fn a_sent_pill_keeps_room_for_its_glyph_before_the_label() {
    let (shown, pills) = display("open @src/");
    let [pill] = pills.as_slice() else {
        panic!("one pill: {pills:?}")
    };
    assert_eq!(&shown[pill.glyph.clone()], "\u{2007}\u{2007}");
    assert!(pill.range.start < pill.glyph.start && pill.glyph.end < pill.range.end);
    assert!(shown[pill.glyph.end..pill.range.end].starts_with("src/"));
    assert_eq!(pill.mentioned, Mentioned::Folder("src/".into()));
}

#[test]
fn a_sent_pill_does_not_break_inside_its_label() {
    let (shown, pills) = display("see [Fix the login](session:t_1)");
    let [pill] = pills.as_slice() else {
        panic!("one pill: {pills:?}")
    };
    assert!(shown[pill.glyph.end..pill.range.end].starts_with("Fix\u{A0}the\u{A0}login"));
    assert!(!shown[pill.range.clone()].contains(' '));
}

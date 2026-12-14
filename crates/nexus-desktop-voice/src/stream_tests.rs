use super::*;

fn writing(prose: &str) -> Answer {
    Answer {
        prose: prose.into(),
        writing: true,
        ..Answer::default()
    }
}

fn done(prose: &str) -> Answer {
    Answer {
        prose: prose.into(),
        end: Some(Ending::Done {
            quiet: "Done. The details are in the session.".into(),
        }),
        ..Answer::default()
    }
}

fn say(reply: Option<VoiceReply>) -> String {
    match reply {
        Some(VoiceReply::Said { say, .. }) => say,
        other => panic!("a spoken end, not {other:?}"),
    }
}

#[test]
fn the_first_sentence_is_said_while_the_answer_still_streams() {
    let mut stream = AnswerStream::brief("session");
    let first = stream.read(writing("I found the bug. It is in"));
    assert!(first.text);
    assert_eq!(first.sentences, ["I found the bug."]);
    assert_eq!(first.end, None, "the turn goes on");
    assert!(!first.paused);
    let next = stream.read(writing("I found the bug. It is in the parser. Fixing"));
    assert_eq!(next.sentences, ["It is in the parser."], "only what is new");
    let end = stream.read(done("I found the bug. It is in the parser. Fixing it now."));
    assert_eq!(end.sentences, ["Fixing it now."]);
    assert_eq!(say(end.end), "", "all of it was said: nothing to add");
}

#[test]
fn a_pause_says_what_is_left_and_lets_the_call_think() {
    let mut stream = AnswerStream::brief("session");
    assert!(stream.read(writing("Let me run the tests")).sentences.is_empty());
    let paused = stream.read(Answer {
        prose: "Let me run the tests".into(),
        ..Answer::default()
    });
    assert_eq!(paused.sentences, ["Let me run the tests."]);
    assert!(paused.paused, "the agent works without writing");
    assert!(!paused.text, "no new text");
}

#[test]
fn the_budget_stops_the_voice_and_the_end_says_where_the_rest_is() {
    let mut stream = AnswerStream::brief("session");
    let long = "First point is short. ".repeat(30);
    let said = stream.read(writing(&long));
    let spoken: usize = said.sentences.iter().map(|sentence| sentence.chars().count() + 1).sum();
    assert!(spoken <= BRIEF_CHARS + 1, "{spoken}");
    assert!(!said.sentences.is_empty());
    assert!(
        stream.read(writing(&format!("{long}More.  "))).sentences.is_empty(),
        "spent"
    );
    let end = stream.read(done(&format!("{long}More. ")));
    assert!(end.sentences.is_empty());
    assert_eq!(say(end.end), "The rest is in the session.", "said once, at the end");
}

#[test]
fn a_first_sentence_too_long_alone_is_cut_short() {
    let mut stream = AnswerStream::brief("chat");
    let one = format!("{}.", "word ".repeat(100));
    let said = stream.read(done(&one));
    assert_eq!(said.sentences.len(), 1);
    assert!(said.sentences[0].ends_with('…'));
    assert_eq!(say(said.end), "The rest is in the chat.");
}

#[test]
fn code_and_tables_are_named_not_read() {
    let mut stream = AnswerStream::brief("side chat");
    let said = stream.read(done(
        "Run this:\n\n```sh\ncargo test --all\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nThat's it.",
    ));
    assert_eq!(
        said.sentences,
        [
            "Run this:",
            "The code is in the side chat.",
            "The table is in the side chat.",
            "That's it."
        ]
    );
    assert!(!stream.said().contains("cargo"));
}

#[test]
fn an_end_with_nothing_said_says_its_quiet_line_or_how_it_broke() {
    assert_eq!(
        say(AnswerStream::brief("session").read(done("")).end),
        "Done. The details are in the session."
    );
    let stopped = VoiceReply::Said {
        say: "The agent stopped before it finished.".into(),
        needs_you: false,
        messages: Vec::new(),
    };
    let mut stream = AnswerStream::brief("session");
    let end = stream.read(Answer {
        prose: "Half done.".into(),
        end: Some(Ending::Broke(stopped.clone())),
        ..Answer::default()
    });
    assert_eq!(end.sentences, ["Half done."]);
    assert_eq!(end.end, Some(stopped), "after the prose said");
}

#[test]
fn a_text_that_shrinks_or_is_rewritten_adds_nothing() {
    let mut stream = AnswerStream::brief("session");
    assert_eq!(stream.grow("One. Two"), ["One."]);
    assert!(stream.grow("One.").is_empty(), "a stream landing for a moment");
    assert!(stream.grow("Something else. Entirely.").is_empty());
    assert_eq!(stream.grow("One. Two. Three"), ["Two."]);
}

#[test]
fn the_whole_answer_is_said_without_a_budget() {
    let mut stream = AnswerStream::whole();
    let long = "First point is short. ".repeat(30);
    let mut said = stream.push(&long);
    said.extend(stream.flush());
    assert_eq!(said.len(), 30);
    assert_eq!(stream.closing(), None);
}

#[test]
fn a_stream_landing_does_not_cut_the_sentence_under_way() {
    let mut stream = AnswerStream::brief("session");
    assert_eq!(stream.read(writing("A timeout. The")).sentences, ["A timeout."]);
    // The stream is gone, and its message has not landed yet.
    let landing = stream.read(Answer::default());
    assert!(landing.sentences.is_empty());
    assert!(!landing.paused);
    let landed = stream.read(Answer {
        prose: "A timeout. The runner waits.".into(),
        ..Answer::default()
    });
    assert_eq!(landed.sentences, ["The runner waits."]);
    assert!(landed.paused);
}

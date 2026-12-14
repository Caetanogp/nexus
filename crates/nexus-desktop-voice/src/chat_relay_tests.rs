use super::*;
use crate::stream::AnswerStream;

fn asked(text: &str) -> Line<'_> {
    Line {
        user: true,
        text,
        streaming: false,
        stopped: false,
        error: None,
    }
}

fn answer(text: &str, streaming: bool) -> Line<'_> {
    Line {
        user: false,
        text,
        streaming,
        stopped: false,
        error: None,
    }
}

/// What a turn says when its answer is read once whole: its sentences, and its end.
fn said(relay: &ChatRelay, lines: &[Line]) -> (Vec<String>, VoiceReply) {
    let answer = relay.follow(lines, false).expect("an answer");
    let said = AnswerStream::brief(PLACE).read(answer);
    (said.sentences, said.end.expect("ended"))
}

fn say(reply: VoiceReply) -> String {
    match reply {
        VoiceReply::Said { say, needs_you, .. } => {
            assert!(!needs_you);
            say
        }
        VoiceReply::Problem { text, .. } => panic!("a spoken end, not the problem {text}"),
    }
}

#[test]
fn the_answer_to_the_spoken_message_is_said_as_it_streams() {
    let relay = ChatRelay::new(1, 2);
    let mut stream = AnswerStream::brief(PLACE);
    let mut lines = vec![
        asked("Earlier"),
        answer("An earlier answer.", false),
        asked("What is Nexus?"),
        answer("Nexus is a workbench. It runs", true),
    ];
    let first = stream.read(relay.follow(&lines, false).expect("streaming"));
    assert_eq!(first.sentences, ["Nexus is a workbench."], "before the answer ends");
    assert_eq!(first.end, None);
    lines[3] = answer("Nexus is a workbench. It runs agents.", false);
    let end = stream.read(relay.follow(&lines, false).expect("ended"));
    assert_eq!(end.sentences, ["It runs agents."]);
    assert_eq!(say(end.end.expect("ended")), "");
}

#[test]
fn the_chat_saying_the_answer_ended_ends_it() {
    let lines = vec![asked("go"), answer("Half", true)];
    let ended = ChatRelay::new(1, 0).follow(&lines, true).expect("an answer");
    assert!(!ended.writing);
    assert!(ended.end.is_some());
}

#[test]
fn a_message_waiting_in_the_queue_is_not_answered_yet() {
    let relay = ChatRelay::new(1, 2);
    let lines = vec![asked("Earlier"), answer("Still going", true)];
    assert_eq!(
        relay.follow(&lines, false),
        None,
        "the earlier answer streams, the spoken one waits"
    );
    assert_eq!(
        ChatRelay::new(1, 9).follow(&lines, false),
        None,
        "messages reloaded fewer"
    );
}

#[test]
fn a_long_answer_says_the_rest_is_in_the_chat() {
    let long = "First point is short. ".repeat(30);
    let lines = vec![asked("go"), answer(&long, false)];
    assert_eq!(say(said(&ChatRelay::new(1, 0), &lines).1), "The rest is in the chat.");
    let empty = vec![asked("go"), answer("", false)];
    assert_eq!(
        say(said(&ChatRelay::new(1, 0), &empty).1),
        "Done. The details are in the chat."
    );
}

#[test]
fn a_stopped_and_a_failed_answer_are_said_plainly() {
    let mut stopped = answer("Half way.", false);
    stopped.stopped = true;
    let (sentences, end) = said(&ChatRelay::new(1, 0), &[asked("go"), stopped]);
    assert_eq!(sentences, ["Half way."]);
    assert_eq!(say(end), STOPPED);
    let mut failed = answer("", false);
    failed.error = Some("\nThe model is overloaded");
    assert_eq!(
        say(said(&ChatRelay::new(1, 0), &[asked("go"), failed]).1),
        "The answer failed: The model is overloaded. It's in the chat."
    );
}

#[test]
fn the_panels_chat_has_nothing_to_say_for_an_empty_answer_and_shows_a_failure() {
    let empty = vec![asked("go"), answer("", false)];
    assert_eq!(say(said(&ChatRelay::panel(1, 0), &empty).1), CHAT_EMPTY);
    let mut failed = answer("", false);
    failed.error = Some("\nRate limited");
    assert!(matches!(
        said(&ChatRelay::panel(1, 0), &[asked("go"), failed]).1,
        VoiceReply::Problem { text, .. } if text.starts_with("The answer failed: Rate limited")
    ));
}

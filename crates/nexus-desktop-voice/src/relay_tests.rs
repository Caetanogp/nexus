use nexus_workbench::event::{Decision, TurnStatus};

use super::*;
use crate::fakes::{approval, tool, turn, user};
use crate::stream::{AnswerStream, BRIEF_CHARS, Said};

/// A turn followed read after read, through the same cut the call uses.
struct Follow {
    relay: Relay,
    stream: AnswerStream,
}

impl Follow {
    fn new(relay: Relay) -> Follow {
        let place = relay.place;
        Follow {
            relay,
            stream: AnswerStream::brief(place),
        }
    }

    fn read(&mut self, blocks: &[Block], streaming: Option<&str>) -> Option<Said> {
        self.relay
            .follow(blocks, streaming)
            .map(|answer| self.stream.read(answer))
    }
}

/// What the turn says at its end, read once whole.
fn ended(relay: Relay, blocks: &[Block]) -> (Vec<String>, String) {
    let said = Follow::new(relay).read(blocks, None).expect("read");
    let end = match said.end {
        Some(VoiceReply::Said { say, .. }) => say,
        other => panic!("an end, not {other:?}"),
    };
    (said.sentences, end)
}

#[test]
fn a_spoken_turn_goes_to_the_session_as_typed() {
    assert_eq!(session_message("  run the tests again \n"), "run the tests again");
}

#[test]
fn the_first_sentence_is_said_while_the_agent_still_writes() {
    let mut follow = Follow::new(Relay::new(1, 10));
    let blocks = vec![
        user(4, "earlier"),
        Block::Text("Old answer.".into()),
        user(11, "run the tests"),
    ];
    let said = follow.read(&blocks, Some("I'll run them now. Then")).expect("read");
    assert_eq!(said.sentences, ["I'll run them now."], "before the turn ends");
    assert_eq!(said.end, None);
    assert!(!said.paused);
}

#[test]
fn only_the_agents_prose_is_said_never_its_tools_thinking_or_sub_agents() {
    let mut follow = Follow::new(Relay::new(1, 10));
    let mut blocks = vec![
        user(11, "run the tests"),
        Block::Thinking("I should run cargo test with --all".into(), None),
        Block::Text("Running the tests.".into()),
        tool("Bash"),
        Block::Inside {
            path: vec!["agent".into()],
            block: Box::new(Block::Text("A sub-agent's notes.".into())),
        },
    ];
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(said.sentences, ["Running the tests."]);
    assert!(said.paused, "a tool runs: the call thinks");
    blocks.push(Block::Text(
        "**All 42 tests pass.** Here is the command:\n\n```sh\ncargo test\n```".into(),
    ));
    blocks.push(turn(14, TurnStatus::Completed));
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(
        said.sentences,
        [
            "All 42 tests pass.",
            "Here is the command:",
            "The code is in the session."
        ]
    );
    assert_eq!(
        said.end,
        Some(VoiceReply::Said {
            say: String::new(),
            needs_you: false,
            messages: Vec::new()
        })
    );
}

#[test]
fn a_message_that_landed_while_its_stream_is_held_is_said_once() {
    let mut follow = Follow::new(Relay::new(1, 10));
    let mut blocks = vec![user(11, "go")];
    let said = follow.read(&blocks, Some("First. Second")).expect("read");
    assert_eq!(said.sentences, ["First."]);
    blocks.push(Block::Text("First. Second.".into()));
    let said = follow.read(&blocks, Some("First. Second.")).expect("read");
    assert!(said.sentences.is_empty(), "{:?}", said.sentences);
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(said.sentences, ["Second."]);
}

#[test]
fn nothing_is_followed_until_the_message_is_read() {
    let mut relay = Relay::new(1, 10);
    // Not read yet: a queued message is no `User` block.
    let queued = vec![
        user(4, "earlier"),
        Block::Queued {
            seq: 11,
            text: "fix it".into(),
        },
    ];
    assert_eq!(relay.follow(&queued, Some("An earlier turn's words.")), None);
}

#[test]
fn a_long_turn_is_said_within_the_budget_then_where_the_rest_is() {
    let mut follow = Follow::new(Relay::new(1, 10));
    let long = "First point is short. ".repeat(30);
    let mut blocks = vec![user(11, "go"), Block::Text(long.clone()), tool("Edit")];
    let said = follow.read(&blocks, None).expect("read");
    let spoken: usize = said.sentences.iter().map(|sentence| sentence.chars().count() + 1).sum();
    assert!(spoken <= BRIEF_CHARS + 1);
    blocks.push(Block::Text("More narration. And more.".into()));
    assert!(follow.read(&blocks, None).expect("read").sentences.is_empty(), "spent");
    blocks.push(turn(20, TurnStatus::Completed));
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(
        said.end,
        Some(VoiceReply::Said {
            say: "The rest is in the session.".into(),
            needs_you: false,
            messages: Vec::new()
        })
    );
}

#[test]
fn a_turn_without_words_an_interrupted_one_and_a_failed_one_are_said_plainly() {
    let silent = vec![user(11, "go"), tool("Bash"), turn(12, TurnStatus::Completed)];
    assert_eq!(ended(Relay::new(1, 10), &silent).1, done(SESSION));
    let stopped = vec![user(11, "go"), turn(12, TurnStatus::Interrupted)];
    assert_eq!(ended(Relay::new(1, 10), &stopped).1, STOPPED);
    let half = vec![
        user(11, "go"),
        Block::Text("Half way.".into()),
        turn(12, TurnStatus::Interrupted),
    ];
    assert_eq!(
        ended(Relay::new(1, 10), &half),
        (vec!["Half way.".to_string()], STOPPED.to_string()),
        "what was written, then how it stopped"
    );
    let failed = vec![
        user(11, "go"),
        Block::Error("\nRate limited by the provider\nmore".into(), None),
        turn(12, TurnStatus::Error),
    ];
    assert_eq!(
        ended(Relay::new(1, 10), &failed).1,
        "The agent hit an error: Rate limited by the provider. It's in the session."
    );
}

#[test]
fn an_approval_is_said_once_and_left_for_the_person_then_the_turn_goes_on() {
    let mut follow = Follow::new(Relay::new(1, 10));
    let mut blocks = vec![
        user(11, "delete the build folder"),
        Block::Text("I'll remove it.".into()),
        approval("r1", "rm -rf build", None),
    ];
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(said.sentences, ["I'll remove it."]);
    assert_eq!(
        said.waiting.as_deref(),
        Some("The agent needs you in the session: rm -rf build.")
    );
    // The next read says nothing new: the card waits in the session.
    assert_eq!(follow.read(&blocks, None).expect("read").waiting, None);
    // The person allowed it in the session; the turn goes on and ends.
    blocks[2] = approval("r1", "rm -rf build", Some(Decision::Allow));
    blocks.push(Block::Text("Removed the build folder.".into()));
    blocks.push(turn(15, TurnStatus::Completed));
    let said = follow.read(&blocks, None).expect("read");
    assert_eq!(said.sentences, ["Removed the build folder."]);
    assert_eq!(said.waiting, None);
}

#[test]
fn a_linked_sessions_message_is_not_the_persons() {
    let mut relay = Relay::new(1, 10);
    let blocks = vec![
        Block::User {
            seq: 11,
            at: 0,
            text: "from the lead".into(),
            from: Some(nexus_workbench::event::Sender::Session {
                thread_id: "lead".into(),
                title: "Lead".into(),
            }),
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        },
        turn(12, TurnStatus::Completed),
    ];
    assert_eq!(relay.follow(&blocks, None), None);
}

#[test]
fn a_side_chats_turn_names_the_side_chat_as_its_place() {
    let long = "First point is short. ".repeat(30);
    let blocks = vec![user(11, "go"), Block::Text(long), turn(12, TurnStatus::Completed)];
    assert_eq!(
        ended(Relay::in_place(1, 10, "side chat"), &blocks).1,
        "The rest is in the side chat."
    );
    let silent = vec![user(11, "go"), turn(12, TurnStatus::Completed)];
    assert_eq!(
        ended(Relay::in_place(1, 10, "side chat"), &silent).1,
        "Done. The details are in the side chat."
    );
}

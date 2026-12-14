//! Voice in a Code session, without GPUI: each turn the person speaks goes to the session's agent as their message,
//! exactly as typed, and Nexus says the agent's answer as it streams (`stream.rs`). The session's transcript
//! (`code::Block`s) and the text the agent is still writing are the only sources: the relay watches them for the
//! person's message, then reads the turn after it. Only the agent's prose is said: never its tools, their output, its
//! thinking or a sub-agent's work.
//!
//! Voice never approves anything here either. A tool approval or a question the agent asks stays a card in the
//! session; the call only says that it waits there.
//!
//! The chats relay the same way (`chat_relay.rs`): each spoken turn is a message in the chat, and its answer is said as
//! it streams.

use nexus_desktop_models::code_blocks::Block;
use nexus_workbench::event::TurnStatus;

use super::call::VoiceReply;
use super::spoken::{clip, sentence};
use super::stream::{Answer, Ending};

/// Where the voice says the rest of an answer is, in a Code session.
pub const SESSION: &str = "session";
/// Where the voice says the rest of an answer is, in a chat (the main chat, the panel's chat).
pub const CHAT: &str = "chat";
const STOPPED: &str = "The agent stopped before it finished.";
/// What Nexus says for a chat answer stopped before it finished.
pub const CHAT_STOPPED: &str = "The answer stopped before it finished.";
/// What Nexus says in the panel's chat for an answer with no words.
pub const CHAT_EMPTY: &str = "Nexus had nothing to say to that.";

/// What a spoken turn sends to the session: the words as the person said them, as if typed in the composer.
pub fn session_message(words: &str) -> String {
    words.trim().to_string()
}

/// One spoken turn on its way through the session: sent after event `since`, answered as call turn `turn`.
#[derive(Clone, Debug, PartialEq)]
pub struct Relay {
    pub turn: u64,
    since: i64,
    /// What the voice calls the place the answer is in: [`SESSION`], or a side chat.
    place: &'static str,
    /// The approval already said, by its request id, so the next read does not say it again.
    said_waiting: Option<String>,
}

impl Relay {
    /// A turn sent when the transcript's last event was `since`.
    pub fn new(turn: u64, since: i64) -> Relay {
        Relay::in_place(turn, since, SESSION)
    }

    /// [`Relay::new`] for a log the voice names `place` ("side chat").
    pub fn in_place(turn: u64, since: i64, place: &'static str) -> Relay {
        Relay {
            turn,
            since,
            place,
            said_waiting: None,
        }
    }

    /// What the session shows of this turn now: its prose so far, with `streaming`, the text the agent is still
    /// writing; a card that waits; and its end. None before the agent read the message.
    pub fn follow(&mut self, blocks: &[Block], streaming: Option<&str>) -> Option<Answer> {
        // The person's message, the first one after the send. Before the agent reads it, it is not a `User` block.
        let sent = blocks
            .iter()
            .position(|block| matches!(block, Block::User { seq, from: None, .. } if *seq > self.since))?;
        let after = &blocks[sent + 1..];
        let mut texts: Vec<&str> = Vec::new();
        let mut error: Option<&str> = None;
        let mut text_last = false;
        let mut end = None;
        for block in after {
            text_last = false;
            match block {
                Block::Text(text) => {
                    texts.push(text);
                    text_last = true;
                }
                Block::Error(text, _) => error = Some(text),
                Block::Turn { status, .. } => {
                    end = Some(ending(*status, error, self.place));
                    break;
                }
                _ => {}
            }
        }
        let streaming = streaming.filter(|text| end.is_none() && !text.trim().is_empty());
        if let (Some(stream), true) = (streaming, text_last) {
            // The message being written landed while its stream is still held: it is said once.
            if texts.last().is_some_and(|last| stream.starts_with(last.trim())) {
                texts.pop();
            }
        }
        let mut prose = texts.join("\n\n");
        if let Some(stream) = streaming {
            if !prose.is_empty() {
                prose.push_str("\n\n");
            }
            prose.push_str(stream);
        }
        let waiting = if end.is_none() { self.waiting(after) } else { None };
        Some(Answer {
            prose,
            writing: streaming.is_some(),
            waiting,
            end,
        })
    }

    /// The line for an approval or a question still unanswered (a sub-agent's included), the first time it shows.
    fn waiting(&mut self, after: &[Block]) -> Option<String> {
        let (request_id, summary) = after.iter().rev().find_map(|block| match block.inner() {
            Block::Approval {
                request_id,
                summary,
                answer: None,
                ..
            } => Some((request_id, summary)),
            _ => None,
        })?;
        if self.said_waiting.as_deref() == Some(request_id.as_str()) {
            return None;
        }
        self.said_waiting = Some(request_id.clone());
        Some(waiting(summary, self.place))
    }
}

/// How a turn that ended is said: done when no prose was said, or how it stopped.
fn ending(status: TurnStatus, error: Option<&str>, place: &str) -> Ending {
    let say = match status {
        TurnStatus::Completed => return Ending::Done { quiet: done(place) },
        TurnStatus::Interrupted => STOPPED.into(),
        TurnStatus::Error => match error.and_then(|error| error.lines().find(|line| !line.trim().is_empty())) {
            Some(line) => format!(
                "The agent hit an error: {} It's in the {place}.",
                sentence(&clip(line.trim(), 120))
            ),
            None => STOPPED.into(),
        },
    };
    Ending::Broke(VoiceReply::Said {
        say,
        needs_you: false,
        messages: Vec::new(),
    })
}

/// What Nexus says while the agent waits on a card in the session. It never answers the card.
fn waiting(summary: &str, place: &str) -> String {
    let summary = summary.trim();
    if summary.is_empty() {
        return format!("The agent needs you in the {place}.");
    }
    format!("The agent needs you in the {place}: {}", sentence(&clip(summary, 120)))
}

/// What Nexus says for an answer with nothing to say aloud, in `place`.
pub fn done(place: &str) -> String {
    format!("Done. The details are in the {place}.")
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;

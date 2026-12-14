//! Voice in a chat, without GPUI: the main chat's and the panel's. Each turn the person speaks goes out through the
//! chat's send, exactly as typed, and Nexus says the answer as it streams (`stream.rs`). The open chat's messages are
//! the only source: the relay watches them for the person's message sent after the call's send, then reads the answer
//! to it as it grows, until it ends.

use super::call::VoiceReply;
use super::relay::{CHAT as PLACE, CHAT_EMPTY, CHAT_STOPPED as STOPPED, done};
use super::spoken::{clip, sentence};
use super::stream::{Answer, Ending};

/// One message of the open chat, as far as voice cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    /// The person's message, or else an answer.
    pub user: bool,
    /// The answer's text so far.
    pub text: &'a str,
    pub streaming: bool,
    pub stopped: bool,
    pub error: Option<&'a str>,
}

/// Which chat a relay is in: they word an empty or failed answer differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chat {
    Main,
    Panel,
}

/// One spoken turn on its way through the chat: sent when the chat had `since` messages, answered as call turn `turn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRelay {
    pub turn: u64,
    since: usize,
    chat: Chat,
}

impl ChatRelay {
    /// A turn in the main chat.
    pub fn new(turn: u64, since: usize) -> ChatRelay {
        ChatRelay {
            turn,
            since,
            chat: Chat::Main,
        }
    }

    /// A turn in the panel's chat: an empty answer has nothing to say, a failed one shows as the call's problem.
    pub fn panel(turn: u64, since: usize) -> ChatRelay {
        ChatRelay {
            chat: Chat::Panel,
            ..ChatRelay::new(turn, since)
        }
    }

    /// What the chat shows of this turn's answer now. None while the spoken message waits in the chat's queue. `over`:
    /// the chat says the answer ended, whatever its message says.
    pub fn follow(&self, lines: &[Line], over: bool) -> Option<Answer> {
        let sent = self.since + lines.get(self.since..)?.iter().position(|line| line.user)?;
        let answer = lines.get(sent + 1).filter(|line| !line.user)?;
        let ended = over || !answer.streaming;
        Some(Answer {
            prose: answer.text.to_string(),
            writing: !ended,
            waiting: None,
            end: ended.then(|| self.ending(answer)),
        })
    }

    /// How the answer ended.
    fn ending(&self, answer: &Line) -> Ending {
        if let Some(error) = answer.error {
            let line = error.lines().find(|line| !line.trim().is_empty());
            return Ending::Broke(match (line, self.chat) {
                (Some(line), Chat::Main) => said(format!(
                    "The answer failed: {} It's in the {PLACE}.",
                    sentence(&clip(line.trim(), 120))
                )),
                (Some(line), Chat::Panel) => VoiceReply::Problem {
                    text: format!("The answer failed: {}", sentence(&clip(line.trim(), 120))),
                    offline: false,
                },
                (None, _) => said(STOPPED.into()),
            });
        }
        if answer.stopped {
            return Ending::Broke(said(STOPPED.into()));
        }
        Ending::Done {
            quiet: match self.chat {
                Chat::Main => done(PLACE),
                Chat::Panel => CHAT_EMPTY.into(),
            },
        }
    }
}

fn said(say: String) -> VoiceReply {
    VoiceReply::Said {
        say,
        needs_you: false,
        messages: Vec::new(),
    }
}

#[cfg(test)]
#[path = "chat_relay_tests.rs"]
mod tests;

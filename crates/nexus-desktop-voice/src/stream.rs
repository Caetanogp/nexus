//! An answer said as it streams, in every place voice runs: the Assistant's own ask (`ask.rs`) and each relayed turn,
//! a Code session's, the side chat's, the main chat's and the panel's (`relay.rs`, `chat_relay.rs`). Its text is cut
//! into sentences (`sentences.rs`) and each one goes to the voice as soon as it is whole.
//!
//! A relayed turn reads its place's answer as it grows ([`Answer`]): the agent's prose only, never its tools, their
//! output or its thinking. Code and tables are said as where they are. A relayed answer is said within a budget, as a
//! brief: once it is spent the voice stops, and when the turn ends it says once where the rest is.

use super::call::VoiceReply;
use super::sentences::{Splitter, spoken_in};
use super::spoken::clip;

/// A relayed answer is said up to the sentence that passes this many characters.
pub const BRIEF_CHARS: usize = 280;

/// What a relayed turn's place shows of its answer now. Each read gives all of it so far; the stream says only what is
/// new.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// The answer's prose so far, as one growing Markdown text.
    pub prose: String,
    /// The prose is still being written. False while the agent works on something else, or once it ended.
    pub writing: bool,
    /// A card waits for the person: what Nexus says of it, once. Voice never answers it.
    pub waiting: Option<String>,
    /// The turn ended, and how.
    pub end: Option<Ending>,
}

/// How a relayed turn ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Ending {
    /// As it should: `quiet` is what Nexus says when no prose was said.
    Done { quiet: String },
    /// It stopped or failed: what Nexus says after the prose said, or alone. A problem shows under the captions.
    Broke(VoiceReply),
}

/// The text of an answer, cut into what the voice says as it comes.
#[derive(Debug)]
pub struct AnswerStream {
    splitter: Splitter,
    /// Where the answer is, for the code and tables it names, and for the closing line.
    place: &'static str,
    /// The characters said at most; `None` says it all.
    budget: Option<usize>,
    /// The growing text fed so far ([`AnswerStream::grow`]).
    seen: String,
    /// What it gave the voice.
    said: String,
    /// Prose came past the budget, and was not said.
    left_out: bool,
}

/// What one piece of a relayed answer gives the call.
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    /// The answer's text came in this piece.
    pub text: bool,
    /// The sentences it completed, as the voice says them.
    pub sentences: Vec<String>,
    /// The prose paused: the agent works on something else. The voice ends what it says and waits.
    pub paused: bool,
    /// The card's line, to say once.
    pub waiting: Option<String>,
    /// The turn ended: what the voice says last, after the sentences.
    pub end: Option<VoiceReply>,
}

impl AnswerStream {
    /// The Assistant's answer: all of it is said, and its code is in the thread.
    pub fn whole() -> AnswerStream {
        AnswerStream::new("thread", None)
    }

    /// A relayed answer in `place` ("session", "chat", "side chat"), said within [`BRIEF_CHARS`].
    pub fn brief(place: &'static str) -> AnswerStream {
        AnswerStream::new(place, Some(BRIEF_CHARS))
    }

    fn new(place: &'static str, budget: Option<usize>) -> AnswerStream {
        AnswerStream {
            splitter: Splitter::default(),
            place,
            budget,
            seen: String::new(),
            said: String::new(),
            left_out: false,
        }
    }

    /// The next piece of the answer's text; the sentences it completed.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        let pieces = self.splitter.push(delta);
        self.say(pieces)
    }

    /// The answer's whole text so far: what is new after what came before is pushed. A text that does not continue
    /// what came (shorter while a stream lands, or rewritten) adds nothing.
    pub fn grow(&mut self, text: &str) -> Vec<String> {
        let Some(new) = text.strip_prefix(self.seen.as_str()) else {
            return Vec::new();
        };
        if new.is_empty() {
            return Vec::new();
        }
        let new = new.to_string();
        self.seen.push_str(&new);
        self.push(&new)
    }

    /// The text paused or ended: what is left is whole.
    pub fn flush(&mut self) -> Vec<String> {
        let pieces = self.splitter.finish();
        self.say(pieces)
    }

    /// Whether any of the answer was given to the voice.
    pub fn spoke(&self) -> bool {
        !self.said.is_empty()
    }

    /// What it gave the voice.
    #[cfg(test)]
    pub fn said(&self) -> &str {
        &self.said
    }

    /// The line that says where the rest is, when the budget left prose out.
    pub fn closing(&self) -> Option<String> {
        self.left_out.then(|| format!("The rest is in the {}.", self.place))
    }

    /// One read of a relayed turn's answer: the sentences new in it, whether it paused, the card's line, and the end.
    pub fn read(&mut self, answer: Answer) -> Said {
        let before = self.seen.len();
        let mut sentences = self.grow(&answer.prose);
        let text = self.seen.len() > before;
        // A prose shorter than what came is a stream landing: its text is back with the next read, and the sentence
        // under way is not cut there.
        let current = answer.prose == self.seen;
        if !answer.writing && (current || answer.end.is_some()) {
            sentences.extend(self.flush());
        }
        let end = answer.end.map(|end| self.end(end));
        Said {
            text,
            sentences,
            paused: !answer.writing && current && end.is_none(),
            waiting: answer.waiting,
            end,
        }
    }

    /// What the voice says when the turn ends, after what it said.
    fn end(&self, end: Ending) -> VoiceReply {
        let say = match end {
            Ending::Done { quiet } if !self.spoke() => quiet,
            Ending::Done { .. } => self.closing().unwrap_or_default(),
            Ending::Broke(reply) => return reply,
        };
        VoiceReply::Said {
            say,
            needs_you: false,
            messages: Vec::new(),
        }
    }

    /// The cut pieces as the voice says them, within the budget.
    fn say(&mut self, pieces: Vec<String>) -> Vec<String> {
        let mut out = Vec::new();
        for piece in pieces {
            let sentence = spoken_in(&piece, self.place);
            if sentence.is_empty() {
                continue;
            }
            let Some(sentence) = self.fit(sentence) else {
                continue;
            };
            if !self.said.is_empty() {
                self.said.push(' ');
            }
            self.said.push_str(&sentence);
            out.push(sentence);
        }
        out
    }

    /// The sentence if the budget has room for it: a first sentence too long alone is cut short. Past the budget,
    /// nothing more is said.
    fn fit(&mut self, sentence: String) -> Option<String> {
        let Some(budget) = self.budget else {
            return Some(sentence);
        };
        if self.left_out {
            return None;
        }
        let used = self.said.chars().count();
        let length = sentence.chars().count();
        if used + length <= budget {
            return Some(sentence);
        }
        self.left_out = true;
        (used == 0).then(|| clip(&sentence, budget))
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

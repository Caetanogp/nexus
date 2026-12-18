//! Why a message got no turn: `start`, `begin_turn` and `send_logged` answer with a [`TurnError`]. Callers decide on
//! its kind, never on its words. The text a person or an agent reads stays as it was: [`TurnError`]'s `Display`.

use std::fmt;

use crate::linked::{Halt, halts};

/// The run is at work: another session's message stays in the inbox (`linked::inbox`).
const BUSY: &str = "That session is at work: the message waits in its inbox.";
/// The app is shutting down: the message waits for the next start.
const QUIT: &str = "Nexus is shutting down.";
/// The delivery found a message of its batch no longer waiting: the pump reads the inbox again.
const STALE: &str = "An inbox message changed while it was being delivered.";

/// Why a message got no turn, as a kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnError {
    /// The run is at work, and another session's message never waits in the person's queue.
    Busy,
    /// The app is shutting down.
    Quit,
    /// A halt refused a linked session's message or a result ([`halts::refusal`]).
    Halted(Halt),
    /// An inbox message of the batch no longer waits.
    Stale,
    /// Any other failure, as its text.
    Other(String),
}

pub(crate) type TurnResult<T> = std::result::Result<T, TurnError>;

impl fmt::Display for TurnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TurnError::Busy => BUSY,
            TurnError::Quit => QUIT,
            TurnError::Halted(halt) => halts::refusal(*halt),
            TurnError::Stale => STALE,
            TurnError::Other(text) => text,
        })
    }
}

impl From<String> for TurnError {
    fn from(text: String) -> Self {
        TurnError::Other(text)
    }
}

impl From<&str> for TurnError {
    fn from(text: &str) -> Self {
        TurnError::Other(text.into())
    }
}

impl From<TurnError> for String {
    fn from(error: TurnError) -> Self {
        match error {
            TurnError::Other(text) => text,
            error => error.to_string(),
        }
    }
}

impl From<TurnError> for crate::linked::OrchError {
    fn from(error: TurnError) -> Self {
        String::from(error).into()
    }
}

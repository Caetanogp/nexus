//! Why a call to a host failed, by what it means for the call: it never left, it may have been done, or the host
//! said no. A caller that must decide whether to send a call again matches the kind, never the words.

use std::fmt;

/// A failed call to a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// The call never left this app: there was no connection, or the app stopped it first. Sending it again cannot
    /// do it twice.
    NotSent(String),
    /// The call left, and its answer never came: the host may have done it.
    MaybeApplied(String),
    /// The host answered with an error.
    Refused(String),
}

impl CallError {
    /// The words for the person.
    pub fn message(&self) -> &str {
        match self {
            CallError::NotSent(message) | CallError::MaybeApplied(message) | CallError::Refused(message) => message,
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for CallError {}

/// For a caller that only shows the error.
impl From<CallError> for String {
    fn from(error: CallError) -> String {
        match error {
            CallError::NotSent(message) | CallError::MaybeApplied(message) | CallError::Refused(message) => message,
        }
    }
}

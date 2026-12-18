//! A board's error answers, `{ "error": { "code", "message" } }`, sorted by what a caller does about them.

use std::fmt;

use serde::Deserialize;

/// An error answer: its HTTP status and the board's `code` and `message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    /// `message_not_found`, `revision_conflict`, …; empty when the answer was not the board's JSON.
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 401: the token is missing, expired, or not for this board. Sign in again.
    Unauthorized(ApiError),
    /// 403: the token is good, but it may not do this here.
    Forbidden(ApiError),
    /// 404: no such message, file or route, or one the caller can't read.
    NotFound(ApiError),
    /// 409: the write lost a race and changed nothing. `revision_conflict`: the message changed since it was read.
    Conflict(ApiError),
    /// Any other error answer.
    Api(ApiError),
    /// No answer, or one that isn't readable: a bad URL, the network, a dropped connection.
    Transport(String),
}

impl Error {
    /// The error a non-2xx answer is, from its body.
    pub(crate) fn from_answer(status: u16, body: &[u8]) -> Error {
        #[derive(Deserialize)]
        struct Envelope {
            error: Body,
        }
        #[derive(Deserialize)]
        struct Body {
            code: String,
            #[serde(default)]
            message: String,
        }
        let error = match serde_json::from_slice::<Envelope>(body) {
            Ok(Envelope { error }) => ApiError {
                status,
                code: error.code,
                message: error.message,
            },
            Err(_) => ApiError {
                status,
                code: String::new(),
                message: format!("the board answered {status} without its error"),
            },
        };
        match status {
            401 => Error::Unauthorized(error),
            403 => Error::Forbidden(error),
            404 => Error::NotFound(error),
            409 => Error::Conflict(error),
            _ => Error::Api(error),
        }
    }

    /// Whether asking again can't help: the event feed stops on these. A 4xx, and 501 (the board doesn't do it).
    pub(crate) fn is_final(&self) -> bool {
        match self {
            Error::Transport(_) => false,
            Error::Api(error) => (400..500).contains(&error.status) || error.status == 501,
            _ => true,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unauthorized(error)
            | Error::Forbidden(error)
            | Error::NotFound(error)
            | Error::Conflict(error)
            | Error::Api(error) => write!(f, "board error {} {}: {}", error.status, error.code, error.message),
            Error::Transport(message) => write!(f, "board unreachable: {message}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn transport(error: impl fmt::Display) -> Error {
    Error::Transport(error.to_string())
}

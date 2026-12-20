//! A turn that a passing fault at the agent's provider ended (overloaded, rate limited, a server error, a dropped
//! connection) runs again by itself. It waits a little longer each time, [`WAITS`], and the session shows one quiet
//! line while it waits. After the last try the turn ends with a plain sentence, never the provider's raw reply.
//!
//! The agent CLIs retry a request on their own first. This is the next step: their last try failed too, and the
//! session would otherwise go idle with "API Error: 529 {...}" on screen.

use nexus_task::SpawnBoxed;
use std::time::Duration;

use serde_json::Value;

use crate::event::WbEvent;
use crate::{ByNexus, Workbench};

/// What the log says where a retry's Continue goes to the agent: Nexus runs the turn again, not the person.
pub(crate) const RETRY_NOTICE: &str = "Nexus is running the turn again.";

/// How long each retry waits after the failed turn: three tries over about two minutes.
pub(crate) const WAITS: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(80),
];

/// A passing fault at the agent's provider: the same request can succeed a little later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Overloaded,
    RateLimited,
    ServerError,
    Connection,
}

impl Busy {
    fn of_status(status: u64) -> Option<Self> {
        match status {
            529 => Some(Self::Overloaded),
            429 => Some(Self::RateLimited),
            500 | 502 | 503 | 504 => Some(Self::ServerError),
            _ => None,
        }
    }

    /// From a Claude Code result: its HTTP status (`api_error_status`), else the words of its error ("API Error: 529
    /// {...}", "API Error: Connection error.").
    pub(crate) fn of_claude(status: Option<u64>, text: &str) -> Option<Self> {
        if let Some(status) = status {
            return Self::of_status(status);
        }
        let lower = text.to_ascii_lowercase();
        if let Some(rest) = lower.trim_start().strip_prefix("api error:") {
            let code: String = rest.trim_start().chars().take_while(char::is_ascii_digit).collect();
            if let Ok(status) = code.parse() {
                return Self::of_status(status);
            }
        }
        if lower.contains("overloaded_error") {
            return Some(Self::Overloaded);
        }
        const DROPPED: [&str; 6] = [
            "connection error",
            "request timed out",
            "econnreset",
            "socket hang up",
            "fetch failed",
            "network error",
        ];
        DROPPED
            .iter()
            .any(|words| lower.contains(words))
            .then_some(Self::Connection)
    }

    /// From a Codex turn's `codexErrorInfo`: a name, or an object with one key (`{"httpConnectionFailed":
    /// {"httpStatusCode": 502}}`).
    pub(crate) fn of_codex(info: Option<&Value>) -> Option<Self> {
        let (name, detail) = match info? {
            Value::String(name) => (name.as_str(), None),
            Value::Object(fields) if fields.len() == 1 => {
                let (name, detail) = fields.iter().next()?;
                (name.as_str(), Some(detail))
            }
            _ => return None,
        };
        match name {
            "serverOverloaded" => Some(Self::Overloaded),
            "internalServerError" | "responseTooManyFailedAttempts" => Some(Self::ServerError),
            "responseStreamDisconnected" | "responseStreamConnectionFailed" | "httpConnectionFailed" => {
                // A status the server sent decides: a 401 is no passing fault.
                match detail.and_then(|d| d.get("httpStatusCode")).and_then(Value::as_u64) {
                    Some(status) => Self::of_status(status),
                    None => Some(Self::Connection),
                }
            }
            _ => None,
        }
    }

    /// What happened, in a sentence the person reads. `agent`: whose servers ("Claude", "Codex").
    pub(crate) fn sentence(self, agent: &str) -> String {
        match self {
            Self::Overloaded => format!("{agent}'s servers are overloaded."),
            Self::RateLimited => format!("{agent}'s servers are limiting requests for now."),
            Self::ServerError => format!("{agent}'s servers had an error."),
            Self::Connection => format!("The connection to {agent}'s servers dropped."),
        }
    }
}

/// After a turn that a passing fault ended, with `tries` retries made since the person's message: how long the next
/// one waits (None: no more tries), and what the turn's end says.
pub(crate) fn next(error: &str, tries: usize) -> (Option<Duration>, String) {
    match WAITS.get(tries) {
        Some(wait) => (Some(*wait), format!("{error} Retrying in {} s.", wait.as_secs())),
        None => (
            None,
            format!(
                "{error} Nexus tried {} more times. Send a message to try again.",
                WAITS.len()
            ),
        ),
    }
}

impl Workbench {
    /// After a turn that a passing fault ended at log row `ended`: waits, then sends Continue. Not when the session
    /// moved on meanwhile: the person wrote or stopped it, or archived or settled it.
    pub(crate) fn retry_busy_turn(&self, thread_id: &str, ended: i64, wait: Duration) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = self.clone();
        let id = thread_id.to_string();
        runtime.spawn_boxed(async move {
            tokio::time::sleep(wait).await;
            if !this.busy_retry_due(&id, ended) {
                return;
            }
            let sent = this
                .continue_by_nexus(
                    &id,
                    ByNexus::Notice(Box::new(crate::event::WbEvent::notice(RETRY_NOTICE))),
                )
                .await;
            if let Err(error) = sent {
                eprintln!("nexus-workbench: {id}: the turn could not run again: {error}");
                let _ = this.append(
                    &id,
                    WbEvent::Error {
                        text: "Nexus could not retry the turn.".into(),
                        detail: Some(error.to_string()),
                    },
                );
            }
        });
    }

    fn busy_retry_due(&self, thread_id: &str, ended: i64) -> bool {
        let Ok(record) = self.record(thread_id) else {
            return false;
        };
        if record.summary.dormant() || crate::linked::Halt::of(&record).is_some() {
            return false;
        }
        if let Some(live) = self.live(thread_id) {
            let state = live.state();
            if state.done || !state.turns.is_empty() {
                return false;
            }
        }
        self.reader().events_after(thread_id, ended).is_ok_and(|events| {
            !events
                .iter()
                .any(|e| matches!(e.event, WbEvent::User { .. } | WbEvent::TurnStart { .. }))
        })
    }
}

#[cfg(test)]
#[path = "provider_retry_tests.rs"]
mod tests;

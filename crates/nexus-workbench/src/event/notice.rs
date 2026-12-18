//! What a `Notice` row means to Nexus, apart from its words: its [`NoticeKind`]. Code decides by the kind and never by
//! the text, so a notice can be reworded and nothing else changes. The code that writes a notice gives it its kind
//! ([`NoticeKind::notice`]); readers ask [`WbEvent::notice_kind`].
//!
//! A row logged before kinds existed has none. [`legacy`] reads its kind from the words such rows had, kept there as
//! they were. It is the one place that reads a notice's words: a notice logged now carries its kind, so its words
//! never reach it.

use serde::{Deserialize, Deserializer, Serialize};

use super::WbEvent;

pub(crate) mod legacy;

#[cfg(test)]
mod tests;

/// What a `Notice` row means. A notice with none only says something to the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum NoticeKind {
    /// A stop of the host cut the session's turn. A restart may resume it (`restart_resume`).
    Cut { by: Cut },
    /// Nexus resumed the session's turn by itself, after a restart or a crash (`restart_resume`).
    Resumed { after: Resumed },
    /// The person restarted the agent: its next message starts a new process.
    AgentRestarted,
    /// The agent stopped between turns, and what it left running in the background stopped with it.
    BackgroundEnded,
    /// The session moved into a new worktree (`moving`): its agent is told at its next start.
    Moved,
    /// Nexus interrupted an automatic turn at the crew's spend cap (`linked::spend`).
    SpendStop,
    /// The agent compacted its conversation to fit its context window.
    Compacted,
    /// An event that Gateway's history did not keep: its place. Only a reader of that history writes it.
    Omitted,
    /// A watched command ended (`terminal::watch`).
    Watch(WatchNotice),
}

/// Which stop cut a turn ([`NoticeKind::Cut`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cut {
    /// The host died mid-turn, and its next start found the turn open (`recover`).
    Closed,
    /// The app quit.
    Quit,
    /// The machine shut down under the host: it slept, rebooted or updated.
    MachineStop,
}

/// What a turn resumed after ([`NoticeKind::Resumed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Resumed {
    /// Nexus started again after the app quit or the host died.
    Restart,
    /// The machine started again after it shut down.
    MachineRestart,
    /// The agent crashed.
    Crash,
}

/// A watched command's end, as its notice says it ([`NoticeKind::Watch`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchNotice {
    /// The command's execution id.
    pub id: String,
    /// The name the agent saw (`terminal::watch::notice_name`); empty when it had none.
    pub name: String,
    pub end: WatchEnd,
    /// False for a row that says the agent was not told.
    pub delivered: bool,
}

/// How a watched command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchEnd {
    /// It exited with this code.
    Exited(u32),
    /// The person stopped it, or the session's scope changed.
    Stopped,
    /// Its exit status could not be read.
    NoCode,
}

impl NoticeKind {
    /// The `Notice` row of this kind that says `text`.
    pub fn notice(self, text: impl Into<String>) -> WbEvent {
        WbEvent::Notice {
            text: text.into(),
            kind: Some(self),
        }
    }

    /// The agent's process ended with this notice, and did not crash: what it ran in the background ended with it.
    pub fn process_ended(&self) -> bool {
        matches!(
            self,
            NoticeKind::Cut { .. } | NoticeKind::AgentRestarted | NoticeKind::BackgroundEnded
        )
    }

    /// Nexus resumed the turn by itself.
    pub fn resumed(&self) -> bool {
        matches!(self, NoticeKind::Resumed { .. })
    }
}

impl WbEvent {
    /// A `Notice` row with no kind: it only says `text` to the person.
    pub fn notice(text: impl Into<String>) -> WbEvent {
        WbEvent::Notice {
            text: text.into(),
            kind: None,
        }
    }

    /// What a `Notice` row means: the kind it was logged with, or for a row logged before kinds, the kind its words had
    /// ([`legacy::kind`]). None for any other event, and for a notice that only says something.
    pub fn notice_kind(&self) -> Option<NoticeKind> {
        match self {
            WbEvent::Notice { kind: Some(kind), .. } => Some(kind.clone()),
            WbEvent::Notice { text, kind: None } => legacy::kind(text),
            _ => None,
        }
    }
}

/// Reads a kind this build does not know as none, so a newer host's row still reads, with its words.
pub(super) fn known<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<NoticeKind>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

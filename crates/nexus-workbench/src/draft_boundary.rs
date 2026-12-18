//! Draft settlement for publication, the live snapshot and Desktop's transcript.

use std::collections::HashMap;

use crate::event::{TaskStatus, WbEvent};

/// A draft is identified by its message and optional sub-agent call.
pub(crate) type DraftKey = (String, Option<String>);

/// Which drafts an event affects.
#[derive(Clone, Copy)]
pub enum DraftTarget<'a> {
    Item { id: &'a str, parent: Option<&'a str> },
    Lead,
    Child(&'a str),
    All,
}

impl DraftTarget<'_> {
    /// Check the message identity against this target.
    pub fn matches(self, id: &str, parent: Option<&str>) -> bool {
        match self {
            Self::Item {
                id: ended,
                parent: owner,
            } => id == ended && parent == owner,
            Self::Lead => parent.is_none(),
            Self::Child(call) => parent == Some(call),
            Self::All => true,
        }
    }

    pub(crate) fn remove_from<T>(self, drafts: &mut HashMap<DraftKey, T>) {
        match self {
            Self::Item { id, parent } => {
                drafts.remove(&(id.to_owned(), parent.map(str::to_owned)));
            }
            Self::Lead | Self::Child(_) | Self::All => {
                drafts.retain(|(id, parent), _| !self.matches(id, parent.as_deref()));
            }
        }
    }
}

pub(crate) enum Publication {
    Keep,
    Discard,
    Flush,
}

pub(crate) enum Snapshot {
    Resume,
    Retire,
    EndLead,
    Stop(ReplyStop),
}

#[derive(Clone, Copy)]
pub(crate) enum ReplyStop {
    Lead,
    Run,
}

enum Transcript {
    Live,
    LiveAndHistory,
}

/// How a live event settles drafts in each consumer.
pub struct DraftBoundary<'a> {
    pub target: DraftTarget<'a>,
    pub(crate) publication: Publication,
    pub(crate) snapshot: Snapshot,
    transcript: Transcript,
}

impl<'a> DraftBoundary<'a> {
    /// Classify events that affect drafts.
    pub fn of(event: &'a WbEvent) -> Option<Self> {
        let (target, publication, snapshot, transcript) = match event {
            WbEvent::Text { id, parent, .. } => (
                DraftTarget::Item {
                    id,
                    parent: parent.as_deref(),
                },
                Publication::Discard,
                Snapshot::Retire,
                Transcript::LiveAndHistory,
            ),
            // A new turn clears old Desktop lead text and reopens snapshot input.
            WbEvent::TurnStart { .. } => (DraftTarget::Lead, Publication::Keep, Snapshot::Resume, Transcript::Live),
            WbEvent::TurnEnd { .. } => return Some(Self::turn_end()),
            WbEvent::Task {
                tool_use_id: Some(call),
                status: TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Stopped,
                ..
            } => (
                DraftTarget::Child(call),
                Publication::Flush,
                Snapshot::Retire,
                Transcript::Live,
            ),
            WbEvent::Error { .. } | WbEvent::Session { .. } => {
                (DraftTarget::All, Publication::Flush, Snapshot::Retire, Transcript::Live)
            }
            WbEvent::Task { tool_use_id: None, .. }
            | WbEvent::Task {
                status: TaskStatus::Running,
                ..
            }
            | WbEvent::User { .. }
            | WbEvent::InboxSent { .. }
            | WbEvent::InboxEdited { .. }
            | WbEvent::InboxState { .. }
            | WbEvent::AgentSwitched { .. }
            | WbEvent::ModeChanged { .. }
            | WbEvent::WatchTurn { .. }
            | WbEvent::Thinking { .. }
            | WbEvent::Tool { .. }
            | WbEvent::ToolResult { .. }
            | WbEvent::Approval { .. }
            | WbEvent::ApprovalResolved { .. }
            | WbEvent::Usage { .. }
            | WbEvent::BackgroundTasks { .. }
            | WbEvent::Connection { .. }
            | WbEvent::Commands { .. }
            | WbEvent::Setup { .. }
            | WbEvent::QueueCancel { .. }
            | WbEvent::QueueEdit { .. }
            | WbEvent::QueueDelivered { .. }
            | WbEvent::QueueDropped { .. }
            | WbEvent::QueueMove { .. }
            | WbEvent::QueueSteer { .. }
            | WbEvent::QueueNoticeHold { .. }
            | WbEvent::Read { .. }
            | WbEvent::Revert { .. }
            | WbEvent::Rewind { .. }
            | WbEvent::Notice { .. }
            | WbEvent::VoiceCall(_)
            | WbEvent::Receipt(_) => return None,
        };
        Some(Self {
            target,
            publication,
            snapshot,
            transcript,
        })
    }

    pub(crate) fn turn_end() -> Self {
        Self {
            target: DraftTarget::Lead,
            publication: Publication::Discard,
            snapshot: Snapshot::EndLead,
            transcript: Transcript::Live,
        }
    }

    pub(crate) fn stop(stop: ReplyStop) -> Self {
        Self {
            target: match stop {
                ReplyStop::Lead => DraftTarget::Lead,
                ReplyStop::Run => DraftTarget::All,
            },
            publication: Publication::Flush,
            snapshot: Snapshot::Stop(stop),
            transcript: Transcript::Live,
        }
    }

    /// Only final text in a transcript read can retire a current draft.
    pub fn after_history_read(self) -> Option<DraftTarget<'a>> {
        match self.transcript {
            Transcript::Live => None,
            Transcript::LiveAndHistory => Some(self.target),
        }
    }
}

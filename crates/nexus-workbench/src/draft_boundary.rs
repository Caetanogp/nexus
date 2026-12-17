//! Draft settlement for publication, the live snapshot and Desktop's transcript.

use std::collections::HashMap;

use crate::event::{TaskStatus, WbEvent};

pub(crate) type DraftKey = (String, Option<String>);

#[derive(Clone, Copy)]
pub enum DraftTarget<'a> {
    Item { id: &'a str, parent: Option<&'a str> },
    Lead,
    LeadItems(&'a [String]),
    Child(&'a str),
    All,
}

impl DraftTarget<'_> {
    pub fn matches(self, id: &str, parent: Option<&str>) -> bool {
        match self {
            Self::Item {
                id: ended,
                parent: owner,
            } => id == ended && parent == owner,
            Self::Lead => parent.is_none(),
            Self::LeadItems(ids) => parent.is_none() && ids.iter().any(|candidate| candidate == id),
            Self::Child(call) => parent == Some(call),
            Self::All => true,
        }
    }

    pub(crate) fn remove_from<T>(self, drafts: &mut HashMap<DraftKey, T>) {
        match self {
            Self::Item { id, parent } => {
                drafts.remove(&(id.to_owned(), parent.map(str::to_owned)));
            }
            Self::Lead | Self::LeadItems(_) | Self::Child(_) | Self::All => {
                drafts.retain(|(id, parent), _| !self.matches(id, parent.as_deref()));
            }
        }
    }
}

pub(crate) enum Publication {
    Keep,
    Discard,
    Withdraw,
    Flush,
}

pub(crate) enum Snapshot {
    Abandon,
    PauseLead { until_turn_end: bool },
    Resume,
    EndLead,
    Retire,
}

enum Transcript {
    Live,
    LiveAndHistory,
}

pub struct DraftBoundary<'a> {
    pub target: DraftTarget<'a>,
    pub(crate) publication: Publication,
    pub(crate) snapshot: Snapshot,
    transcript: Transcript,
}

impl<'a> DraftBoundary<'a> {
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
            WbEvent::TurnStart { .. } => (DraftTarget::Lead, Publication::Keep, Snapshot::Resume, Transcript::Live),
            WbEvent::TurnEnd { .. } => return Some(Self::turn_end()),
            WbEvent::Task {
                tool_use_id: Some(call),
                status,
                ..
            } if *status != TaskStatus::Running => (
                DraftTarget::Child(call),
                Publication::Flush,
                Snapshot::Retire,
                Transcript::Live,
            ),
            WbEvent::Error { .. } | WbEvent::Session { .. } => {
                (DraftTarget::All, Publication::Flush, Snapshot::Retire, Transcript::Live)
            }
            WbEvent::Task { .. }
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

    pub(crate) fn interruption(target: DraftTarget<'a>) -> Self {
        Self {
            target,
            publication: Publication::Withdraw,
            snapshot: Snapshot::Abandon,
            transcript: Transcript::Live,
        }
    }

    pub(crate) fn lead_stop(until_turn_end: bool) -> Self {
        Self {
            target: DraftTarget::Lead,
            publication: Publication::Flush,
            snapshot: Snapshot::PauseLead { until_turn_end },
            transcript: Transcript::Live,
        }
    }

    pub(crate) fn turn_end() -> Self {
        Self {
            target: DraftTarget::Lead,
            publication: Publication::Discard,
            snapshot: Snapshot::EndLead,
            transcript: Transcript::Live,
        }
    }

    pub fn after_history_read(self) -> Option<DraftTarget<'a>> {
        match self.transcript {
            Transcript::Live => None,
            Transcript::LiveAndHistory => Some(self.target),
        }
    }
}

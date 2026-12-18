//! A queued message being rewritten in the composer. The app starts, saves and ends the edit
//! (`workspace/queued_edit.rs`); its rules are `nexus_desktop_models::queued_edit`.

use nexus_desktop_composer::parked_draft::ParkedDraft;
use nexus_desktop_models::queued_edit::Before;
use nexus_desktop_sessions::cloud::waiting;
use nexus_desktop_sessions::queue_hold::QueueHold;

/// What holds the queue while the message is rewritten.
pub enum EditHold {
    /// A message the session's machine queued behind a running turn (`Block::Queued`): the engine holds its queue.
    Queued(QueueHold),
    /// A message still on this computer: one sent while a cloud session starts, or behind a message on its way to a
    /// waking machine. It and those after it stay here until the edit ends.
    Waiting {
        hold: waiting::Hold,
        /// Which of the session's queues it is in.
        place: WaitingPlace,
    },
}

/// The queue on this computer a waiting message is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitingPlace {
    /// The new cloud session's start (`CloudStart::waiting`).
    Start,
    /// Behind a message on its way to the session's waking machine (`cloud_outgoing.rs`).
    Machine,
}

/// A queued message being rewritten in the composer. While it lives, the queue holds.
pub struct QueuedEdit {
    pub hold: EditHold,
    /// The message as the edit found it, to tell an unchanged Save.
    pub before: Before,
    /// The person's draft, kept here when the place has no drafts store to park it in.
    pub stashed: Option<ParkedDraft>,
    /// A Save with files or images is on its way.
    pub saving: bool,
}

impl QueuedEdit {
    /// The machine-queued message's place in the queue; None for a message still on this computer.
    pub fn seq(&self) -> Option<i64> {
        match &self.hold {
            EditHold::Queued(hold) => Some(hold.seq()),
            EditHold::Waiting { .. } => None,
        }
    }

    /// The waiting message's id and queue; None for a machine-queued message.
    pub fn waiting(&self) -> Option<(u64, WaitingPlace)> {
        match &self.hold {
            EditHold::Queued(_) => None,
            EditHold::Waiting { hold, place } => Some((hold.id(), *place)),
        }
    }
}

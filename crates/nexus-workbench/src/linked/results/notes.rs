//! A parent's result batches as `result` notes in its inbox (`store::inbox_notes`).
//!
//! A batch is one note: its body is the batch's text, the [`RESULTS_HEADER`](super::RESULTS_HEADER) line and one frame per
//! result, and its detail names its way (`message:<seq>` or `wait:<receipt>`). The note is `delivered` when the batch
//! goes out, `read` when the parent read it ([`Workbench::confirm`]), and `cancelled` when its way is cut. The cursors
//! (`threads.delivered_seq`) and the ways in [`Links`](super::Links) still decide what is pending: a note records each
//! batch and how far it got, durably.
//!
//! A note shows in no transcript, and no `User` row lists it in `inbox_ids`: the `RESULTS_HEADER` row stays the only
//! thing a desktop reads.

use super::Way;
use crate::Workbench;
use crate::event::{InboxRelation, InboxStatus};
use crate::store::{InboxKind, Note};

impl Way {
    /// The detail a result note keeps for this way. None for a message whose row is not logged yet.
    fn detail(&self) -> Option<String> {
        match self {
            Way::Wait(receipt) => Some(format!("wait:{receipt}")),
            Way::Message(0) => None,
            Way::Message(seq) => Some(format!("message:{seq}")),
        }
    }
}

impl Workbench {
    /// A batch went to `parent_id` by `way`: a `delivered` result note from `from` (`(id, title)`) with `text`.
    pub(super) fn note_results(&self, parent_id: &str, way: &Way, from: (&str, &str), text: &str) {
        let Some(detail) = way.detail() else { return };
        let delivered_seq = match way {
            Way::Message(seq) => Some(*seq),
            Way::Wait(_) => None,
        };
        let noted = self.store().note_insert(&Note {
            kind: InboxKind::Result,
            thread_id: parent_id,
            sender_id: from.0,
            sender_title: from.1,
            relation: InboxRelation::Child,
            body: text,
            detail: Some(&detail),
            state: InboxStatus::Delivered,
            delivered_seq,
            at: crate::now_ms(),
        });
        if let Err(error) = noted {
            eprintln!("nexus-workbench: {parent_id}: result note: {error}");
        }
    }

    /// `parent_id` read what went by `way`: its note is read. A cut that ran between the read and this call may have
    /// cancelled it already; the read wins.
    pub(super) fn read_result_note(&self, parent_id: &str, way: &Way) {
        let Some(detail) = way.detail() else { return };
        let store = self.store();
        for from in [InboxStatus::Delivered, InboxStatus::Cancelled] {
            if let Err(error) = store.notes_by_detail(parent_id, InboxKind::Result, &detail, from, InboxStatus::Read) {
                eprintln!("nexus-workbench: {parent_id}: result note: {error}");
            }
        }
    }

    /// The notes of `parent_id`'s ways that are no longer open are cancelled: what they carried is pending again.
    pub(super) fn settle_result_notes(&self, parent_id: &str) {
        let open: Vec<String> = self
            .links()
            .carried
            .values()
            .filter(|carried| carried.parent == parent_id)
            .filter_map(|carried| carried.way.detail())
            .collect();
        if let Err(error) = self.store().notes_settle(
            parent_id,
            InboxKind::Result,
            &open,
            InboxStatus::Delivered,
            InboxStatus::Cancelled,
            "cut",
        ) {
            eprintln!("nexus-workbench: {parent_id}: result note: {error}");
        }
    }

    /// At startup nothing is on its way: a note still `delivered` is cancelled, and its results are pending again.
    pub(crate) fn settle_all_result_notes(&self) {
        let parents = self.reader().note_parents_on_their_way();
        match parents {
            Ok(parents) => parents.iter().for_each(|parent| self.settle_result_notes(parent)),
            Err(error) => eprintln!("nexus-workbench: result notes: {error}"),
        }
    }
}

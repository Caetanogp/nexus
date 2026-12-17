//! Explicit reports a subsession queues for its parent.

use super::results::{FORGED, RESULTS_HEADER, report_head};
use super::{MAX_PROMPT, OrchCode, OrchError, refuse};
use crate::Workbench;

impl Workbench {
    /// Queues a report even while the tree is paused. The result paths decide when the parent can read it.
    ///
    /// A report may hold up to [`MAX_PROMPT`] characters, as a prompt may. One longer than a result preview is queued
    /// as its start, and its whole text is kept for the parent to read in pages (`read_session_result`).
    pub fn report_to_parent(&self, child_id: &str, text: &str) -> Result<(), OrchError> {
        if text.is_empty() || text.chars().count() > MAX_PROMPT {
            return refuse(
                OrchCode::BadInput,
                format!("A report has 1 to {MAX_PROMPT} characters."),
            );
        }
        if text.trim_start().starts_with(RESULTS_HEADER) {
            return refuse(OrchCode::BadInput, FORGED);
        }
        let Some(child) = self
            .reader()
            .thread(child_id)?
            .filter(|child| self.in_scope(&child.scope))
        else {
            return refuse(
                OrchCode::OrgMismatch,
                "That session is not in the organization Nexus is signed in to.",
            );
        };
        let Some(parent) = child.summary.parent_thread_id else {
            return refuse(OrchCode::NoParent, "This session has no parent.");
        };
        let head = report_head(text);
        let queued = match &head {
            Some(head) => self.store().add_linked_report(child_id, &parent, head, Some(text))?,
            None => self.store().add_linked_report(child_id, &parent, text, None)?,
        };
        if !queued {
            return refuse(OrchCode::NoParent, "This session has no parent.");
        }
        self.child_moved(child_id);
        Ok(())
    }
}

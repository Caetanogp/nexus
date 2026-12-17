//! Explicit reports a subsession queues for its parent.

use super::results::{FORGED, RESULTS_HEADER, report_head};
use super::{MAX_PROMPT, OrchCode, OrchError, refuse};
use crate::Workbench;
use crate::app_actions::setup_rights::{Evidence, Origin};

impl Workbench {
    /// Queues a report even while the tree is paused. The result paths decide when the parent can read it.
    ///
    /// A report may hold up to [`MAX_PROMPT`] characters, as a prompt may. One longer than a result preview is queued
    /// as its start, and its whole text is kept for the parent to read in pages (`read_session_result`).
    pub fn report_to_parent(&self, child_id: &str, text: &str) -> Result<(), OrchError> {
        self.report_to_parent_with_setup(child_id, text, None)
    }

    pub(crate) fn report_to_parent_with_setup(
        &self,
        child_id: &str,
        text: &str,
        origin: Option<&Origin>,
    ) -> Result<(), OrchError> {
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
        let authority = origin.and_then(|origin| origin.current_authority(self, child_id));
        {
            let store = self.store();
            let mut provenance = self.setup_provenance();
            let id = store.add_linked_report(
                child_id,
                &parent,
                head.as_deref().unwrap_or(text),
                head.as_ref().map(|_| text),
            )?;
            let Some(id) = id else {
                return refuse(OrchCode::NoParent, "This session has no parent.");
            };
            if let Some(authority) = authority {
                provenance.remember(Evidence::Report(id), authority);
            }
        }
        self.child_moved(child_id);
        Ok(())
    }
}

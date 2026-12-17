//! Setup rights follow the result text selected for delivery.

use super::{End, SessionResult};
use crate::Workbench;
use crate::app_actions::setup_rights::{self, Authority, Evidence};

pub(super) struct PendingResult {
    pub(super) result: SessionResult,
    pub(super) setup_authority: Option<Authority>,
}

impl Workbench {
    /// The local wait has already restricted the turn for its results. A cloud result clears the remaining rights.
    pub(crate) fn restrict_wait_setup(&self, parent: &str, run: &str, results: &[SessionResult]) {
        if results
            .iter()
            .any(|result| self.direct_child(parent, &result.session_id).is_err())
        {
            self.restrict_setup_input(parent, Some(run), None);
        }
    }

    pub(super) fn held_setup_authority(&self, session: &str, ends: Vec<End>) -> Option<Authority> {
        let provenance = self.setup_provenance();
        setup_rights::shared(ends.into_iter().map(|end| {
            provenance.authority(&Evidence::Turn {
                session: session.into(),
                seq: end.seq,
                turn: end.turn_id,
            })
        }))
    }
}

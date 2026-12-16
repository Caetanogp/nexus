//! Stop on a Code session that runs on a server or a cloud machine (`runs.rs`, `wb_interrupt`). The stop goes through
//! the machine's relay, and a sleeping cloud machine wakes first, so the turn can end minutes after the press.
//!
//! Until the session's list says it no longer runs, the composer says "Stopping…" and a second press sends nothing. A
//! stop that the list does not confirm within `STOP_CONFIRM` says so, and Stop works again. A refused stop shows why,
//! and Stop works again at once. The marks and their rules are the Assistant cards' (`agent_children::Stops`); the
//! window wires them in `runs.rs` (`Workspace::stop_code_turn`).

use gpui_kit::SharedString;
use nexus_desktop_core::agent_children::StopMark;

/// The composer's note while a stop is on its way.
pub(super) const STOPPING: &str = "Stopping…";
/// The composer's note when the session did not confirm a stop in time.
pub(super) const NOT_CONFIRMED: &str =
    "The session did not confirm the stop. It may still be running. Press Stop to try again.";

/// The composer's note for the open session's stop `mark`, with `current` the note it shows now. `None` leaves the
/// note as it is: with no stop, only a note this file set goes, and any other stays.
pub(super) fn stop_note(mark: Option<StopMark>, current: Option<&str>) -> Option<Option<SharedString>> {
    match mark {
        Some(StopMark::Stopping { .. }) => Some(Some(STOPPING.into())),
        Some(StopMark::Unconfirmed) => Some(Some(NOT_CONFIRMED.into())),
        None if current == Some(STOPPING) || current == Some(NOT_CONFIRMED) => Some(None),
        None => None,
    }
}

#[cfg(test)]
#[path = "code_stop_tests.rs"]
mod tests;

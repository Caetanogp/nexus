//! Watch notices the agent never read. A notice steered into a turn that ends before the agent takes it is held for
//! `OWED_GRACE`, then lost (`SteeredNotices::expire`). It goes again as a turn of its own once the run is idle, at most
//! [`RESENDS`] times, and takes no budget slot: it already took one. Past that, the transcript says the agent was not
//! told, and the session is settled, so its parent hears it.

use super::{NOT_READ, READ_IT};
use crate::steered_notices::NoticeKind;
use crate::{Live, Workbench};

#[cfg(test)]
#[path = "watch_redeliver_tests.rs"]
mod tests;

/// How many times a lost watch notice goes again before Nexus gives it up.
pub(crate) const RESENDS: u8 = 3;

/// The row for a watch notice no turn read, for the person; None for a text that is not a watch notice.
pub(crate) fn unread_notice(notice: &str) -> Option<String> {
    notice.strip_suffix(READ_IT).map(|ended| format!("{ended}{NOT_READ}"))
}

impl Workbench {
    /// Sends the session's lost watch notices again while its run is idle and nothing else holds it. Called when a
    /// hold expires and at each sweep. A run at work keeps them until a later sweep finds it idle.
    pub(crate) fn redeliver_lost_notices(&self, id: &str, live: &Live) {
        let lost = {
            let mut state = live.state();
            if !state.steered_notices.has_lost() || !state.idle() || state.steered_notices.holds() {
                return;
            }
            state.steered_notices.take_lost()
        };
        for text in lost {
            let sent = live.state().steered_notices.resend(&text);
            if sent <= RESENDS {
                match self.deliver_notice(id, &text, NoticeKind::Watch) {
                    Ok(()) => continue,
                    Err(error) => eprintln!("nexus-workbench: {id}: a lost watch notice could not go again: {error}"),
                }
            }
            live.state().steered_notices.forget(&text);
            if let Some(notice) = super::watch_notice(&text) {
                self.inner.terminals.missed(&notice.id, super::NoNotice::Unread);
            }
            if let Some(row) = unread_notice(&text) {
                self.note_watch(id, row);
            }
            // No notice will wake it now: its parent hears the session as it is.
            self.watch_settled(id);
        }
    }
}

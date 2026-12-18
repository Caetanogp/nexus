//! Watch notices the agent never read. A notice steered into a turn that ends before the agent takes it is held for
//! `OWED_GRACE`, then lost (`SteeredNotices::expire`). It goes again as a turn of its own once the run is idle, at most
//! [`RESENDS`] times, and takes no budget slot: it already took one. Past that, the transcript says the agent was not
//! told, and the session is settled, so its parent hears it.

use super::unread_notice;
use crate::event::NoticeKind as RowKind;
use crate::steered_notices::NoticeKind;
use crate::{Live, Workbench};

#[cfg(test)]
#[path = "watch_redeliver_tests.rs"]
mod tests;

/// How many times a lost watch notice goes again before Nexus gives it up.
pub(crate) const RESENDS: u8 = 3;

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
        for (text, row) in lost {
            let sent = live.state().steered_notices.resend(&text);
            if sent <= RESENDS {
                match self.deliver_notice(id, &text, NoticeKind::Watch, row.clone()) {
                    Ok(()) => continue,
                    Err(error) => eprintln!("nexus-workbench: {id}: a lost watch notice could not go again: {error}"),
                }
            }
            live.state().steered_notices.forget(&text);
            // An exit's notice gets its row; a silent command's notice has none to give.
            if let Some(RowKind::Watch(notice)) = row {
                self.inner.terminals.missed(&notice.id, super::NoNotice::Unread);
                self.note_watch(id, unread_notice(&notice));
            }
            // No notice will wake it now: its parent hears the session as it is.
            self.watch_settled(id);
        }
    }
}

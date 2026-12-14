//! One session view's automatic Browser: the rules' state (`nexus_desktop_services::auto_preview`) and the running
//! check of an offered local server. The app's `auto_preview.rs` starts the check and offers what answers.

use gpui_kit::*;
use nexus_desktop_services::auto_preview::{AutoPreview, Offer, Signal};

/// The rules' state, the running check, and the pane as last seen.
pub struct AutoBrowser {
    tracker: AutoPreview,
    /// The check of the offered server; dropped (and stopped) with a newer offer or the view.
    check: Option<(Task<()>, tokio::task::AbortHandle, Offer)>,
}

impl AutoBrowser {
    /// `fresh`: a session this build just started, whose output before the first read counts.
    pub fn new(fresh: bool) -> AutoBrowser {
        AutoBrowser {
            tracker: AutoPreview::new(fresh),
            check: None,
        }
    }

    fn cancel(&mut self) {
        if let Some((_, job, _)) = self.check.take() {
            job.abort();
        }
    }

    /// The transcript read again: an offer to check, if it makes one. A newer offer or a new turn stops the check.
    pub fn observe(&mut self, signals: &[Signal], last: i64) -> Option<Offer> {
        let offer = self.tracker.observe(signals, last);
        if self
            .check
            .as_ref()
            .is_some_and(|(_, _, checked)| !self.tracker.current(checked))
        {
            self.cancel();
        }
        offer
    }

    /// Starts the check of `offer`, stopping the one before.
    pub fn checking(&mut self, task: Task<()>, job: tokio::task::AbortHandle, offer: Offer) {
        self.cancel();
        self.check = Some((task, job, offer));
    }

    /// The rules' state, for a check that ended.
    pub fn tracker(&mut self) -> &mut AutoPreview {
        &mut self.tracker
    }
}

impl Drop for AutoBrowser {
    fn drop(&mut self) {
        self.cancel();
    }
}

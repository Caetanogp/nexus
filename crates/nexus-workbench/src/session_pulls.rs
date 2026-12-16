//! The pull requests a session's agent attaches and detaches with its tools (`attach_pull_requests` and
//! `detach_pull_requests`, nexus-pull-requests' `watch::session_tools`). One session may work on a pull request
//! another session opened: attaching saves the link on this session too, as the app's form and `gh pr create` do.
//! Detaching takes a link off. Neither counts as activity.

use crate::event::ThreadSummary;
use crate::{Result, Workbench};

/// Said when the session reviews someone else's pull request: its one link is the review's.
pub const REVIEW_PULLS: &str = "This session reviews someone else's pull request. Its pull requests can't change.";

fn reviews(summary: &ThreadSummary) -> bool {
    summary
        .worktree
        .as_ref()
        .is_some_and(|worktree| worktree.review.is_some())
}

impl Workbench {
    /// Saves each of `urls` on the session, in order, the last as its latest: on its worktree, else on the session.
    /// One it has already stays where it is. Refused for a review session.
    pub fn attach_pull_requests(&self, thread_id: &str, urls: &[String]) -> Result<ThreadSummary> {
        if reviews(&self.record(thread_id)?.summary) {
            return Err(REVIEW_PULLS.into());
        }
        let mut refused = false;
        let summary = self.change_at(thread_id, false, |record| {
            if reviews(&record.summary) {
                refused = true;
                return;
            }
            for url in urls {
                if !record.summary.pulls().contains(&url.as_str()) {
                    record.summary.add_pull(url);
                }
            }
        })?;
        if refused {
            return Err(REVIEW_PULLS.into());
        }
        Ok(summary)
    }

    /// Takes each of `urls` off the session. One it does not have is left out. Refused for a review session.
    pub fn detach_pull_requests(&self, thread_id: &str, urls: &[String]) -> Result<ThreadSummary> {
        if reviews(&self.record(thread_id)?.summary) {
            return Err(REVIEW_PULLS.into());
        }
        let mut refused = false;
        let summary = self.change_at(thread_id, false, |record| {
            if reviews(&record.summary) {
                refused = true;
                return;
            }
            for url in urls {
                record.summary.remove_pull(url);
            }
        })?;
        if refused {
            return Err(REVIEW_PULLS.into());
        }
        Ok(summary)
    }
}

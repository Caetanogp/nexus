//! When a merge settles a session, on the pull request side (nexus-workbench's snooze.rs has the session side).
//!
//! A session goes Working ⇄ Idle → AwaitingAck → Settled. It leaves Idle only when its pull requests are done
//! ([`merged`]): none of its own or its subsessions' is open or unread, and one of its own merged. When the watch told
//! the agent of the merge, the session waits in AwaitingAck ([`Acks`]) until a turn of the agent ends, so the agent
//! had its chance to react. When the agent was not told, the session settles at once. The workbench then checks that
//! the session has no work left (`snooze::free`) and that this merge did not settle it before.

use std::collections::HashSet;

use crate::pull_request::PullRequestStatus;

use super::News;

/// One session's pull requests, as a settle reads them: the ones the session saved, and the watch's last reads.
pub(super) struct Pulls<'a> {
    pub saved: Vec<&'a str>,
    pub read: &'a [PullRequestStatus],
}

impl Pulls<'_> {
    /// None is open, and the watch read every saved one: one it has not read may still be open.
    fn done(&self) -> bool {
        !self.read.iter().any(|status| status.state == "OPEN")
            && self
                .saved
                .iter()
                .all(|url| self.read.iter().any(|status| same(&status.url, url)))
    }
}

/// The same pull request: `gh` prints the link it was given, give or take a trailing slash or the case.
fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/'))
}

/// The number the session settles by: its newest merged pull request, once its own and its subsessions' pull requests
/// are all done. A subsession's merge alone does not settle its parent.
pub(super) fn merged(own: &Pulls, children: &[Pulls]) -> Option<u64> {
    if !own.done() || !children.iter().all(Pulls::done) {
        return None;
    }
    own.read
        .iter()
        .filter(|status| status.state == "MERGED")
        .map(|status| status.number)
        .max()
}

/// Whether the watch told the agent of a merge: news of one, and the message reached the agent.
pub(super) fn told_merge(news: &News, woke: bool) -> bool {
    woke && news.ended.as_deref() == Some("MERGED")
}

/// The sessions in AwaitingAck: the watch told their agent of a merge, and no turn of it has ended since. In memory:
/// after a restart the watch's first read is a baseline that tells nothing, so the session settles at once.
#[derive(Debug, Default)]
pub(super) struct Acks(HashSet<String>);

impl Acks {
    /// The watch told the session's agent of a merge.
    pub fn told(&mut self, thread_id: &str) {
        self.0.insert(thread_id.to_string());
    }

    /// Whether the session waits for its agent to react to a merge.
    pub fn waits(&self, thread_id: &str) -> bool {
        self.0.contains(thread_id)
    }

    /// A turn of the session ended. Whether it was waiting: it may settle now.
    pub fn turn_ended(&mut self, thread_id: &str) -> bool {
        self.0.remove(thread_id)
    }
}

#[cfg(test)]
#[path = "settling_tests.rs"]
mod tests;

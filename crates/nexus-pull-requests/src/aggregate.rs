//! A session's pull requests in one mark: how many are open, merged and closed, and the one badge that stands for them
//! all. The sidebar row and the top bar's chip draw it. The mark never says "done" while one is still open: it says
//! Merged only once every pull request ended and at least one merged, and Closed only when all of them closed. While
//! any is open, it shows the open one that most needs the person, as the watch's `focus` picks it.

use crate::badge::Badge;
use crate::pull_request::PullRequestStatus;

/// What a session's pull requests add up to.
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    /// The one badge for them all.
    pub badge: Badge,
    /// The pull request the mark draws: the open one that most needs the person, else the newest merged, else the
    /// newest closed. `Badge::of(&lead) == badge`.
    pub lead: PullRequestStatus,
    pub open: usize,
    pub merged: usize,
    pub closed: usize,
}

impl Aggregate {
    /// None for no pull requests.
    pub fn of(pulls: &[PullRequestStatus]) -> Option<Aggregate> {
        let open = pulls.iter().filter(|pull| pull.state == "OPEN").count();
        let merged = pulls.iter().filter(|pull| pull.state == "MERGED").count();
        let closed = pulls.len() - open - merged;
        let newest = |state: &str| {
            pulls
                .iter()
                .filter(|pull| pull.state == state)
                .max_by_key(|pull| pull.number)
        };
        let lead = if open > 0 {
            pulls
                .iter()
                .filter(|pull| crate::watch::fixable(pull))
                .chain(pulls.iter().filter(|pull| pull.state == "OPEN"))
                .next()
        } else if merged > 0 {
            newest("MERGED")
        } else {
            pulls.iter().max_by_key(|pull| pull.number)
        }?
        .clone();
        Some(Aggregate {
            badge: Badge::of(&lead),
            lead,
            open,
            merged,
            closed,
        })
    }

    pub fn total(&self) -> usize {
        self.open + self.merged + self.closed
    }

    /// Every pull request merged or closed.
    pub fn ended(&self) -> bool {
        self.open == 0
    }

    /// The compact count beside the mark: "2/3" (open of all) while some are open and some ended, else how many
    /// there are ("3"). None for one.
    pub fn count(&self) -> Option<String> {
        let total = self.total();
        if total < 2 {
            return None;
        }
        Some(if self.open > 0 && self.open < total {
            format!("{}/{total}", self.open)
        } else {
            total.to_string()
        })
    }

    /// The count's tooltip, such as "2 of 3 pull requests open · 1 merged". None for one.
    pub fn count_text(&self) -> Option<String> {
        let total = self.total();
        if total < 2 {
            return None;
        }
        let word = self.lead.host.request_title().to_lowercase();
        let mut parts = Vec::new();
        if self.open == total {
            parts.push(format!("{total} {word}s open"));
        } else if self.open > 0 {
            parts.push(format!("{} of {total} {word}s open", self.open));
        } else {
            parts.push(format!("{total} {word}s"));
        }
        if self.merged > 0 {
            parts.push(format!("{} merged", self.merged));
        }
        if self.closed > 0 {
            parts.push(format!("{} closed", self.closed));
        }
        Some(parts.join(" · "))
    }
}

/// The groups of a list that shows every pull request, those with an open one first, each part in its own order: what
/// is left to do sits on top.
pub fn open_first(groups: &mut [crate::stack::Group<'_>]) {
    groups.sort_by_key(|group| !group.rows.iter().any(|row| row.pull.state == "OPEN"));
}

#[cfg(test)]
#[path = "aggregate_tests.rs"]
mod tests;

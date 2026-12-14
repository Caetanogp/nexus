//! A parent session's pull requests with its subsessions': the sessions it started (`CodeSession::parent`) often open
//! the pull requests of its work. The parent's row counts them with its own, and an open one in a subsession keeps the
//! parent's mark open. Its hover card lists them under each subsession's title.
//!
//! The roll-up is worked out when the watch changes (`pr_watch::subscribe`) or the session list lands, and kept here:
//! a frame only reads it (render rule 2).

use std::collections::HashMap;
use std::sync::Arc;

use nexus_pull_requests::aggregate::Aggregate;
use nexus_pull_requests::pull_request::PullRequestStatus;

/// One subsession's pull requests, under its title.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChildPulls {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) pulls: Vec<PullRequestStatus>,
}

/// A parent's own pull requests and its subsessions', as one mark, and the subsessions' lists.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Rollup {
    pub(super) aggregate: Aggregate,
    /// Each subsession with a pull request of its own (one the parent does not have too), in the list's order.
    pub(super) children: Vec<ChildPulls>,
}

/// A session as the roll-up reads it: its id, the session that started it, and its title.
pub(super) struct Member<'a> {
    pub(super) id: &'a str,
    pub(super) parent: Option<&'a str>,
    pub(super) title: &'a str,
}

/// The roll-up of each parent with a subsession that has a pull request. `pulls` gives a session's own pull requests
/// as the watch last read them. A pull request both have counts once, as the parent's.
pub(super) fn rollups<'a>(
    members: impl IntoIterator<Item = Member<'a>>,
    pulls: impl Fn(&str) -> Vec<PullRequestStatus>,
) -> HashMap<String, Rollup> {
    let mut children: HashMap<&str, Vec<ChildPulls>> = HashMap::new();
    let mut order: Vec<&str> = Vec::new();
    for member in members {
        let Some(parent) = member.parent else {
            continue;
        };
        let own = pulls(member.id);
        if own.is_empty() {
            continue;
        }
        if !children.contains_key(parent) {
            order.push(parent);
        }
        children.entry(parent).or_default().push(ChildPulls {
            id: member.id.to_string(),
            title: member.title.to_string(),
            pulls: own,
        });
    }
    let mut rolled = HashMap::new();
    for parent in order {
        let Some(mut kids) = children.remove(parent) else {
            continue;
        };
        let mut all = pulls(parent);
        for kid in &mut kids {
            kid.pulls.retain(|pull| !all.iter().any(|known| known.url == pull.url));
            all.extend(kid.pulls.iter().cloned());
        }
        kids.retain(|kid| !kid.pulls.is_empty());
        if kids.is_empty() {
            continue;
        }
        if let Some(aggregate) = Aggregate::of(&all) {
            rolled.insert(
                parent.to_string(),
                Rollup {
                    aggregate,
                    children: kids,
                },
            );
        }
    }
    rolled
}

/// The roll-ups the window draws, by parent session.
#[derive(Default)]
pub(super) struct PullRollups {
    by_parent: HashMap<String, Arc<Rollup>>,
}

impl PullRollups {
    /// Works the roll-ups out again; whether any changed.
    pub(super) fn rebuild<'a>(&mut self, members: impl IntoIterator<Item = Member<'a>>) -> bool {
        let next: HashMap<String, Arc<Rollup>> = rollups(members, |id| {
            crate::pr_watch::known(id)
                .map(|watch| nexus_pull_requests::chip::session_pulls(&watch))
                .unwrap_or_default()
        })
        .into_iter()
        .map(|(id, rollup)| (id, Arc::new(rollup)))
        .collect();
        let changed = next.len() != self.by_parent.len()
            || next
                .iter()
                .any(|(id, rollup)| self.by_parent.get(id).is_none_or(|known| known != rollup));
        self.by_parent = next;
        changed
    }

    /// The parent's roll-up; None for a session with no subsession that has a pull request.
    pub(super) fn get(&self, id: &str) -> Option<Arc<Rollup>> {
        self.by_parent.get(id).cloned()
    }
}

#[cfg(test)]
#[path = "pull_rollup_tests.rs"]
mod tests;

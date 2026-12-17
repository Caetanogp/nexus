//! In-memory rights attached to individual inbox items and child results.

use std::collections::VecDeque;

use super::Authority;

#[derive(PartialEq, Eq)]
pub(crate) enum Evidence {
    Inbox(i64),
    Report(i64),
    Turn { session: String, seq: i64, turn: String },
}

// Bound unclaimed rights, including results from sessions the person has since deleted.
const MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub(crate) struct Provenance(VecDeque<(Evidence, Authority)>);

impl Provenance {
    pub(crate) fn remember(&mut self, evidence: Evidence, authority: Authority) {
        self.remove(&evidence);
        if self.0.len() == MAX_ENTRIES {
            self.0.pop_front();
        }
        self.0.push_back((evidence, authority));
    }

    pub(crate) fn authority(&self, evidence: &Evidence) -> Option<Authority> {
        self.0
            .iter()
            .rev()
            .find_map(|(entry, authority)| (entry == evidence).then(|| authority.clone()))
    }

    pub(crate) fn restrict(&mut self, evidence: &Evidence, authority: Option<&Authority>) {
        self.0
            .retain(|(entry, current)| entry != evidence || Some(current) == authority);
    }

    pub(crate) fn remove(&mut self, evidence: &Evidence) {
        self.restrict(evidence, None);
    }
}

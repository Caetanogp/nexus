//! Accumulate open lead text and identify which items a provider boundary interrupts.

use std::collections::{HashMap, HashSet};

use crate::driver::Out;

use super::turn_admission::Scope;

pub(super) const MAX_OPEN: usize = 4096;
const MAX_TOOL_IDS: usize = 4096;

#[derive(Default)]
pub(super) struct LeadDrafts {
    open: HashMap<String, Draft>,
    // Only a new provider item can identify a new sample after a stream cut.
    finished_this_turn: HashSet<String>,
    incomplete_history: bool,
    // Some older senders omit item/started on the first delta. Once an item ends, an unknown
    // delta could be its tail. The app-server item start is then required to open a new reply.
    item_boundary_seen: bool,
    previous_turn: bool,
    unscoped_starts: HashSet<String>,
    tools_this_turn: HashSet<String>,
}

#[derive(Default)]
struct Draft {
    text: String,
    interrupted_stream: bool,
}

impl LeadDrafts {
    pub(super) fn started(&mut self, id: &str, scope: Scope, out: &mut Vec<Out>) {
        if scope == Scope::Unscoped && self.previous_turn {
            if self.unscoped_starts.len() < MAX_OPEN {
                self.unscoped_starts.insert(id.into());
            }
            return;
        }
        self.open(id, scope == Scope::Current, out);
    }

    fn open(&mut self, id: &str, authoritative: bool, out: &mut Vec<Out>) {
        if !self.open.contains_key(id) && !self.finished_this_turn.contains(id) {
            if authoritative && !self.incomplete_history {
                self.replacement(out);
            }
            if self.open.len() == MAX_OPEN {
                return;
            }
            self.open.insert(id.into(), Draft::default());
            out.push(Out::DraftStarted {
                id: id.into(),
                parent: None,
            });
        }
    }

    pub(super) fn delta(&mut self, id: String, tail: &str, scope: Scope) -> Vec<Out> {
        let mut out = Vec::new();
        let named = scope == Scope::Current;
        let matching_start = named && self.unscoped_starts.remove(&id);
        if matching_start || (!self.item_boundary_seen && (named || !self.previous_turn)) {
            self.open(&id, named, &mut out);
        }
        if let Some(draft) = self.open.get_mut(&id) {
            draft.interrupted_stream = false;
            draft.text.push_str(tail);
            out.push(Out::Delta {
                id,
                text: draft.text.clone(),
                parent: None,
            });
        }
        out
    }

    pub(super) fn stream_cut(&mut self) {
        for draft in self.open.values_mut() {
            draft.interrupted_stream = true;
        }
    }

    /// A duplicate start can arrive after the corresponding tool has completed.
    pub(super) fn tool_started(&mut self, id: &str, scope: Scope, out: &mut Vec<Out>) -> bool {
        if self.tools_this_turn.contains(id) {
            return false;
        }
        if self.tools_this_turn.len() < MAX_TOOL_IDS {
            self.tools_this_turn.insert(id.into());
            if scope == Scope::Current {
                self.replacement(out);
            }
        }
        true
    }

    pub(super) fn tool_completed(&mut self, id: &str) {
        if self.tools_this_turn.len() < MAX_TOOL_IDS {
            self.tools_this_turn.insert(id.into());
        }
    }

    fn replacement(&mut self, out: &mut Vec<Out>) {
        self.withdraw(|draft| draft.interrupted_stream, out);
    }

    pub(super) fn withdrawal_at_steer(&mut self, out: &mut Vec<Out>) {
        self.item_boundary_seen = true;
        self.withdraw(|_| true, out);
    }

    pub(super) fn completed(&mut self, id: &str) {
        self.item_boundary_seen = true;
        self.open.remove(id);
        self.remember_finished(id);
    }

    fn remember_finished(&mut self, id: &str) {
        if self.finished_this_turn.len() < MAX_OPEN {
            self.finished_this_turn.insert(id.into());
        } else if !self.finished_this_turn.contains(id) {
            self.incomplete_history = true;
        }
    }

    pub(super) fn turn_ended(&mut self) {
        self.open.clear();
        self.finished_this_turn.clear();
        self.incomplete_history = false;
        self.item_boundary_seen = false;
        self.previous_turn = true;
        self.unscoped_starts.clear();
        self.tools_this_turn.clear();
    }

    fn withdraw(&mut self, interrupted: impl Fn(&Draft) -> bool, out: &mut Vec<Out>) {
        let mut ids = Vec::new();
        self.open.retain(|id, draft| {
            if interrupted(draft) {
                ids.push(id.clone());
                false
            } else {
                true
            }
        });
        if !ids.is_empty() {
            self.item_boundary_seen = true;
            ids.sort();
            for id in &ids {
                self.remember_finished(id);
            }
            out.push(Out::DraftInterrupted { ids });
        }
    }
}

//! Verify which native turn owns an app-server notification.

use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Current,
    Stale,
    Unscoped,
}

impl Scope {
    pub(super) fn of(current: Option<&str>, incoming: Option<&str>) -> Self {
        match incoming {
            Some(incoming) if current == Some(incoming) => Self::Current,
            Some(_) => Self::Stale,
            None => Self::Unscoped,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChildText {
    Stream,
    CheckFinal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChildAdmission {
    Current(ChildText),
    NewlyNamed { replaced: bool, text: ChildText },
    Rejected,
}

impl ChildAdmission {
    pub(super) fn text(self) -> Option<ChildText> {
        match self {
            Self::Current(text) | Self::NewlyNamed { text, .. } => Some(text),
            Self::Rejected => None,
        }
    }
}

pub(super) enum ChildCompletion {
    Finish,
    IdentifiedClosed,
    Ignore,
}

#[derive(Default)]
enum ParentClosure {
    #[default]
    None,
    Unnamed,
    UnnamedWithFinal,
    Named(String),
}

// Native turn IDs are opaque. Never evict one and then admit its late start as a new generation.
const MAX_CHILD_TURNS: usize = 4096;
const MAX_EMPTY_REPLIES: usize = 4096;

#[derive(Default)]
pub(super) struct ChildTurns {
    pub(super) current: Option<String>,
    seen: HashSet<String>,
    ambiguous_parent_report: bool,
    empty_replies: HashSet<String>,
    empty_reply_limit: bool,
    closed_by_parent: ParentClosure,
}

impl ChildTurns {
    pub(super) fn begin(&mut self, id: &str) -> ChildAdmission {
        if self.current.as_deref() == Some(id) {
            return ChildAdmission::Current(self.text());
        }
        if self.seen.len() >= MAX_CHILD_TURNS || !self.seen.insert(id.into()) {
            return ChildAdmission::Rejected;
        }
        let replaced = self.current.replace(id.into()).is_some();
        if replaced {
            self.ambiguous_parent_report = true;
            self.clear_empty_replies();
        }
        if replaced || matches!(self.closed_by_parent, ParentClosure::Named(_)) {
            self.closed_by_parent = ParentClosure::None;
        }
        ChildAdmission::NewlyNamed {
            replaced,
            text: self.text(),
        }
    }

    fn text(&self) -> ChildText {
        if matches!(self.closed_by_parent, ParentClosure::UnnamedWithFinal) {
            // The first start could replay the unnamed turn. It still exposes a stop target.
            ChildText::CheckFinal
        } else {
            ChildText::Stream
        }
    }

    pub(super) fn end(&mut self) {
        self.ambiguous_parent_report = true;
        self.clear_empty_replies();
        self.current = None;
        self.closed_by_parent = ParentClosure::None;
    }

    fn clear_empty_replies(&mut self) {
        self.empty_replies.clear();
        self.empty_reply_limit = false;
    }

    pub(super) fn admit_item(&mut self, id: Option<&str>) -> ChildAdmission {
        match Scope::of(self.current.as_deref(), id) {
            Scope::Current => ChildAdmission::Current(self.text()),
            // A child may already have begun by the time its parent announces the spawn.
            Scope::Stale if self.seen.is_empty() => id.map_or(ChildAdmission::Rejected, |id| self.begin(id)),
            Scope::Unscoped if !self.ambiguous_parent_report => ChildAdmission::Current(ChildText::Stream),
            Scope::Stale | Scope::Unscoped => ChildAdmission::Rejected,
        }
    }

    pub(super) fn end_from_parent(&mut self, turn: Option<String>) {
        self.closed_by_parent = turn.map_or(ParentClosure::Unnamed, ParentClosure::Named);
    }

    fn name_closed_turn(&mut self, turn: &str) {
        self.seen.insert(turn.into());
        self.closed_by_parent = ParentClosure::Named(turn.into());
    }

    pub(super) fn admits_late_final(&mut self, turn: Option<&str>) -> bool {
        match (&self.closed_by_parent, turn) {
            (ParentClosure::None, _) => false,
            (ParentClosure::Named(ended), turn) => turn.is_none_or(|turn| ended == turn),
            (ParentClosure::Unnamed | ParentClosure::UnnamedWithFinal, None) => {
                self.closed_by_parent = ParentClosure::UnnamedWithFinal;
                true
            }
            (ParentClosure::Unnamed | ParentClosure::UnnamedWithFinal, Some(turn)) => {
                self.name_closed_turn(turn);
                true
            }
        }
    }

    pub(super) fn allows_draft_start(&self, id: &str) -> bool {
        !self.empty_reply_limit && !self.empty_replies.contains(id)
    }

    pub(super) fn complete_empty_reply(&mut self, id: &str) {
        if self.empty_replies.len() < MAX_EMPTY_REPLIES {
            self.empty_replies.insert(id.into());
        } else if !self.empty_replies.contains(id) {
            // Empty completions have no durable Text to check. Keep existing drafts and
            // wait for a fresh generation before opening any more.
            self.empty_reply_limit = true;
        }
    }

    pub(super) fn completion(&mut self, id: Option<&str>) -> ChildCompletion {
        if let Some(id) = id {
            if self.current.as_deref() == Some(id) {
                return ChildCompletion::Finish;
            }
            if matches!(
                self.closed_by_parent,
                ParentClosure::Unnamed | ParentClosure::UnnamedWithFinal
            ) {
                self.name_closed_turn(id);
                return ChildCompletion::IdentifiedClosed;
            }
        }
        if self.seen.is_empty() && !self.ambiguous_parent_report {
            // The earlier protocol can finish the first turn without sending its start.
            if let Some(id) = id {
                self.begin(id);
            }
            return ChildCompletion::Finish;
        }
        ChildCompletion::Ignore
    }

    pub(super) fn admits_parent_report(&self) -> bool {
        // Parent reports name a child thread, without identifying its turn. After a rerun,
        // wait for that child's own turn/completed instead of risking the current turn.
        !self.ambiguous_parent_report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saturated_child_keeps_its_current_generation_without_reopening_older_turns() {
        let mut turns = ChildTurns::default();
        for n in 0..MAX_CHILD_TURNS {
            assert!(matches!(
                turns.begin(&format!("turn-{n}")),
                ChildAdmission::NewlyNamed { .. }
            ));
        }
        assert_eq!(turns.begin("turn-0"), ChildAdmission::Rejected);
        assert_eq!(turns.begin("unknown"), ChildAdmission::Rejected);
        assert_eq!(turns.admit_item(Some("turn-0")), ChildAdmission::Rejected);
        assert_eq!(
            turns.admit_item(Some("turn-4095")),
            ChildAdmission::Current(ChildText::Stream)
        );
        assert!(matches!(turns.completion(Some("turn-4095")), ChildCompletion::Finish));
        turns.end();
        assert_eq!(turns.admit_item(Some("turn-4095")), ChildAdmission::Rejected);
    }
}

//! Turn discovery and report admission for one Codex child thread.

use std::collections::HashSet;

// Codex turn IDs are opaque. Keep old IDs so a replay cannot reopen their turns.
const MAX_TURNS: usize = 4096;

#[derive(Default)]
enum Generation {
    #[default]
    Unnamed,
    First(String),
    Successor(String),
    Closed(Option<String>),
}

pub(super) enum Start {
    First,
    Replaced,
    Reopened,
    Ignore,
}

pub(super) enum Item {
    Current,
    Discovered,
    Ignore,
}

#[derive(Default)]
pub(super) struct ChildTurns {
    generation: Generation,
    seen: HashSet<String>,
}

impl ChildTurns {
    pub(super) fn current(&self) -> Option<&str> {
        match &self.generation {
            Generation::First(id) | Generation::Successor(id) => Some(id),
            Generation::Unnamed | Generation::Closed(_) => None,
        }
    }

    pub(super) fn ended(&self) -> bool {
        matches!(self.generation, Generation::Closed(_))
    }

    fn remember(&mut self, id: &str) -> bool {
        !id.is_empty() && self.seen.len() < MAX_TURNS && self.seen.insert(id.into())
    }

    pub(super) fn start(&mut self, id: &str) -> Start {
        if !self.remember(id) {
            return Start::Ignore;
        }
        let (generation, start) = match self.generation {
            Generation::Unnamed => (Generation::First(id.into()), Start::First),
            Generation::First(_) | Generation::Successor(_) => (Generation::Successor(id.into()), Start::Replaced),
            Generation::Closed(_) => (Generation::Successor(id.into()), Start::Reopened),
        };
        self.generation = generation;
        start
    }

    pub(super) fn item(&mut self, id: Option<&str>) -> Item {
        match (&self.generation, id) {
            (Generation::Unnamed, Some(id)) => match self.start(id) {
                Start::First => Item::Discovered,
                Start::Ignore => Item::Ignore,
                Start::Replaced | Start::Reopened => unreachable!("unnamed child has no prior turn"),
            },
            (Generation::Unnamed | Generation::First(_), None) => Item::Current,
            (Generation::First(current) | Generation::Successor(current), Some(id)) if current == id => Item::Current,
            (Generation::First(_) | Generation::Successor(_) | Generation::Closed(_), _) => Item::Ignore,
        }
    }

    pub(super) fn finish(&mut self, id: Option<&str>) -> bool {
        match &self.generation {
            Generation::Closed(_) => {
                // A native completion can identify the turn after its parent reported the end.
                self.admits_late_turn(id);
                return false;
            }
            Generation::Unnamed => {
                if let Some(id) = id
                    && !self.remember(id)
                {
                    return false;
                }
            }
            Generation::First(current) | Generation::Successor(current) if id == Some(current.as_str()) => {}
            Generation::First(_) | Generation::Successor(_) => return false,
        }
        self.generation = Generation::Closed(id.map(str::to_owned));
        true
    }

    pub(super) fn finish_from_parent(&mut self) -> bool {
        // Parent reports name only a thread. After a restart, only the child can identify its active turn.
        let id = match &self.generation {
            Generation::Unnamed => None,
            Generation::First(id) => Some(id.clone()),
            Generation::Successor(_) | Generation::Closed(_) => return false,
        };
        self.generation = Generation::Closed(id);
        true
    }

    /// Match a late report to the closed turn, or record its ID if the parent ended it first.
    pub(super) fn admits_late_turn(&mut self, id: Option<&str>) -> bool {
        match (&self.generation, id) {
            (Generation::Closed(Some(closed)), Some(id)) => closed == id,
            (Generation::Closed(_), None) => true,
            (Generation::Closed(None), Some(id)) => {
                if !self.remember(id) {
                    return false;
                }
                self.generation = Generation::Closed(Some(id.into()));
                true
            }
            (Generation::Unnamed | Generation::First(_) | Generation::Successor(_), _) => false,
        }
    }
}

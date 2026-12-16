//! On-demand result bodies for one open transcript.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui_kit::SharedString;
use nexus_desktop_sessions::code::Block;
use nexus_workbench::event::Sender;
use nexus_workbench::session_results::{
    ReadResult, session_results,
    snapshot::{Body, Digest, Failure},
};

use crate::{
    result_source::{ResultSource, SourceRows},
    subsession_card::Cards,
};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Card(String),
    Frame { message: i64, index: usize },
}

pub type Current = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Default)]
pub struct Bodies(HashMap<Place, Entry>);

struct Entry {
    result: ReadResult,
    current: Current,
    state: State,
}

pub enum State {
    Loading,
    Complete(Loaded),
    CheckingCopy(Loaded),
    CopyFailed(Loaded),
    Failed(Failure),
}

pub struct Loaded {
    pub text: SharedString,
    pub tests: Option<String>,
    pub digest: Digest,
    pub source: Option<ResultSource>,
}

pub struct Prepared {
    text: SharedString,
    tests: Option<String>,
    digest: Digest,
    source: Option<SourceRows>,
}

impl From<Body> for Prepared {
    fn from(body: Body) -> Self {
        Self {
            tests: nexus_workbench::branch_changes::tests_line(&body.text),
            source: SourceRows::if_dense(&body.text),
            text: body.text.into(),
            digest: body.digest,
        }
    }
}

impl From<Prepared> for Loaded {
    fn from(body: Prepared) -> Self {
        let source = body.source.map(|rows| ResultSource::new(rows, body.text.clone()));
        Self {
            text: body.text,
            tests: body.tests,
            digest: body.digest,
            source,
        }
    }
}

impl Bodies {
    pub fn get(&self, place: &Place, result: &ReadResult) -> Option<(&State, &Current)> {
        let entry = self.0.get(place)?;
        (entry.result == *result && (entry.current)()).then_some((&entry.state, &entry.current))
    }

    pub fn start(&mut self, place: Place, result: ReadResult, current: Current) {
        self.0.insert(
            place,
            Entry {
                result,
                current,
                state: State::Loading,
            },
        );
    }

    pub fn check_copy(&mut self, place: &Place, current: &Current) -> bool {
        let Some(entry) = self
            .entry(place, current)
            .filter(|entry| matches!(entry.state, State::Complete(_) | State::CopyFailed(_)))
        else {
            return false;
        };
        if let State::Complete(body) | State::CopyFailed(body) = std::mem::replace(&mut entry.state, State::Loading) {
            entry.state = State::CheckingCopy(body);
            true
        } else {
            unreachable!("only a complete result offers Copy")
        }
    }

    pub fn finish(&mut self, place: &Place, current: &Current, result: Result<Prepared, Failure>) -> bool {
        let Some(entry) = self.entry(place, current) else {
            return false;
        };
        entry.state = match result {
            Ok(body) => State::Complete(body.into()),
            Err(failure) => State::Failed(failure),
        };
        true
    }

    pub fn finish_copy(
        &mut self,
        place: &Place,
        current: &Current,
        result: Result<(), Failure>,
    ) -> Option<SharedString> {
        let entry = self
            .entry(place, current)
            .filter(|entry| matches!(entry.state, State::CheckingCopy(_)))?;
        let State::CheckingCopy(body) = std::mem::replace(&mut entry.state, State::Loading) else {
            return None;
        };
        match result {
            Ok(()) => {
                let text = body.text.clone();
                entry.state = State::Complete(body);
                Some(text)
            }
            Err(Failure::Retryable | Failure::Asleep) => {
                entry.state = State::CopyFailed(body);
                None
            }
            Err(failure) => {
                entry.state = State::Failed(failure);
                None
            }
        }
    }

    pub fn discard(&mut self, place: &Place, current: &Current) -> bool {
        let matching = self
            .0
            .get(place)
            .is_some_and(|entry| Arc::ptr_eq(&entry.current, current));
        matching && self.0.remove(place).is_some()
    }

    pub fn discard_revoked(&mut self) -> Vec<Place> {
        let mut removed = Vec::new();
        self.0.retain(|place, entry| {
            let current = (entry.current)();
            if !current {
                removed.push(place.clone());
            }
            current
        });
        removed
    }

    pub fn close(&mut self, place: &Place) {
        if self.0.get(place).is_some_and(|entry| {
            matches!(
                entry.state,
                State::Complete(_) | State::CheckingCopy(_) | State::CopyFailed(_)
            )
        }) {
            self.0.remove(place);
        }
    }

    pub fn close_batch(&mut self, message: i64) {
        self.0.retain(|place, entry| {
            !matches!(place, Place::Frame { message: frame, .. } if *frame == message)
                || !matches!(
                    entry.state,
                    State::Complete(_) | State::CheckingCopy(_) | State::CopyFailed(_)
                )
        });
    }

    /// Drop bodies whose result frame left the transcript or was replaced on its card.
    pub fn retain_results(&mut self, blocks: &[Block], cards: &Cards) {
        if self.0.is_empty() {
            return;
        }
        let watched: HashSet<_> = self
            .0
            .keys()
            .filter_map(|place| match place {
                Place::Frame { message, .. } => Some(*message),
                Place::Card(_) => None,
            })
            .collect();
        let frames: HashMap<_, _> = blocks
            .iter()
            .filter_map(|block| match block.inner() {
                Block::User {
                    seq,
                    text,
                    from: Some(Sender::Session { .. }),
                    rewound: false,
                    ..
                } if watched.contains(seq) => session_results(text).map(|results| (*seq, results)),
                _ => None,
            })
            .collect();
        self.0.retain(|place, entry| match place {
            Place::Card(child) => cards.results.get(child) == Some(&entry.result),
            Place::Frame { message, index } => {
                !cards.has_card(&entry.result.session_id)
                    && frames.get(message).and_then(|results| results.get(*index)) == Some(&entry.result)
            }
        });
    }

    fn entry(&mut self, place: &Place, current: &Current) -> Option<&mut Entry> {
        self.0
            .get_mut(place)
            .filter(|entry| Arc::ptr_eq(&entry.current, current))
    }
}

use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use super::{Authority, Outcome, Owner, Proposal, STALE, owner_epoch};
use nexus_workbench::acp_profile::setup::{Proposals, SaveError, SubmitError};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Origin {
    session: String,
    run: String,
}

impl Origin {
    pub(super) fn session_id(&self) -> &str {
        &self.session
    }
}

enum Grant {
    Live(Owner),
    #[cfg(test)]
    Fixture(Box<dyn Fn(&Authority) -> bool + Send + Sync>),
}

pub(super) struct Run {
    pub(super) origin: Origin,
    grant: Grant,
    receipt: Arc<OnceLock<Outcome>>,
}

impl Run {
    pub(super) fn new(owner: Owner) -> Arc<Self> {
        Arc::new(Self {
            origin: Origin {
                session: owner.session_id().into(),
                run: owner.run_id().into(),
            },
            grant: Grant::Live(owner),
            receipt: Arc::default(),
        })
    }

    pub(super) fn authorize<T>(&self, authority: &Authority, accept: impl FnOnce() -> T) -> Option<T> {
        match &self.grant {
            Grant::Live(owner) => owner.authorize_if_current(authority, accept),
            #[cfg(test)]
            Grant::Fixture(current) => current(authority).then(accept),
        }
    }

    #[cfg(test)]
    pub(super) fn recorded(&self) -> Option<Outcome> {
        self.receipt.get().copied()
    }

    pub(super) fn record(&self, outcome: Outcome) {
        let _ = self.receipt.set(outcome);
    }
}

// Workbench bounds this index by its decisions and the one reserved draft.
// Each admission replaces the origin's cell, so a late completion cannot reach its successor.
#[derive(Default)]
pub(super) struct Receipts(BTreeMap<Origin, Arc<OnceLock<Outcome>>>);

impl Receipts {
    pub(super) fn submit(
        &mut self,
        proposals: &Proposals<Arc<Run>>,
        authority: &Authority,
        run: Arc<Run>,
        proposal: Proposal,
    ) -> Outcome {
        match proposals.submit(owner_epoch(authority), proposal, run.clone()) {
            Ok(_) => {
                self.0.insert(run.origin.clone(), run.receipt.clone());
                Outcome::Pending
            }
            Err(SubmitError::Unavailable | SubmitError::Capacity) => Outcome::Unavailable,
            Err(SubmitError::Conflict | SubmitError::Duplicate | SubmitError::Declined) => Outcome::Conflict,
        }
    }

    pub(super) fn discard(&mut self, run: &Run) {
        if self
            .0
            .get(&run.origin)
            .is_some_and(|cell| Arc::ptr_eq(cell, &run.receipt))
        {
            self.0.remove(&run.origin);
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn status(&self, origin: &Origin) -> Outcome {
        // The queue can finish a decision before the run records its outcome.
        match self.0.get(origin) {
            Some(receipt) => receipt.get().copied().unwrap_or(Outcome::Pending),
            None => Outcome::Unavailable,
        }
    }
}

pub(super) fn message(error: SaveError) -> &'static str {
    match error {
        SaveError::Stale => STALE,
        SaveError::PreviewChanged => "The executable changed. Review the profile again.",
        SaveError::Retryable(reason) => reason,
    }
}

#[cfg(test)]
pub(super) fn fixture_run(
    session: &str,
    run: &str,
    current: impl Fn(&Authority) -> bool + Send + Sync + 'static,
) -> Arc<Run> {
    Arc::new(Run {
        origin: Origin {
            session: session.into(),
            run: run.into(),
        },
        grant: Grant::Fixture(Box::new(current)),
        receipt: Arc::default(),
    })
}

//! Answers from the in-process card.

use super::{Binding, Definition, Error, Instant, Intent, Mutex, Owner, Pending, Requests, binding};

pub(super) enum Decision {
    Approve,
    Decline,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Declined,
    SavedDisabled,
}

/// A single reviewed insertion. Consume it after blocking checks, immediately before the write.
pub(in crate::app_actions::confirm) struct Approved(Pending);

impl Approved {
    pub(super) fn definition(&self) -> &Definition {
        &self.0.definition
    }

    #[cfg(test)]
    pub(in crate::app_actions::confirm) fn consume(self, owner: &impl Owner) -> Result<Definition, Error> {
        self.consume_at(&binding(owner, Intent::Change)?, owner.now())
    }

    pub(in crate::app_actions::confirm) fn consume_at(
        self,
        current: &Binding,
        now: Instant,
    ) -> Result<Definition, Error> {
        if *current != self.0.binding {
            return Err(Error::Conflict);
        }
        if now >= self.0.expires {
            return Err(Error::Expired);
        }
        Ok(self.0.definition)
    }
}

pub(super) struct Answer<'a> {
    pub(super) id: &'a str,
    pub(super) decision: Decision,
}

impl Answer<'_> {
    pub(super) fn apply(self, queue: &Mutex<Requests>, owner: &mut impl Owner, now: Instant) -> Result<Outcome, Error> {
        let intent = match self.decision {
            Decision::Approve => Intent::Change,
            Decision::Decline => Intent::Dismiss,
        };
        let current = binding(owner, intent)?;
        let pending = queue
            .lock()
            .map_err(|_| Error::Unavailable)?
            .take_add(&current, self.id)?;
        let outcome = pending.complete(owner, current.clone(), self.decision, now);
        queue.lock().map_err(|_| Error::Unavailable)?.finish_add(
            &current,
            self.id,
            super::desktop::Status::from_outcome(&outcome),
            owner.now(),
        );
        outcome
    }
}

impl Requests {
    fn take_add(&mut self, current: &Binding, id: &str) -> Result<Pending, Error> {
        let index = self
            .additions
            .iter()
            .position(|p| {
                let original = &p.binding;
                original.caller == current.caller
                    && original.run == current.run
                    && p.request.id == id
                    && original.scope == current.scope
                    && original.account == current.account
                    && original.device == current.device
            })
            .ok_or(Error::Missing)?;
        let pending = self.additions.remove(index);
        self.finish_add(&pending.binding, id, super::desktop::Status::Pending, Instant::now());
        Ok(pending)
    }
}

impl Pending {
    fn complete(
        self,
        owner: &mut impl Owner,
        current: Binding,
        decision: Decision,
        now: Instant,
    ) -> Result<Outcome, Error> {
        if now >= self.expires {
            return Err(Error::Expired);
        }

        match decision {
            Decision::Decline => Ok(Outcome::Declined),
            Decision::Approve => {
                if current != self.binding {
                    return Err(Error::Conflict);
                }
                owner.add_disabled(Approved(self))?;
                Ok(Outcome::SavedDisabled)
            }
        }
    }
}

#[cfg(test)]
pub(super) fn decide_add(
    queue: &Mutex<Requests>,
    owner: &mut impl Owner,
    id: &str,
    decision: Decision,
    now: Instant,
) -> Result<Outcome, Error> {
    Answer { id, decision }.apply(queue, owner, now)
}

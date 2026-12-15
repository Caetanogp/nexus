//! Answers from the in-process card.

use super::{Binding, Definition, Error, Instant, Mutex, Owner, Pending, Requests, change_context};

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
        self.consume_at(&change_context(owner)?, owner.now())
    }

    pub(in crate::app_actions::confirm) fn consume_at(
        self,
        current: &Binding,
        now: Instant,
    ) -> Result<Definition, Error> {
        if !current.same_review(&self.0.binding) {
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
    pub(super) fn apply(
        self,
        queue: &Mutex<Requests>,
        displayed: &Binding,
        owner: &mut impl Owner,
        now: Instant,
    ) -> Result<Result<Outcome, Error>, Error> {
        let pending = queue
            .lock()
            .map_err(|_| Error::Unavailable)?
            .take_add(displayed, self.id, now)?;
        let outcome = pending.complete(owner, self.decision, now);
        queue.lock().map_err(|_| Error::Unavailable)?.finish_add(
            displayed,
            self.id,
            super::desktop::Status::from_outcome(&outcome),
            owner.now(),
        );
        Ok(outcome)
    }
}

impl Requests {
    fn take_add(&mut self, displayed: &Binding, id: &str, now: Instant) -> Result<Pending, Error> {
        let Some(index) = self
            .additions
            .iter()
            .position(|p| p.request.id == id && p.binding == *displayed)
        else {
            if self.was_expired(displayed, id) {
                return Err(Error::Expired);
            }
            return Err(Error::Missing);
        };
        let pending = self.additions.remove(index);
        self.finish_add(&pending.binding, id, super::desktop::Status::Pending, now);
        Ok(pending)
    }
}

impl Pending {
    fn complete(self, owner: &mut impl Owner, decision: Decision, now: Instant) -> Result<Outcome, Error> {
        if now >= self.expires {
            return Err(Error::Expired);
        }

        match decision {
            Decision::Decline => Ok(Outcome::Declined),
            Decision::Approve => {
                if !change_context(owner)?.same_review(&self.binding) {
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
    // The test card holds the original displayed identity, as the Desktop capability does.
    let (access, current) = owner.context()?;
    if matches!(access, super::Access::Child | super::Access::Outside) {
        return Err(Error::Denied);
    }
    let displayed = queue
        .lock()
        .map_err(|_| Error::Unavailable)?
        .additions
        .iter()
        .find(|p| p.request.id == id && p.binding.same_target(&current) && p.binding.run == current.run)
        .map(|p| p.binding.clone())
        .ok_or(Error::Missing)?;
    Answer { id, decision }.apply(queue, &displayed, owner, now)?
}

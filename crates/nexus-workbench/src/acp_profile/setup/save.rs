use super::{Generation, OwnerEpoch, ProposalReview, Proposals, SaveError, Ticket};
use crate::acp_profile::{LocalProfile, ProfileId, Profiles, Review, registry::NewReview};
use std::collections::BTreeMap;

/// Keep the displayed registry review and local values in the human flow.
pub struct SaveReview {
    generation: Generation,
    draft: NewReview,
}

impl SaveReview {
    pub fn ticket(&self) -> Ticket {
        self.generation.ticket
    }

    pub fn review(&self) -> &Review {
        self.draft.review()
    }
}

impl<O: Clone> Proposals<O> {
    pub fn decline_prepared(&self, owner: OwnerEpoch, review: &SaveReview) -> Result<O, SaveError> {
        self.reject(owner, review.generation)
    }

    /// A successful preparation replaces the preview generation.
    pub fn prepare_save(
        &self,
        owner: OwnerEpoch,
        review: &ProposalReview,
        values: BTreeMap<String, String>,
        profiles: &Profiles,
    ) -> Result<SaveReview, SaveError> {
        let profile = self.state().current(owner, review.generation)?.proposal.profile.clone();
        let result = (|| {
            review.preview.declaration().map_err(SaveError::Retryable)?;
            let local = LocalProfile::new(profile, values).map_err(SaveError::Retryable)?;
            let draft = profiles.review_new(owner.scope, local)?;
            if !review.preview.matches(owner, draft.review()) {
                return Err(SaveError::PreviewChanged);
            }
            Ok(draft)
        })();
        let mut state = self.state();
        let pending = state.current(owner, review.generation)?;
        if matches!(result, Err(SaveError::PreviewChanged)) {
            pending.invalidate();
        }
        let draft = result?;
        let generation = Generation::new(review.ticket());
        pending.start_review(generation);
        Ok(SaveReview { generation, draft })
    }

    /// Revalidate the preview in memory. Start the database write only after the guard returns.
    /// Call accept under that grant and release it before returning. Acceptance
    /// is final even if the guard later reports an error or the run ends.
    /// Route success only to the returned origin.
    pub fn commit(
        &self,
        owner: OwnerEpoch,
        review: &SaveReview,
        profiles: &mut Profiles,
        guard: impl FnOnce(&O, Box<dyn FnOnce() + '_>) -> Result<(), SaveError>,
    ) -> Result<(ProfileId, O), SaveError> {
        let generation = review.generation;
        let origin = self.state().current(owner, generation)?.origin.clone();
        let prepared = profiles.prepare_reviewed(owner.scope, &review.draft);
        if matches!(prepared, Err(SaveError::PreviewChanged)) {
            self.state().current(owner, generation)?.invalidate();
        }
        let prepared = prepared?;
        let mut acceptance = None;
        let result = guard(
            &origin,
            Box::new(|| {
                acceptance = Some(self.reserve(owner, generation));
            }),
        );
        let Some(reservation) = acceptance else {
            return Err(result.err().unwrap_or(SaveError::Stale));
        };
        let id = prepared.commit(reservation?).map_err(SaveError::Retryable)?;
        Ok((id, origin))
    }
}

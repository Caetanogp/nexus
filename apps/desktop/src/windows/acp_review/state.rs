//! Decisions available at each stage of a local ACP proposal review.

use crate::code_run::{
    AcpProposalOrigin, AcpProposalReview, AcpProposalSave, AcpProposalSaveError, AcpProposalSurface,
};

#[derive(Clone, Copy)]
pub(crate) enum Decision {
    Approve,
    Decline,
    Retry,
}

pub(super) enum State<R, S> {
    Ready(S),
    Blocked(R),
    PreparationFailed(R),
    SaveFailed(S),
    LoadFailed,
}

pub(super) struct Pending<R = AcpProposalReview, S = AcpProposalSave> {
    pub(super) origin: Option<AcpProposalOrigin>,
    pub(super) state: State<R, S>,
}

pub(super) trait Surface {
    type Review;
    type Save: Clone;

    async fn origin(&self) -> Result<Option<AcpProposalOrigin>, String>;
    async fn has_pending(&self) -> bool;
    async fn review(&self) -> Option<Self::Review>;
    fn preparable(&self, review: &Self::Review) -> bool;
    async fn prepare(&self, review: &Self::Review) -> Option<Self::Save>;
    async fn save(&self, save: Self::Save) -> Result<(), AcpProposalSaveError>;
    async fn decline(&self, review: Self::Review) -> bool;
    async fn decline_prepared(&self, save: Self::Save) -> bool;
}

impl<R, S: Clone> Pending<R, S> {
    pub(super) async fn load(surface: &impl Surface<Review = R, Save = S>) -> Option<Self> {
        let origin = surface.origin().await;
        let state = match surface.review().await {
            Some(review) if !surface.preparable(&review) => State::Blocked(review),
            Some(review) => match surface.prepare(&review).await {
                Some(save) => State::Ready(save),
                None => match surface.review().await {
                    Some(fresh) => State::PreparationFailed(fresh),
                    None => State::LoadFailed,
                },
            },
            None => State::LoadFailed,
        };
        let current_origin = surface.origin().await;
        // A run can end and another session can propose while a review loads.
        let same_origin = matches!((&origin, &current_origin), (Ok(before), Ok(after)) if before == after);
        let state = if same_origin { state } else { State::LoadFailed };
        if matches!(state, State::LoadFailed) && !surface.has_pending().await {
            return None;
        }
        Some(Self {
            origin: current_origin.ok().flatten(),
            state,
        })
    }

    pub(super) async fn answer(self, surface: &impl Surface<Review = R, Save = S>, decision: Decision) -> Option<Self> {
        let Self { origin, state } = self;
        match (state, decision) {
            (State::Ready(save) | State::SaveFailed(save), Decision::Approve) => {
                match surface.save(save.clone()).await {
                    Ok(()) => None,
                    Err(AcpProposalSaveError::Retryable) => Some(Self {
                        origin,
                        state: State::SaveFailed(save),
                    }),
                    Err(AcpProposalSaveError::Stale | AcpProposalSaveError::PreviewChanged) => {
                        Self::load(surface).await
                    }
                }
            }
            (State::Ready(save) | State::SaveFailed(save), Decision::Decline) => {
                if surface.decline_prepared(save).await {
                    None
                } else {
                    Self::load(surface).await
                }
            }
            (State::Blocked(review) | State::PreparationFailed(review), Decision::Decline) => {
                if surface.decline(review).await {
                    None
                } else {
                    Self::load(surface).await
                }
            }
            (State::PreparationFailed(_) | State::LoadFailed, Decision::Retry) => Self::load(surface).await,
            (state @ (State::Ready(_) | State::SaveFailed(_) | State::Blocked(_)), Decision::Retry)
            | (state @ (State::Blocked(_) | State::PreparationFailed(_) | State::LoadFailed), Decision::Approve)
            | (state @ State::LoadFailed, Decision::Decline) => Some(Self { origin, state }),
        }
    }
}

impl Surface for AcpProposalSurface {
    type Review = AcpProposalReview;
    type Save = AcpProposalSave;

    async fn origin(&self) -> Result<Option<AcpProposalOrigin>, String> {
        self.pending_origin().await
    }

    async fn has_pending(&self) -> bool {
        AcpProposalSurface::has_pending(self).await
    }

    async fn review(&self) -> Option<Self::Review> {
        self.review_pending().await.ok()
    }

    fn preparable(&self, review: &Self::Review) -> bool {
        review.preview().declaration().is_ok() && review.preview().environment_names().is_empty()
    }

    async fn prepare(&self, review: &Self::Review) -> Option<Self::Save> {
        self.prepare_save(review, Default::default()).await.ok()
    }

    async fn save(&self, save: Self::Save) -> Result<(), AcpProposalSaveError> {
        self.approve(save).await.map(|_| ())
    }

    async fn decline(&self, review: Self::Review) -> bool {
        AcpProposalSurface::decline(self, review).await.is_ok()
    }

    async fn decline_prepared(&self, save: Self::Save) -> bool {
        AcpProposalSurface::decline_prepared(self, save).await.is_ok()
    }
}

#[cfg(test)]
mod tests;

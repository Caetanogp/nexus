//! Decisions available at each stage of a local ACP proposal review.

use crate::code_run::{
    AcpProposalDecline, AcpProposalOrigin, AcpProposalReview, AcpProposalSave, AcpProposalSaveError, AcpProposalSurface,
};

#[derive(Clone, Copy)]
pub(crate) enum Decision {
    Approve,
    Decline,
    Retry,
}

pub(super) enum State<R, S, D> {
    Ready(S),
    Blocked(R),
    PreparationFailed(R),
    SaveFailed(S),
    LoadFailed(Option<D>),
}

pub(super) struct Pending<R = AcpProposalReview, S = AcpProposalSave, D = AcpProposalDecline> {
    pub(super) origin: Option<AcpProposalOrigin>,
    pub(super) state: State<R, S, D>,
}

pub(super) trait Surface {
    type Review;
    type Save: Clone;
    type Dismiss;

    async fn origin(&self) -> Result<Option<AcpProposalOrigin>, String>;
    async fn has_pending(&self) -> bool;
    async fn review(&self) -> Option<Self::Review>;
    fn preparable(&self, review: &Self::Review) -> bool;
    async fn prepare(&self, review: &Self::Review) -> Option<Self::Save>;
    async fn save(&self, save: Self::Save) -> Result<(), AcpProposalSaveError>;
    async fn decline(&self, review: Self::Review) -> bool;
    async fn decline_prepared(&self, save: Self::Save) -> bool;
    async fn pending_decline(&self) -> Option<(AcpProposalOrigin, Self::Dismiss)>;
    async fn decline_pending(&self, pending: Self::Dismiss) -> bool;
}

impl<R, S: Clone, D> Pending<R, S, D> {
    pub(super) async fn load(surface: &impl Surface<Review = R, Save = S, Dismiss = D>) -> Option<Self> {
        let origin = surface.origin().await;
        let state = match surface.review().await {
            Some(review) if !surface.preparable(&review) => State::Blocked(review),
            Some(review) => match surface.prepare(&review).await {
                Some(save) => State::Ready(save),
                None => match surface.review().await {
                    Some(fresh) => State::PreparationFailed(fresh),
                    None => State::LoadFailed(None),
                },
            },
            None => State::LoadFailed(None),
        };
        let current_origin = surface.origin().await;
        // A run can end and another session can propose while a review loads.
        let same_origin = matches!((&origin, &current_origin), (Ok(before), Ok(after)) if before == after);
        let state = if same_origin { state } else { State::LoadFailed(None) };
        let mut origin = current_origin.ok().flatten();
        let state = match state {
            State::LoadFailed(_) if surface.has_pending().await => {
                State::LoadFailed(surface.pending_decline().await.map(|(session, ticket)| {
                    origin = Some(session);
                    ticket
                }))
            }
            State::LoadFailed(_) => return None,
            state => state,
        };
        Some(Self { origin, state })
    }

    pub(super) async fn answer(
        self,
        surface: &impl Surface<Review = R, Save = S, Dismiss = D>,
        decision: Decision,
    ) -> Option<Self> {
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
            (State::LoadFailed(Some(ticket)), Decision::Decline) => {
                if surface.decline_pending(ticket).await {
                    None
                } else {
                    Self::load(surface).await
                }
            }
            (State::PreparationFailed(_) | State::LoadFailed(_), Decision::Retry) => Self::load(surface).await,
            (state @ (State::Ready(_) | State::SaveFailed(_) | State::Blocked(_)), Decision::Retry)
            | (state @ (State::Blocked(_) | State::PreparationFailed(_) | State::LoadFailed(_)), Decision::Approve)
            | (state @ State::LoadFailed(None), Decision::Decline) => Some(Self { origin, state }),
        }
    }
}

impl Surface for AcpProposalSurface {
    type Review = AcpProposalReview;
    type Save = AcpProposalSave;
    type Dismiss = AcpProposalDecline;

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

    async fn pending_decline(&self) -> Option<(AcpProposalOrigin, Self::Dismiss)> {
        AcpProposalSurface::pending_decline(self).await
    }

    async fn decline_pending(&self, pending: Self::Dismiss) -> bool {
        AcpProposalSurface::decline_pending(self, pending).await.is_ok()
    }
}

#[cfg(test)]
mod tests;

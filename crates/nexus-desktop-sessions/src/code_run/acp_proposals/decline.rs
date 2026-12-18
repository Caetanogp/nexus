//! Declining a proposal after its review could not load.

use uuid::Uuid;

use super::{AcpProposalOrigin, AcpProposalSurface, Adapter, OwnerEpoch, STALE, Ticket, UNAVAILABLE, owner_epoch};

/// A decline can affect only this pending ticket on the surface that showed it.
pub struct AcpProposalDecline {
    surface: Uuid,
    owner: OwnerEpoch,
    ticket: Ticket,
}

impl AcpProposalSurface {
    pub async fn pending_decline(&self) -> Option<(AcpProposalOrigin, AcpProposalDecline)> {
        self.work(Adapter::pending_decline).await.ok().flatten()
    }

    pub async fn decline_pending(&self, pending: AcpProposalDecline) -> Result<(), String> {
        self.work(move |adapter, surface| adapter.decline_pending(surface, pending))
            .await
    }
}

impl Adapter {
    pub(super) fn pending_decline(
        &self,
        surface: Uuid,
    ) -> Result<Option<(AcpProposalOrigin, AcpProposalDecline)>, &'static str> {
        let control = self.control.lock().map_err(|_| UNAVAILABLE)?;
        let Some((authority, _)) = control.current().filter(|(_, active)| active.id == surface) else {
            return Ok(None);
        };
        let owner = owner_epoch(&authority);
        Ok(self.proposals.pending(owner).map(|(ticket, run)| {
            (
                AcpProposalOrigin {
                    session_id: run.origin.session_id().to_owned(),
                },
                AcpProposalDecline { surface, owner, ticket },
            )
        }))
    }

    pub(super) fn decline_pending(&self, surface: Uuid, pending: AcpProposalDecline) -> Result<(), &'static str> {
        if surface != pending.surface {
            return Err(STALE);
        }
        if let Ok(authority) = self.surface_authority(surface) {
            if owner_epoch(&authority) != pending.owner {
                return Err(STALE);
            }
            let review = self.resolve_review(&authority, surface, pending.ticket)?;
            return self.decline(&authority, surface, pending.ticket, || {
                self.proposals.decline(pending.owner, &review)
            });
        }

        // The policy or installation can prevent a review. A decline still needs the exact pending ticket.
        let _auth = super::SESSION_AUTH_TRANSITION.read().map_err(|_| UNAVAILABLE)?;
        let control = self.control.lock().map_err(|_| UNAVAILABLE)?;
        let (authority, active) = control.current().ok_or(STALE)?;
        if active.id != surface || owner_epoch(&authority) != pending.owner {
            return Err(STALE);
        }
        let run = self
            .proposals
            .decline_unreviewable(pending.owner, pending.ticket)
            .map_err(super::message)?;
        run.record(super::Outcome::Declined);
        Ok(())
    }
}

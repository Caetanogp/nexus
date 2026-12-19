use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use super::*;
use futures::executor::block_on;

#[derive(Default)]
struct Script {
    reviews: RefCell<VecDeque<Option<u8>>>,
    preparations: RefCell<VecDeque<Option<u8>>>,
    saves: RefCell<VecDeque<Result<(), AcpProposalSaveError>>>,
    pending: Cell<bool>,
    origins: RefCell<VecDeque<&'static str>>,
    origin_error: Cell<bool>,
    dismiss: Cell<Option<u8>>,
    decline_fails: Cell<bool>,
    prepared: RefCell<Vec<u8>>,
    approved: RefCell<Vec<u8>>,
    declined: RefCell<Vec<u8>>,
}

impl Surface for Script {
    type Review = u8;
    type Save = u8;
    type Dismiss = u8;

    async fn origin(&self) -> Result<Option<AcpProposalOrigin>, String> {
        if self.origin_error.get() {
            return Err("Could not read the origin.".into());
        }
        let session = self.origins.borrow_mut().pop_front();
        Ok(session
            .or_else(|| self.pending.get().then_some("session"))
            .map(|session| AcpProposalOrigin {
                session_id: session.into(),
            }))
    }

    async fn has_pending(&self) -> bool {
        self.pending.get()
    }

    async fn review(&self) -> Option<u8> {
        self.reviews.borrow_mut().pop_front().unwrap_or(None)
    }

    fn preparable(&self, review: &u8) -> bool {
        *review != 0
    }

    async fn prepare(&self, review: &u8) -> Option<u8> {
        self.prepared.borrow_mut().push(*review);
        self.preparations.borrow_mut().pop_front().unwrap()
    }

    async fn save(&self, save: u8) -> Result<(), AcpProposalSaveError> {
        self.approved.borrow_mut().push(save);
        self.saves.borrow_mut().pop_front().unwrap()
    }

    async fn decline(&self, review: u8) -> bool {
        self.declined.borrow_mut().push(review);
        !self.decline_fails.replace(false)
    }

    async fn decline_prepared(&self, save: u8) -> bool {
        self.decline(save).await
    }

    async fn pending_decline(&self) -> Option<(AcpProposalOrigin, u8)> {
        self.dismiss.get().map(|ticket| {
            (
                AcpProposalOrigin {
                    session_id: "session".into(),
                },
                ticket,
            )
        })
    }

    async fn decline_pending(&self, pending: u8) -> bool {
        self.decline(pending).await
    }
}

#[test]
fn failed_preparation_reacquires_once_and_retry_requires_a_separate_approval() {
    let surface = Script {
        reviews: RefCell::new([Some(1), Some(2), Some(3)].into()),
        preparations: RefCell::new([None, Some(30)].into()),
        saves: RefCell::new([Ok(())].into()),
        ..Default::default()
    };
    block_on(async {
        let failed = Pending::load(&surface).await.unwrap();
        assert!(matches!(failed.state, State::PreparationFailed(2)));
        let still_failed = failed.answer(&surface, Decision::Approve).await.unwrap();
        assert_eq!(*surface.prepared.borrow(), [1]);
        let ready = still_failed.answer(&surface, Decision::Retry).await.unwrap();
        assert_eq!(*surface.prepared.borrow(), [1, 3]);
        assert!(surface.approved.borrow().is_empty());
        assert!(ready.answer(&surface, Decision::Approve).await.is_none());
        assert_eq!(*surface.approved.borrow(), [30]);
    });
}

#[test]
fn blocked_and_failed_preparations_allow_decline() {
    for (review, fresh) in [(0, 0), (1, 2)] {
        let surface = Script {
            reviews: RefCell::new([Some(review), Some(fresh)].into()),
            preparations: RefCell::new([None].into()),
            ..Default::default()
        };
        block_on(async {
            let pending = Pending::load(&surface).await.unwrap();
            assert!(pending.answer(&surface, Decision::Decline).await.is_none());
            assert_eq!(*surface.declined.borrow(), [fresh]);
            assert!(surface.approved.borrow().is_empty());
        });
    }
}

#[test]
fn save_failure_reuses_the_prepared_save() {
    let surface = Script {
        reviews: RefCell::new([Some(1)].into()),
        preparations: RefCell::new([Some(10)].into()),
        saves: RefCell::new([Err(AcpProposalSaveError::Retryable), Ok(())].into()),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        let failed = pending.answer(&surface, Decision::Approve).await.unwrap();
        assert!(matches!(failed.state, State::SaveFailed(10)));
        assert!(failed.answer(&surface, Decision::Approve).await.is_none());
        assert_eq!(*surface.prepared.borrow(), [1]);
        assert_eq!(*surface.approved.borrow(), [10, 10]);
    });
}

#[test]
fn loading_failure_keeps_the_origin_and_can_retry_until_the_proposal_is_gone() {
    let surface = Script {
        reviews: RefCell::new([None, Some(1)].into()),
        preparations: RefCell::new([Some(10)].into()),
        pending: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let failed = Pending::load(&surface).await.unwrap();
        assert!(matches!(failed.state, State::LoadFailed(_)));
        assert_eq!(failed.origin.as_ref().unwrap().session_id, "session");
        let ready = failed.answer(&surface, Decision::Retry).await.unwrap();
        assert!(ready.answer(&surface, Decision::Decline).await.is_none());
        assert_eq!(*surface.declined.borrow(), [10]);
        surface.pending.set(false);
        assert!(Pending::load(&surface).await.is_none());
    });
}

#[test]
fn stale_or_changed_previews_load_a_fresh_review_before_approval() {
    for error in [AcpProposalSaveError::Stale, AcpProposalSaveError::PreviewChanged] {
        let surface = Script {
            reviews: RefCell::new([Some(1), Some(2)].into()),
            preparations: RefCell::new([Some(10), Some(20)].into()),
            saves: RefCell::new([Err(error)].into()),
            pending: Cell::new(true),
            ..Default::default()
        };
        block_on(async {
            let pending = Pending::load(&surface).await.unwrap();
            let replacement = pending.answer(&surface, Decision::Approve).await.unwrap();
            assert!(matches!(replacement.state, State::Ready(20)));
            assert_eq!(*surface.approved.borrow(), [10]);
        });
    }
}

#[test]
fn a_failed_preparation_without_a_fresh_review_can_only_retry() {
    let surface = Script {
        reviews: RefCell::new([Some(1), None, Some(2)].into()),
        preparations: RefCell::new([None, Some(20)].into()),
        pending: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        assert!(matches!(pending.state, State::LoadFailed(_)));
        let pending = pending.answer(&surface, Decision::Decline).await.unwrap();
        assert!(matches!(pending.state, State::LoadFailed(_)));
        assert!(surface.declined.borrow().is_empty());
        let pending = pending.answer(&surface, Decision::Retry).await.unwrap();
        assert!(matches!(pending.state, State::Ready(20)));
    });
}

#[test]
fn a_new_origin_cannot_receive_the_earlier_review() {
    let surface = Script {
        origins: RefCell::new(["earlier", "replacement"].into()),
        reviews: RefCell::new([Some(1)].into()),
        dismiss: Cell::new(Some(42)),
        preparations: RefCell::new([Some(10)].into()),
        pending: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        assert!(matches!(pending.state, State::LoadFailed(_)));
        assert_eq!(pending.origin.as_ref().unwrap().session_id, "session");
        assert!(matches!(pending.state, State::LoadFailed(Some(42))));
        assert!(pending.answer(&surface, Decision::Approve).await.is_some());
        assert!(surface.approved.borrow().is_empty());
    });
}

#[test]
fn an_origin_read_error_offers_retry_when_the_proposal_still_exists() {
    let surface = Script {
        reviews: RefCell::new([Some(1), Some(2)].into()),
        preparations: RefCell::new([Some(10), Some(20)].into()),
        pending: Cell::new(true),
        origin_error: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        assert!(matches!(pending.state, State::LoadFailed(_)));
        let pending = pending.answer(&surface, Decision::Approve).await.unwrap();
        assert!(surface.approved.borrow().is_empty());
        surface.origin_error.set(false);
        let pending = pending.answer(&surface, Decision::Retry).await.unwrap();
        assert!(matches!(pending.state, State::Ready(20)));
        assert_eq!(pending.origin.unwrap().session_id, "session");
    });
}

#[test]
fn an_unloadable_pending_ticket_can_be_declined() {
    let surface = Script {
        pending: Cell::new(true),
        dismiss: Cell::new(Some(42)),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        assert!(matches!(pending.state, State::LoadFailed(Some(42))));
        assert!(pending.answer(&surface, Decision::Decline).await.is_none());
        assert_eq!(*surface.declined.borrow(), [42]);
    });
}

#[test]
fn a_failed_decline_reloads_the_proposal() {
    let surface = Script {
        reviews: RefCell::new([Some(1), Some(2)].into()),
        preparations: RefCell::new([Some(10), Some(20)].into()),
        pending: Cell::new(true),
        decline_fails: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        let replacement = pending.answer(&surface, Decision::Decline).await.unwrap();
        assert!(matches!(replacement.state, State::Ready(20)));
        assert_eq!(*surface.declined.borrow(), [10]);
    });
}

#[test]
fn a_stale_unloadable_decline_reloads_the_current_proposal() {
    let surface = Script {
        reviews: RefCell::new([None, Some(2)].into()),
        preparations: RefCell::new([Some(20)].into()),
        pending: Cell::new(true),
        dismiss: Cell::new(Some(42)),
        decline_fails: Cell::new(true),
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        let replacement = pending.answer(&surface, Decision::Decline).await.unwrap();
        assert!(matches!(replacement.state, State::Ready(20)));
        assert_eq!(*surface.declined.borrow(), [42]);
    });
}

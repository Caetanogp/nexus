use super::*;
use futures::executor::block_on;
use std::{cell::RefCell, collections::VecDeque};

#[derive(Default)]
struct Script {
    reviews: RefCell<VecDeque<Option<u8>>>,
    preparations: RefCell<VecDeque<Option<u8>>>,
    saves: RefCell<VecDeque<Result<(), AcpProposalSaveError>>>,
    approvals: RefCell<Vec<u8>>,
    pending: bool,
}

impl Surface for Script {
    type Review = u8;
    type Save = u8;

    async fn origin(&self) -> Result<Option<AcpProposalOrigin>, String> {
        Ok(self.pending.then(|| AcpProposalOrigin {
            session_id: "origin".into(),
        }))
    }

    async fn has_pending(&self) -> bool {
        self.pending
    }

    async fn review(&self) -> Option<u8> {
        self.reviews.borrow_mut().pop_front().flatten()
    }

    fn preparable(&self, review: &u8) -> bool {
        *review != 0
    }

    async fn prepare(&self, _: &u8) -> Option<u8> {
        self.preparations.borrow_mut().pop_front().unwrap()
    }

    async fn save(&self, save: u8) -> Result<(), AcpProposalSaveError> {
        self.approvals.borrow_mut().push(save);
        self.saves.borrow_mut().pop_front().unwrap()
    }

    async fn decline(&self, _: u8) -> bool {
        true
    }

    async fn decline_prepared(&self, _: u8) -> bool {
        true
    }
}

#[test]
fn a_failed_preparation_requires_a_fresh_review_and_separate_approval() {
    let surface = Script {
        reviews: RefCell::new([Some(1), Some(2), Some(3)].into()),
        preparations: RefCell::new([None, Some(30)].into()),
        ..Default::default()
    };
    block_on(async {
        let failed = Pending::load(&surface).await.unwrap();
        assert!(matches!(failed.state, State::PreparationFailed(2)));
        let failed = failed.answer(&surface, Decision::Approve).await.unwrap();
        assert!(matches!(failed.state, State::PreparationFailed(2)));
        let ready = failed.answer(&surface, Decision::Retry).await.unwrap();
        assert!(matches!(ready.state, State::Ready(30)));
        assert!(surface.approvals.borrow().is_empty());
    });
}

#[test]
fn a_failed_save_retries_the_same_prepared_save() {
    let surface = Script {
        reviews: RefCell::new([Some(1)].into()),
        preparations: RefCell::new([Some(10)].into()),
        saves: RefCell::new([Err(AcpProposalSaveError::Retryable), Ok(())].into()),
        ..Default::default()
    };
    block_on(async {
        let ready = Pending::load(&surface).await.unwrap();
        let failed = ready.answer(&surface, Decision::Approve).await.unwrap();
        assert!(matches!(failed.state, State::SaveFailed(10)));
        assert!(failed.answer(&surface, Decision::Approve).await.is_none());
        assert_eq!(*surface.approvals.borrow(), [10, 10]);
    });
}

#[test]
fn an_unloadable_pending_review_keeps_its_origin_and_can_retry() {
    let surface = Script {
        reviews: RefCell::new([None, Some(0)].into()),
        pending: true,
        ..Default::default()
    };
    block_on(async {
        let pending = Pending::load(&surface).await.unwrap();
        assert_eq!(pending.origin.as_ref().unwrap().session_id, "origin");
        assert!(matches!(pending.state, State::LoadFailed));
        let blocked = pending.answer(&surface, Decision::Retry).await.unwrap();
        assert!(matches!(blocked.state, State::Blocked(0)));
        assert!(blocked.answer(&surface, Decision::Decline).await.is_none());
        assert!(Pending::load(&Script::default()).await.is_none());
    });
}

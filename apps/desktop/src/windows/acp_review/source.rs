//! The display and its decision both come from the adapter's checked review.

use std::rc::Rc;

use gpui_kit::{App, Task};

use super::Submit;
use crate::code_run::{AcpProposalReview, AcpProposalSave, AcpProposalSaveError, AcpProposalSurface};
use crate::workspace::acp_review::{Preparation, ReviewDecision, ReviewDetails, ReviewError, ReviewSubmission};

pub(super) struct PendingReview {
    pub(super) details: ReviewDetails,
    pub(super) submit: Submit,
}

enum DecisionHandle {
    DeclineOnly(AcpProposalReview),
    Prepared(AcpProposalSave),
}

pub(super) async fn load_review(surface: Rc<AcpProposalSurface>) -> Option<Result<PendingReview, ()>> {
    let (details, decision) = match prepare(&surface).await {
        Ok(pair) => pair,
        Err(_) => return surface.has_pending().await.then_some(Err(())),
    };
    Some(Ok(PendingReview {
        details,
        submit: Box::new(move |answer, _, cx| decision.decide(&surface, answer, cx)),
    }))
}

async fn prepare(surface: &AcpProposalSurface) -> Result<(ReviewDetails, DecisionHandle), String> {
    let review = surface.review_pending().await?;
    if review.preview().declaration().is_ok() && review.preview().environment_names().is_empty() {
        match surface.prepare_save(&review, Default::default()).await {
            Ok(save) => {
                let checked = save.preview();
                let declaration = checked.declaration();
                let details = ReviewDetails {
                    name: checked.name().to_owned(),
                    executable: Ok(declaration.resolved.clone()),
                    args: declaration.args.clone(),
                    working_folder: None,
                    environment_names: checked.environment_names().to_vec(),
                    preparation: Preparation::Ready,
                    requested_groups: checked.requested_groups().to_vec(),
                    tools_enabled: declaration.tools_enabled,
                };
                return Ok((details, DecisionHandle::Prepared(save)));
            }
            Err(_) => {
                // Preparation can invalidate the generation. Reacquire once, without preparing again.
                let fresh = surface.review_pending().await?;
                let details = describe(fresh.preview(), Preparation::Failed);
                return Ok((details, DecisionHandle::DeclineOnly(fresh)));
            }
        }
    }
    Ok((
        describe(review.preview(), Preparation::Blocked),
        DecisionHandle::DeclineOnly(review),
    ))
}

fn describe(preview: &nexus_workbench::acp_profile::setup::Preview, preparation: Preparation) -> ReviewDetails {
    let declaration = preview.declaration();
    ReviewDetails {
        name: preview.name().to_owned(),
        executable: declaration.map(|declaration| declaration.resolved.clone()),
        args: declaration.map_or_else(|_| Vec::new(), |declaration| declaration.args.clone()),
        working_folder: None,
        environment_names: preview.environment_names().to_vec(),
        preparation,
        requested_groups: preview.requested_groups().to_vec(),
        tools_enabled: declaration.is_ok_and(|declaration| declaration.tools_enabled),
    }
}

impl DecisionHandle {
    pub(super) fn decide(
        &self,
        surface: &Rc<AcpProposalSurface>,
        answer: ReviewSubmission,
        cx: &mut App,
    ) -> Task<Result<(), ReviewError>> {
        let surface = surface.clone();
        match (self, answer.decision) {
            (Self::Prepared(save), ReviewDecision::ApproveAndSave) => {
                let save = save.clone();
                cx.spawn(async move |_| match surface.approve(save).await {
                    Ok(_) => Ok(()),
                    Err(AcpProposalSaveError::Retryable) => Err(ReviewError::SaveFailed),
                    Err(AcpProposalSaveError::PreviewChanged | AcpProposalSaveError::Stale) => Err(ReviewError::Stale),
                })
            }
            (Self::Prepared(save), ReviewDecision::Decline) => {
                let save = save.clone();
                cx.spawn(async move |_| surface.decline_prepared(save).await.map_err(|_| ReviewError::Stale))
            }
            (Self::DeclineOnly(review), ReviewDecision::Decline) => {
                let review = review.clone();
                cx.spawn(async move |_| surface.decline(review).await.map_err(|_| ReviewError::Stale))
            }
            (_, ReviewDecision::Dismissed) => Task::ready(Ok(())),
            (Self::DeclineOnly(_), ReviewDecision::ApproveAndSave) => Task::ready(Err(ReviewError::Stale)),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use nexus_workbench::acp_profile::{
        LocalScope,
        setup::{OwnerEpoch, Proposals, validate},
    };
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    use uuid::Uuid;

    #[test]
    fn failed_preparation_displays_the_fresh_declaration_and_allows_real_decline() {
        let dir = tempfile::tempdir().unwrap();
        let command = dir.path().join("selected");
        let select = |name: &str| {
            let target = dir.path().join(name);
            fs::write(&target, b"fixture").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
            symlink(&target, &command).unwrap();
            target.canonicalize().unwrap()
        };
        let original = select("first");
        let owner = OwnerEpoch::new(
            LocalScope {
                installation: Uuid::new_v4(),
                user: Uuid::new_v4(),
            },
            Uuid::new_v4(),
        );
        let proposals = Proposals::default();
        proposals.set_owner(Some(owner));
        let proposal = validate(
            &serde_json::json!({
                "version":1, "name":"Example", "protocol":"acp", "command":command, "args":["two words"]
            })
            .to_string(),
        )
        .unwrap();
        let ticket = proposals.submit(owner, proposal, ()).unwrap();
        let old = proposals.review(owner, ticket).unwrap();
        assert_eq!(old.preview().declaration().unwrap().resolved, original);
        fs::remove_file(&command).unwrap();
        let replacement = select("second");
        let fresh = proposals.review(owner, ticket).unwrap();
        let details = describe(fresh.preview(), Preparation::Failed);
        assert_eq!(details.executable.unwrap(), replacement);
        assert_eq!(details.args, ["two words"]);
        assert_eq!(details.preparation, Preparation::Failed);
        assert!(proposals.decline(owner, &old).is_err());
        proposals.decline(owner, &fresh).unwrap();
        assert!(proposals.pending(owner).is_none());
    }
}

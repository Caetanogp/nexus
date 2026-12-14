//! Project trust and review checkout limits for agent-started sessions.
//!
//! A session in a project the person has not trusted, or in a worktree checked out from someone else's pull request,
//! may be reading text the person never vouched for. An untrusted project's session starts nothing. A review session
//! starts only local subsessions on its own pull request (`CallerTrust::ReviewContained`), so text in the pull
//! request gains no reach it does not already have.
//!
//! A trusted project's own worktree whose Claude settings differ from the project folder's still starts with the
//! project's settings off (`claude_trust::launch`), but it may start sessions: the difference says which settings
//! load, not who wrote the text the session reads, and each child gets the same launch check in its own worktree.

use super::{OrchCode, OrchError, refuse};
use crate::project_lookup::find_project;
use crate::store::ThreadRecord;
use crate::{NewReview, Workbench};

const GONE: &str = "This session's project is no longer open in Nexus. \
                    This session can't start or schedule other sessions. \
                    Open the project again in Nexus.";

const NOT_ANSWERED: &str = "This project needs a trust decision. \
                            This session can't start or schedule other sessions. \
                            To trust the project, right-click the project in the Nexus sidebar and choose Trust project.";

const NOT_TRUSTED: &str = "You chose Don't trust for this project. \
                           This session can't start or schedule other sessions. \
                           Start a session from Nexus. \
                           To trust the project, right-click the project in the Nexus sidebar and choose Trust project.";

const TRUST_UNREADABLE: &str = "Nexus could not read this project's trust answer. \
                               This session can't start or schedule other sessions. Try again.";

pub(super) const REVIEW_PROJECT: &str = "A review session can only start subsessions in its own project.";

const REVIEW_OWN_TREE: &str = "A review session can only reach its parent and its own subsessions.";
const UNTRUSTED_OWN_TREE: &str = "A session in an untrusted project can only reach its parent and its own subsessions.";

/// What a caller may start: anything, or only a review of its own pull request.
pub(crate) enum CallerTrust {
    Free,
    ReviewContained { project_id: String, review: NewReview },
}

impl CallerTrust {
    /// Checks a project id already resolved for discovery or admission.
    pub(super) fn check_project(&self, project_id: &str) -> Result<(), OrchError> {
        match self {
            Self::ReviewContained { project_id: own, .. } if own != project_id => {
                refuse(OrchCode::ProjectUntrusted, REVIEW_PROJECT)
            }
            Self::Free | Self::ReviewContained { .. } => Ok(()),
        }
    }

    /// Resolves an explicit target with the same selectors as a regular start.
    pub(crate) fn check_target(&self, workbench: &Workbench, target: Option<&str>) -> Result<(), OrchError> {
        if matches!(self, Self::ReviewContained { .. })
            && let Some(target) = target.map(str::trim).filter(|target| !target.is_empty())
        {
            let projects = workbench.store().projects()?;
            let project = find_project(&projects, target)
                .map_err(|_| OrchError::new(OrchCode::ProjectUntrusted, REVIEW_PROJECT))?;
            self.check_project(&project.id)?;
        }
        Ok(())
    }

    pub(crate) fn require_free(&self, review_message: &str) -> Result<(), OrchError> {
        match self {
            Self::Free => Ok(()),
            Self::ReviewContained { .. } => refuse(OrchCode::ProjectUntrusted, review_message),
        }
    }
}

impl Workbench {
    /// Reads the caller's start policy. An unreadable trust answer counts as unanswered.
    pub(crate) fn caller_trusted(&self, caller: &ThreadRecord) -> Result<CallerTrust, OrchError> {
        let Some(project) = self.store().project(&caller.summary.project_id)? else {
            return refuse(OrchCode::ProjectNotOpen, GONE);
        };
        match self.store().claude_trust(&project.id) {
            Ok(Some(true)) => {}
            Ok(Some(false)) => return refuse(OrchCode::ProjectUntrusted, NOT_TRUSTED),
            Ok(None) => return refuse(OrchCode::ProjectUntrusted, NOT_ANSWERED),
            Err(error) => {
                eprintln!("nexus-workbench: could not read the project's Claude trust: {error}");
                return refuse(OrchCode::ProjectUntrusted, TRUST_UNREADABLE);
            }
        }
        Ok(self.review_containment(caller, &project.id))
    }

    /// Why the caller may reach only the sessions of its own tree (message, list and subscribe to peers), as the
    /// refusal says it; None when it may reach any. A review session, and a session whose project is not trusted or
    /// whose trust can't be read, may not reach others.
    pub(crate) fn tree_limit(&self, caller: &ThreadRecord) -> Option<&'static str> {
        match self.caller_trusted(caller) {
            Ok(CallerTrust::Free) => None,
            Ok(CallerTrust::ReviewContained { .. }) => Some(REVIEW_OWN_TREE),
            Err(_) => Some(UNTRUSTED_OWN_TREE),
        }
    }

    /// `ReviewContained` for a session whose worktree checks out a pull request, else `Free`.
    /// Trust is not read here: a review session is contained whatever the project's answer.
    fn review_containment(&self, caller: &ThreadRecord, project_id: &str) -> CallerTrust {
        let Some(worktree) = self.worktree_of(caller) else {
            return CallerTrust::Free;
        };
        let Some(review) = worktree.review.clone() else {
            return CallerTrust::Free;
        };
        CallerTrust::ReviewContained {
            project_id: project_id.to_string(),
            review: NewReview {
                number: review.number,
                url: review.url,
                // make_review_worktree stores the base as a remote-tracking branch.
                base: worktree
                    .base
                    .strip_prefix("origin/")
                    .unwrap_or(&worktree.base)
                    .to_string(),
                tool_path: self.inner.host.tool_path(),
                commit: crate::git::head_commit(std::path::Path::new(&worktree.path)),
            },
        }
    }
}

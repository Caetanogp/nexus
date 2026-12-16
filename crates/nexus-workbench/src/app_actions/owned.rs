//! Which sessions and projects an agent may act on: any the person owns in the organization Nexus is signed in to,
//! in any project. Not only the caller's own subsessions.
//!
//! A session synced to an account is the person's when that account is the one signed in now. A session that is not
//! synced lives only in this computer's store, under the signed-in organization's scope, so it is the person's too.
//! Side chats belong to the session they sit beside, and are left out. Projects are this computer's list, so every
//! one is the person's.

use super::Targets;
use crate::Workbench;
use crate::event::Project;
use crate::linked::{OrchCode, OrchError};
use crate::store::ThreadRecord;

/// The person's sessions and projects, as [`Targets`].
pub struct Owned<'a> {
    workbench: &'a Workbench,
}

const NOT_OWNED: &str = "That session is not one of the person's in the organization Nexus is signed in to.";

impl<'a> Owned<'a> {
    pub fn new(workbench: &'a Workbench) -> Owned<'a> {
        Owned { workbench }
    }

    fn owns(&self, record: &ThreadRecord) -> Result<bool, OrchError> {
        if !self.workbench.in_scope(&record.scope) || record.summary.side_chat {
            return Ok(false);
        }
        // Its own statement: a guard in a `match` scrutinee lives to the end of the match, and
        // `session_sync_identity` takes the store again. std's Mutex does not re-enter: that hung the app.
        let target = self.workbench.store().sync_target(&record.summary.id)?;
        Ok(match target {
            Some(owner) => {
                self.workbench.session_sync_identity(&owner.identity.scope).as_ref() == Some(&owner.identity)
            }
            None => true,
        })
    }
}

impl Targets for Owned<'_> {
    fn session(&self, id: &str) -> Result<ThreadRecord, OrchError> {
        let Some(record) = self.workbench.reader().thread(id)? else {
            return Err(OrchError::new(
                OrchCode::BadInput,
                format!("No session has the id {id}."),
            ));
        };
        if !self.owns(&record)? {
            return Err(OrchError::new(OrchCode::NotOwned, NOT_OWNED));
        }
        Ok(record)
    }

    fn sessions(&self) -> Result<Vec<ThreadRecord>, OrchError> {
        let scope = self.workbench.config().scope;
        // Read first, then let the store go: `owns` takes it again for each session.
        let records = self.workbench.store().threads(&scope)?;
        let mut owned = Vec::new();
        for record in records {
            if self.owns(&record)? {
                owned.push(record);
            }
        }
        Ok(owned)
    }

    fn project(&self, id: &str) -> Result<Project, OrchError> {
        self.workbench
            .store()
            .project(id)?
            .ok_or_else(|| OrchError::new(OrchCode::BadInput, format!("No project has the id {id}.")))
    }

    fn projects(&self) -> Result<Vec<Project>, OrchError> {
        Ok(self.workbench.projects()?)
    }
}

#[cfg(test)]
#[path = "owned_tests.rs"]
mod tests;

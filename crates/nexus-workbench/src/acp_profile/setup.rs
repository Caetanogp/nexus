//! Agent input enters through validation. The local person reviews the resulting declaration.

use super::{Declaration, LocalScope, Profile, Review, ToolGroup, policy};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

mod save;
pub use save::SaveReview;

/// An untrusted portable profile that passed validation. Keep it out of agent responses and logs.
pub struct Proposal {
    profile: Profile,
    digest: [u8; 32],
}

impl Proposal {
    pub(crate) fn requires_environment(&self) -> bool {
        !self.profile.environment_names().is_empty()
    }
}

pub fn validate(json: &str) -> Result<Proposal, String> {
    let profile = Profile::parse(json).map_err(|error| {
        // The portable import diagnostic can name an unknown key supplied by the caller.
        if error.starts_with("unknown field ") {
            return "Remove unknown fields. Use version, name, protocol, command, args, env, and nexusTools. In nexusTools, use enabled and groups.".into();
        }
        error
    })?;
    let normalized = profile
        .persisted_json()
        .map_err(|_| "Limit normalized profile JSON to 64 KiB. Shorten the fields.")?;
    Ok(Proposal {
        profile,
        digest: Sha256::digest(normalized).into(),
    })
}

/// Construct from the trusted account snapshot. Use a new epoch on each account transition.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OwnerEpoch {
    scope: LocalScope,
    epoch: Uuid,
}

impl OwnerEpoch {
    pub fn new(scope: LocalScope, epoch: Uuid) -> Self {
        Self { scope, epoch }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Unavailable,
    Conflict,
    Duplicate,
    Declined,
    /// The current owner epoch has used its proposal decision budget.
    Capacity,
}

mod queue;
use queue::Generation;
pub(super) use queue::Reservation;
pub use queue::{Proposals, ReviewReservation, SaveError, Ticket};

#[cfg(test)]
use queue::MAX_DECISIONS_PER_EPOCH;

fn resolve(profile: &Profile) -> Result<Declaration, &'static str> {
    let declaration = profile.declaration(BTreeMap::new())?;
    policy::executable(&declaration.resolved)?;
    Ok(declaration)
}

/// A local decision belongs to one opening of the proposal. Keep it in the human flow.
pub struct ProposalReview {
    generation: Generation,
    preview: Preview,
}

impl ProposalReview {
    pub fn ticket(&self) -> Ticket {
        self.generation.ticket
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }
}

/// Display locally with the profile review warning. This can contain sensitive paths and arguments.
pub struct Preview {
    owner: OwnerEpoch,
    name: String,
    environment_names: Vec<String>,
    requested_groups: Vec<ToolGroup>,
    declaration: Result<Declaration, &'static str>,
}

impl Preview {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn environment_names(&self) -> &[String] {
        &self.environment_names
    }

    pub fn requested_groups(&self) -> &[ToolGroup] {
        &self.requested_groups
    }

    /// Environment values are absent. Display the requested names separately.
    pub fn declaration(&self) -> Result<&Declaration, &'static str> {
        self.declaration.as_ref().map_err(|&error| error)
    }

    /// Compare the displayed declaration with the normal registry review before approving.
    pub fn matches(&self, owner: OwnerEpoch, review: &Review) -> bool {
        let Ok(displayed) = self.declaration() else {
            return false;
        };
        let current = review.declaration();
        self.owner == owner
            && review.owner() == owner.scope
            && displayed.command == current.command
            && displayed.resolved == current.resolved
            && displayed.args == current.args
            && displayed.tools_enabled == current.tools_enabled
            && displayed.tools == current.tools
            && self.environment_names.len() == current.environment.len()
            && self
                .environment_names
                .iter()
                .all(|key| current.environment.contains_key(key))
    }
}

#[cfg(test)]
mod tests;

//! Identities and admission for local custom sessions.

use crate::acp_profile::{ApprovedProfile, LocalScope, ProfileId, Profiles};
use crate::event::SessionAgent;
use crate::store::custom::HistoryScope;
use uuid::Uuid;

/// Static dispatch for the ACP adapter. Profile data belongs to a session.
pub struct Acp;

pub const LOCAL_ONLY: &str = "Custom ACP sessions require an approved local profile in Nexus Desktop.";
pub const UNAVAILABLE: &str = "Custom ACP sessions are unavailable in this build.";

/// An account check for a grant request must not wait behind an account transition.
pub enum GrantOwnerError {
    Busy,
    Withdrawn,
}
const SELECTION_OWNER_CHANGED: &str = "The active account changed after selecting the local ACP profile.";

/// Refuse custom identities before using any built-in launch services or storage.
pub fn require_builtin(agent: SessionAgent) -> Result<(), String> {
    if agent == SessionAgent::Acp {
        return Err(LOCAL_ONLY.into());
    }
    Ok(())
}

/// Refuse a local profile on a string-valued Gateway start boundary.
pub fn require_builtin_wire(agent: &str) -> crate::Result<()> {
    if agent == SessionAgent::Acp.as_str() || ProfileId::parse(agent).is_some() {
        return Err(LOCAL_ONLY.into());
    }
    Ok(())
}

/// A validated session identity. The native conversation ID is separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionIdentity {
    Builtin(Builtin),
    Acp(ProfileId),
}

/// A built-in tag validated at the identity boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Builtin(SessionAgent);

impl SessionIdentity {
    pub fn new(agent: SessionAgent, profile: Option<ProfileId>) -> Result<Self, &'static str> {
        match (agent, profile) {
            (SessionAgent::Acp, Some(profile)) => Ok(Self::Acp(profile)),
            (SessionAgent::Acp, None) => Err("Supply the local ACP profile ID."),
            (agent, None) => Ok(Self::Builtin(Builtin(agent))),
            (_, Some(_)) => Err("Only a custom ACP session can name a local profile."),
        }
    }

    pub fn agent(self) -> SessionAgent {
        match self {
            Self::Builtin(Builtin(agent)) => agent,
            Self::Acp(_) => SessionAgent::Acp,
        }
    }
}

/// Request on the Desktop-only route. It carries no Gateway payer, account folder or provider.
pub struct LaunchRequest {
    profile: ProfileId,
    revision: Uuid,
    scope: HistoryScope,
    owner_epoch: u64,
}

/// The approval projected for one session. Refresh it from the registry at admission.
pub struct Start<'a> {
    pub(crate) profile: ApprovedProfile<'a>,
    pub(crate) scope: HistoryScope,
    owner_epoch: u64,
    pub(crate) native_id: Option<String>,
}

impl Start<'_> {
    pub fn identity(&self) -> SessionIdentity {
        SessionIdentity::Acp(self.profile.id())
    }

    pub fn harness(&self) -> &'static dyn crate::harness::Harness {
        crate::harness::harness(self.identity().agent())
    }

    pub fn name(&self) -> &str {
        self.profile.name()
    }

    pub fn native_id(&self) -> Option<&str> {
        self.native_id.as_deref()
    }

    pub fn check_protocol(&self) -> crate::Result<()> {
        Err(UNAVAILABLE.into())
    }
}

fn approved<'a>(
    profiles: &'a mut Profiles,
    profile: ProfileId,
    owner: LocalScope,
) -> crate::Result<ApprovedProfile<'a>> {
    profiles
        .resolve(profile, owner)
        .ok_or_else(|| "Approve this local ACP profile before starting a session.".into())
}

impl LaunchRequest {
    fn resolve<'a>(
        self,
        scope: HistoryScope,
        owner: LocalScope,
        owner_epoch: u64,
        profiles: &'a mut Profiles,
        native_id: Option<String>,
    ) -> crate::Result<Start<'a>> {
        if self.scope != scope || self.owner_epoch != owner_epoch {
            return Err(SELECTION_OWNER_CHANGED.into());
        }
        let profile = approved(profiles, self.profile, owner)?;
        if profile.revision() != self.revision {
            return Err("The local ACP profile approval changed. Select the profile again.".into());
        }
        Ok(Start {
            profile,
            scope,
            owner_epoch,
            native_id,
        })
    }
}

#[cfg(target_os = "linux")]
mod cwd;
mod history;
#[cfg(target_os = "linux")]
pub use cwd::CwdIdentity;
mod runtime;
#[cfg(target_os = "linux")]
pub(crate) use runtime::DispatchedApproval;
pub(crate) use runtime::Processes;
pub use runtime::{LocalEvent, LocalProcess, StartLocal};
#[cfg(target_os = "linux")]
mod spawn;
#[cfg(target_os = "linux")]
use history::AccessError;
#[cfg(target_os = "linux")]
pub(crate) mod tool_grant;
pub(crate) use history::Recovery;
pub use history::{History, Run};

#[cfg(test)]
mod tests;

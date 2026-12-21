//! Identities and admission for local custom sessions.
//!
//! Custom history stays on this machine in `custom_threads` and `custom_events`.
//! The local ACP owner supplies the installation, owner and scope for session access.
//! See `crates/nexus-workbench/src/local_acp/README.md` for the storage design.

use crate::acp_profile::{ApprovedProfile, LocalScope, ProfileId, Profiles};
use crate::event::SessionAgent;
use crate::store::custom::HistoryScope;
use uuid::Uuid;

/// Static dispatch for the ACP adapter. Profile data belongs to a session.
pub struct Acp;

pub const LOCAL_ONLY: &str = "Custom ACP sessions require an approved local profile in Nexus Desktop.";
pub const UNAVAILABLE: &str = "Custom ACP sessions are unavailable in this build.";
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

/// Custom thread IDs use canonical version 7 UUIDs.
pub fn is_custom_thread_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.get_version() == Some(uuid::Version::SortRand) && uuid.to_string() == id)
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
    pub fn parse(value: &str) -> Option<Self> {
        SessionAgent::parse(value)
            .map(|agent| Self::Builtin(Builtin(agent)))
            .or_else(|| ProfileId::parse(value).map(Self::Acp))
    }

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
}

/// The approval projected for one session. Refresh it from the registry at admission.
pub struct Start<'a> {
    pub(crate) profile: ApprovedProfile<'a>,
    pub(crate) scope: HistoryScope,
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
        profiles: &'a mut Profiles,
        native_id: Option<String>,
    ) -> crate::Result<Start<'a>> {
        if self.scope != scope {
            return Err(SELECTION_OWNER_CHANGED.into());
        }
        let profile = approved(profiles, self.profile, owner)?;
        if profile.revision() != self.revision {
            return Err("The local ACP profile approval changed. Select the profile again.".into());
        }
        Ok(Start {
            profile,
            scope,
            native_id,
        })
    }
}

mod history;
mod runtime;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use runtime::DispatchedApproval;
pub(crate) use runtime::Processes;
#[cfg(target_os = "linux")]
pub use runtime::install_launch_setup;
#[cfg(all(feature = "local-acp-test-support", any(target_os = "linux", target_os = "macos")))]
#[doc(hidden)]
pub use runtime::runtime_tests;
pub use runtime::{LocalEvent, LocalProcess, StartLocal, check_launch_policy, launch_configured};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod memory_tools;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod spawn;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use history::AccessError;
pub(crate) use history::Recovery;
pub use history::{History, Run};

#[cfg(test)]
mod tests;

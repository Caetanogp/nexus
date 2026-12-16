//! Credential names and delivery rules for Nexus cloud machines and Desktop.

use std::time::Duration;

pub mod agent_link;
pub mod agent_session;
pub mod agent_tools;
pub mod desktop_sign_in;
pub mod github_setup;
pub mod host_socket;
pub mod loopback_grant;
pub mod machine_key;
pub mod machine_ssh_key;
pub mod person_github;
pub mod plan_sign_in;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    Anthropic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    MachineKey,
    AgentSession,
    AgentTools,
    GithubSetup,
    PersonGithub,
    PlanSignIn(Provider),
    HostSocket,
    AgentLink,
    MachineSshKey,
    LoopbackGrant,
    DesktopSignIn,
}

impl Kind {
    pub const ALL: [Self; 11] = [
        Self::MachineKey,
        Self::AgentSession,
        Self::AgentTools,
        Self::GithubSetup,
        Self::PersonGithub,
        Self::PlanSignIn(Provider::Anthropic),
        Self::HostSocket,
        Self::AgentLink,
        Self::MachineSshKey,
        Self::LoopbackGrant,
        Self::DesktopSignIn,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MachineKey => "machine-key",
            Self::AgentSession => "agent-session",
            Self::AgentTools => "agent-tools",
            Self::GithubSetup => "github-setup",
            Self::PersonGithub => "person-github",
            Self::PlanSignIn(Provider::Anthropic) => "plan-sign-in-anthropic",
            Self::HostSocket => "host-socket",
            Self::AgentLink => "agent-link",
            Self::MachineSshKey => "machine-ssh-key",
            Self::LoopbackGrant => "loopback-grant",
            Self::DesktopSignIn => "desktop-sign-in",
        }
    }

    pub fn definition(self) -> &'static dyn CredentialKind {
        match self {
            Self::MachineKey => &machine_key::MachineKey,
            Self::AgentSession => &agent_session::AgentSession,
            Self::AgentTools => &agent_tools::AgentTools,
            Self::GithubSetup => &github_setup::GithubSetup,
            Self::PersonGithub => &person_github::PersonGithub,
            Self::PlanSignIn(Provider::Anthropic) => &plan_sign_in::Anthropic,
            Self::HostSocket => &host_socket::HostSocket,
            Self::AgentLink => &agent_link::AgentLink,
            Self::MachineSshKey => &machine_ssh_key::MachineSshKey,
            Self::LoopbackGrant => &loopback_grant::LoopbackGrant,
            Self::DesktopSignIn => &desktop_sign_in::DesktopSignIn,
        }
    }

    pub fn env_names(self) -> impl Iterator<Item = &'static str> {
        self.definition()
            .deliveries()
            .iter()
            .filter_map(|(_, delivery)| match delivery {
                Delivery::Env(name) | Delivery::ModelSlot { name, .. } | Delivery::PlanUsageHeader { name, .. } => {
                    Some(*name)
                }
                Delivery::File { .. }
                | Delivery::Memory
                | Delivery::GitHeader
                | Delivery::Header(_)
                | Delivery::Keychain(_)
                | Delivery::GhLogin
                | Delivery::Provision
                | Delivery::SocketHello => None,
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Holder {
    Device,
    Host,
    Agent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchToken {
    Session,
    MachineFallback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelToken {
    Launch(LaunchToken),
    /// Codex uses the machine key as a fallback. Nexus's own cloud agent uses it when Gateway mints no tools token
    /// ([`agent_tools`]).
    MachineFallbackOrNexus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    Env(&'static str),
    ModelSlot {
        name: &'static str,
        token: ModelToken,
    },
    PlanUsageHeader {
        name: &'static str,
        token: LaunchToken,
    },
    File {
        path: &'static str,
        mode: u32,
        pointer_env: Option<&'static str>,
    },
    Memory,
    GitHeader,
    Header(&'static str),
    Keychain(&'static str),
    GhLogin,
    Provision,
    SocketHello,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Custody {
    Minted,
    /// The keychain keeps the Desktop's copy. A host can receive a copy for use.
    DeviceOnly {
        keychain_account: &'static str,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifetime {
    UntilRevoked,
    AtMost(Duration),
    SetBy(&'static str),
    OneRun,
    UntilHostTokenRemoved,
    UntilMachineForgotten,
}

pub trait CredentialKind: Sync {
    fn deliveries(&self) -> &'static [(Holder, Delivery)];
    fn custody(&self) -> Custody;
    fn lifetime(&self) -> Lifetime;
    fn terms(&self) -> Option<&'static str>;
    fn shape(&self) -> Option<fn(&str) -> bool>;
}

pub const PRIVATE_FILE_MODE: u32 = 0o600;
pub const AGENT_ENV_FILE: &str = "agent.env";
pub const AGENT_ENV_PATH: &str = "~/.nexus/host/agent.env";
pub const ANTHROPIC_AUTH_ENV: &str = "ANTHROPIC_AUTH_TOKEN";
pub const NEXUS_API_KEY_ENV: &str = "NEXUS_API_KEY";
pub const OTEL_LOGS_HEADERS_ENV: &str = "OTEL_EXPORTER_OTLP_LOGS_HEADERS";

#[cfg(test)]
mod tests;

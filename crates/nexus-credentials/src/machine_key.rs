//! Gateway mints the key when it creates a machine and revokes it when it deletes the machine.
//! Gateway decides the key's scope. Every agent can read it while agents run as the host's OS user.
//! Treat the key as acting for the person.
//! Where Gateway mints an agent tools token ([`super::agent_tools`]), Nexus's own agent, the built-in `nexus` MCP
//! server and `run/nexus-cli.json` get that token in place of this key. The built-in server still makes its session
//! link with this key.

use super::*;

pub const HOST_DIR_ENV: &str = "NEXUS_HOST_DIR";
pub const CREDENTIALS_FILE: &str = "credentials";
pub const CREDENTIALS_PATH: &str = "~/.nexus/host/credentials";
pub const CLI_CONFIG_PATH: &str = "run/nexus-cli.json";
pub const CLI_CONFIG_ENV: &str = "NEXUS_CONFIG";
/// The field of the CLI config at [`CLI_CONFIG_PATH`] that names the host's folder when the host redacts the CLI's
/// writes ([`crate::host_socket::REDACT_CALL`]). Absent: the CLI sends its writes as they are.
pub const CLI_REDACTION_FIELD: &str = "hostRedaction";
pub const OPENCODE_KEY_ENV: &str = "NEXUS_OPENCODE_API_KEY";
pub const CLOUD_TOOLS_ENV: &str = "NEXUS_MCP_TOKEN";

pub(super) struct MachineKey;

impl CredentialKind for MachineKey {
    fn deliveries(&self) -> &'static [(Holder, Delivery)] {
        &[
            (
                Holder::Host,
                Delivery::File {
                    path: CREDENTIALS_PATH,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: None,
                },
            ),
            (
                Holder::Agent,
                Delivery::File {
                    path: CREDENTIALS_PATH,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: None,
                },
            ),
            (
                Holder::Agent,
                Delivery::File {
                    path: CLI_CONFIG_PATH,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: Some(CLI_CONFIG_ENV),
                },
            ),
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: ANTHROPIC_AUTH_ENV,
                    token: ModelToken::Launch(LaunchToken::MachineFallback),
                },
            ),
            (
                Holder::Agent,
                Delivery::ModelSlot {
                    name: NEXUS_API_KEY_ENV,
                    token: ModelToken::MachineFallbackOrNexus,
                },
            ),
            (
                Holder::Agent,
                Delivery::PlanUsageHeader {
                    name: OTEL_LOGS_HEADERS_ENV,
                    token: LaunchToken::MachineFallback,
                },
            ),
            (Holder::Agent, Delivery::Env(OPENCODE_KEY_ENV)),
            (Holder::Agent, Delivery::Env(CLOUD_TOOLS_ENV)),
        ]
    }

    fn custody(&self) -> Custody {
        Custody::Minted
    }

    fn lifetime(&self) -> Lifetime {
        Lifetime::UntilRevoked
    }

    fn terms(&self) -> Option<&'static str> {
        None
    }

    fn shape(&self) -> Option<fn(&str) -> bool> {
        None
    }
}

//! The person's Gateway sign-in on Desktop: one per Gateway, the account being the Gateway's URL.
//!
//! Desktop keeps it in the OS credential store under [`KEYCHAIN_SERVICE`]: the Keychain on macOS, Credential Manager
//! on Windows. On Linux it is the owner-only [`LINUX_FILE`] in Desktop's config folder, or the Secret Service with
//! [`LINUX_KEYRING_FLAG`] on. On Windows with [`AGENT_SANDBOX_FLAG`] on, it moves to the sealed [`WINDOWS_SEALED_FILE`],
//! in a folder agents cannot read. A local agent gets it only where Gateway gives that agent no key of its own: Codex,
//! Claude Code and OpenCode without a session token, Nexus's own agent and the built-in `nexus` MCP server without an
//! agent tools token.

use super::*;

pub const KEYCHAIN_SERVICE: &str = "xyz.nexus.desktop";
/// The entry's account: the Gateway's URL.
pub const KEYCHAIN_ACCOUNT: &str = "<gateway-url>";
/// The Linux file, in Desktop's config folder (`~/.config/xyz.nexus.desktop`).
pub const LINUX_FILE: &str = "vault.json";
/// The switch that moves the Linux sign-in from [`LINUX_FILE`] to the Secret Service.
pub const LINUX_KEYRING_FLAG: &str = "NEXUS_DESKTOP_LINUX_KEYRING";
/// The switch that runs local coding agents in a read sandbox, and on Windows moves the sign-in out of Credential
/// Manager.
pub const AGENT_SANDBOX_FLAG: &str = "NEXUS_DESKTOP_AGENT_SANDBOX";
/// The Windows sealed file (DPAPI), in `%LOCALAPPDATA%/nexus-desktop-gpui/sealed`.
pub const WINDOWS_SEALED_FILE: &str = "vault.bin";

pub(super) struct DesktopSignIn;

impl CredentialKind for DesktopSignIn {
    fn deliveries(&self) -> &'static [(Holder, Delivery)] {
        &[
            (Holder::Device, Delivery::Keychain(KEYCHAIN_ACCOUNT)),
            (
                Holder::Device,
                Delivery::File {
                    path: LINUX_FILE,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: None,
                },
            ),
            (
                Holder::Device,
                Delivery::File {
                    path: WINDOWS_SEALED_FILE,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: None,
                },
            ),
            (Holder::Agent, Delivery::Env(ANTHROPIC_AUTH_ENV)),
            (Holder::Agent, Delivery::Env(NEXUS_API_KEY_ENV)),
            (Holder::Agent, Delivery::Env(machine_key::OPENCODE_KEY_ENV)),
            (Holder::Agent, Delivery::Env(machine_key::CLOUD_TOOLS_ENV)),
        ]
    }

    fn custody(&self) -> Custody {
        Custody::DeviceOnly {
            keychain_account: KEYCHAIN_ACCOUNT,
        }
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

//! The host creates the token on first start and reuses it while the token file exists.
//! Desktop reads it over SSH for the hello that authenticates a connection to that host.

use super::*;

pub const TOKEN_FILE: &str = "token";
pub const TOKEN_PATH: &str = "~/.nexus/host/token";
/// The host's call that redacts the known secret values in a write's JSON body, for a client in its folder: the
/// built-in `nexus` server and, on a cloud machine, the agent's `nexus` CLI.
pub const REDACT_CALL: &str = "host_redact_mcp_body";

pub(super) struct HostSocket;

impl CredentialKind for HostSocket {
    fn deliveries(&self) -> &'static [(Holder, Delivery)] {
        &[
            (
                Holder::Host,
                Delivery::File {
                    path: TOKEN_PATH,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: None,
                },
            ),
            (Holder::Device, Delivery::SocketHello),
        ]
    }

    fn custody(&self) -> Custody {
        Custody::Minted
    }

    fn lifetime(&self) -> Lifetime {
        Lifetime::UntilHostTokenRemoved
    }

    fn terms(&self) -> Option<&'static str> {
        None
    }

    fn shape(&self) -> Option<fn(&str) -> bool> {
        None
    }
}

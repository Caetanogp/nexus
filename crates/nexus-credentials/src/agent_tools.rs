//! Gateway mints this token for Nexus's own agent and the built-in tools, when it offers one
//! (`POST /v1/agents/tools-token`). It names the cloud session the request names, or no session. It reaches only
//! the tool routes Gateway lists: pages, design systems, connector reads, who it is, the organization's settings, and
//! model calls on no session.
//! Nexus's own agent uses it in `NEXUS_API_KEY`. On a cloud machine, the built-in `nexus` MCP server and the agent's
//! `nexus` CLI use it too. Otherwise they use the machine key, or Desktop's sign-in for Nexus's own agent.

use super::*;
use machine_key::{CLI_CONFIG_ENV, CLI_CONFIG_PATH, CLOUD_TOOLS_ENV};

pub(super) struct AgentTools;

impl CredentialKind for AgentTools {
    fn deliveries(&self) -> &'static [(Holder, Delivery)] {
        &[
            (Holder::Agent, Delivery::Env(NEXUS_API_KEY_ENV)),
            (Holder::Agent, Delivery::Env(CLOUD_TOOLS_ENV)),
            (
                Holder::Agent,
                Delivery::File {
                    path: CLI_CONFIG_PATH,
                    mode: PRIVATE_FILE_MODE,
                    pointer_env: Some(CLI_CONFIG_ENV),
                },
            ),
        ]
    }

    fn custody(&self) -> Custody {
        Custody::Minted
    }

    fn lifetime(&self) -> Lifetime {
        Lifetime::SetBy("Gateway")
    }

    fn terms(&self) -> Option<&'static str> {
        None
    }

    fn shape(&self) -> Option<fn(&str) -> bool> {
        None
    }
}

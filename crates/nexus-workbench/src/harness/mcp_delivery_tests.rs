use std::collections::BTreeMap;

use super::{AppTools, McpDelivery, McpServer, harness};
use crate::event::SessionAgent;
use crate::mcp_servers::{BUILTIN, builtin};

#[derive(Debug, PartialEq, Eq)]
enum Delivery {
    Args,
    Session(BTreeMap<String, String>),
    NotOffered,
}

#[derive(Debug, PartialEq, Eq)]
enum AppDelivery {
    Claude {
        reads_project_mcp: bool,
        disallow_native_shell: bool,
    },
    Codex,
    AcpHttp,
    NotOffered,
}

impl From<AppTools> for AppDelivery {
    fn from(tools: AppTools) -> Self {
        match tools {
            AppTools::ClaudeOptions {
                reads_project_mcp,
                disallow_native_shell,
            } => Self::Claude {
                reads_project_mcp,
                disallow_native_shell,
            },
            AppTools::CodexOverride => Self::Codex,
            AppTools::AcpHttp(_) => Self::AcpHttp,
            AppTools::NotOffered => Self::NotOffered,
        }
    }
}

#[test]
fn lists_each_agents_mcp_delivery() {
    use Delivery::{Args, NotOffered, Session};
    use SessionAgent::*;

    let sample = McpServer {
        name: "sample".into(),
        enabled: true,
        command: Some("sample-mcp".into()),
        args: Vec::new(),
        url: None,
        secrets: Vec::new(),
        tool_timeout_sec: None,
        plugin: None,
    };
    let (builtin_server, values) = builtin(&[], "nexus", "https://api.example.test", "fixture-token")
        .expect("the sample includes the built-in server");
    let servers = [sample, builtin_server];
    let mut antigravity_env = values[BUILTIN].clone();
    antigravity_env.insert("NEXUS_MCP_CLIENT".into(), "antigravity".into());

    // Agent, configured servers, launcher, app tools.
    let expected = [
        (
            Claude,
            Args,
            true,
            AppDelivery::Claude {
                reads_project_mcp: true,
                disallow_native_shell: true,
            },
        ),
        (Codex, Args, false, AppDelivery::Codex),
        (
            Nexus,
            NotOffered,
            false,
            AppDelivery::Claude {
                reads_project_mcp: false,
                disallow_native_shell: false,
            },
        ),
        (Antigravity, Session(antigravity_env), false, AppDelivery::AcpHttp),
        #[cfg(feature = "opencode")]
        (Opencode, Session(values[BUILTIN].clone()), false, AppDelivery::AcpHttp),
        #[cfg(feature = "grok")]
        (Grok, Session(values[BUILTIN].clone()), false, AppDelivery::AcpHttp),
    ];

    let actual = SessionAgent::ALL.map(|agent| {
        let harness = harness(agent);
        let delivery = match harness.mcp_servers(&servers, &values) {
            McpDelivery::Args { .. } => Args,
            McpDelivery::Session(mut servers) => Session(
                servers
                    .launchable
                    .remove(BUILTIN)
                    .expect("the session delivers the built-in server")
                    .env,
            ),
            McpDelivery::NotOffered => NotOffered,
        };
        (
            agent,
            delivery,
            harness.mcp_launcher("nexus", &servers, &values).is_some(),
            AppDelivery::from(harness.app_tools()),
        )
    });
    assert_eq!(actual.as_slice(), expected.as_slice());
}

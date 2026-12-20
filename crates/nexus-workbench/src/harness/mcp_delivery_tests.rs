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

/// Claude Code would ask the person before each docs search; the built-in server's reads are pre-allowed instead.
#[cfg(feature = "opencode")]
#[test]
fn claude_pre_allows_the_built_in_reads() {
    let (server, values) = builtin(&[], "nexus", "https://api.example.test", "fixture-token").expect("built-in server");
    let claude = harness(SessionAgent::Claude);
    let allowed = |args: &[String]| -> Vec<String> {
        args.iter()
            .find_map(|arg| arg.strip_prefix("--allowedTools="))
            .map(|list| list.split(',').map(String::from).collect())
            .unwrap_or_default()
    };
    let McpDelivery::Args { args, .. } = claude.mcp_servers(std::slice::from_ref(&server), &values) else {
        panic!("Claude Code takes its servers as arguments");
    };
    let launcher = claude
        .mcp_launcher("nexus", std::slice::from_ref(&server), &values)
        .expect("launcher");
    for args in [args, launcher.args] {
        let tools = allowed(&args);
        for docs in nexus_client::mcp_catalog::DOCS_TOOL_NAMES {
            assert!(tools.contains(&format!("mcp__nexus__{docs}")), "{tools:?}");
        }
        // Ask can spend model budget, so it still asks.
        assert!(!tools.contains(&format!("mcp__nexus__{}", nexus_client::mcp_catalog::ASK_TOOL_NAME)));
    }

    // Another server named nexus gets nothing pre-allowed.
    let other = McpServer {
        args: Vec::new(),
        ..server
    };
    let McpDelivery::Args { args, .. } = claude.mcp_servers(&[other], &values) else {
        panic!("Claude Code takes its servers as arguments");
    };
    assert!(allowed(&args).is_empty());
}

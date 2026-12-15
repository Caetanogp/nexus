//! The Nexus tools of a cloud machine's agents: the built-in `nexus` MCP server, served by this binary
//! (`nexus-host --mcp`, [`crate::mcp`]), as the desktop app and a person's own server give theirs.
//!
//! Every session is told to publish pages with the `nexus` server's `createPage` and `writePageVersion`
//! (`page-instructions.txt`). Every host hands its agents that server through [`crate::app_relay::AppTools`], with the
//! app's socket for the pull request tools, `request_secret` and the browser. A cloud machine's app comes through
//! Gateway's relay, and its tool calls fail at once while no app is connected. This module is the fallback for a cloud
//! machine whose app socket could not open: its agents get the Gateway tools alone, signed in as the machine (its own
//! token, which the agent already holds on the Gateway route, and which `NEXUS_MACHINE_TOKEN_SCOPE` holds to its
//! machine), and nothing that would need a device. OpenCode starts this same server through ACP with a one-time launch
//! credential.
//!
//! For agents that read the machine's `mcp.json`, a server named `nexus` there wins. Inside
//! a native session the server also gets the session's fence, so its connector writes are the lease's: Codex passes a
//! stdio server only the variables it names.
//!
//! The server also has the shared memory tools on the read-only copy of the person's notes that the app sends with a
//! new session (`host_memory`, [`CloudHost::memory_copy`]). `recall` reads the copy at each call, since the app may
//! reach the machine after the agent starts. With the app's socket, `remember`, `edit` and `forget` go to the person's
//! app (`crate::app_relay`); in this fallback, with no socket, they say that this session can't save notes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use nexus_workbench::app_socket::Launchables;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::mcp_servers::{self, McpServer, SessionMcp};

/// What a cloud machine's host gives its agents' built-in server.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudHost {
    /// This binary, which serves the server (`--mcp`).
    pub program: PathBuf,
    /// The read-only copy of the person's notes (`crate::files::Paths::memory_copy`).
    pub memory_copy: PathBuf,
}

#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) host: CloudHost,
    pub(crate) launcher: Option<Arc<crate::app_relay::AppRelay>>,
}

/// What an agent on a cloud machine starts with for the built-in server: arguments to put before its own, variables to
/// add to its environment, and the server's name for the session's attribution.
#[derive(Debug, Default, PartialEq)]
pub struct CloudTools {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub names: Vec<String>,
    pub session: SessionMcp,
}

/// The built-in server for `agent` in session `thread` on the cloud machine `host`, signed in to `gateway` with
/// `token`. `taken` are the server names the machine's `mcp.json` already gives the agent; `fence` is the native
/// session's fence (empty outside one). OpenCode receives the built-in server through its session launcher.
#[expect(clippy::too_many_arguments, reason = "each argument is a launch input")]
pub fn launch(
    agent: SessionAgent,
    host: &CloudHost,
    host_dir: &Path,
    thread: &str,
    gateway: &str,
    token: &str,
    taken: &[String],
    fence: &[(String, String)],
    grant: impl FnOnce(Launchables) -> Option<(String, String)>,
) -> CloudTools {
    if agent != SessionAgent::Opencode && mcp_servers::in_session(agent) {
        return CloudTools {
            session: SessionMcp {
                cloud_without_tools: true,
                ..SessionMcp::default()
            },
            ..CloudTools::default()
        };
    }
    // OpenCode receives its servers over ACP and does not read the machine's mcp.json.
    let taken = if agent == SessionAgent::Opencode { &[] } else { taken };
    let named = taken
        .iter()
        .map(|name| McpServer {
            name: name.clone(),
            enabled: true,
            command: None,
            args: Vec::new(),
            url: None,
            secrets: Vec::new(),
            tool_timeout_sec: None,
            plugin: None,
        })
        .collect::<Vec<_>>();
    let Some((mut server, mut values)) = mcp_servers::builtin(&named, &host.program.to_string_lossy(), gateway, token)
    else {
        return CloudTools::default();
    };
    crate::mcp::with_redaction(&mut server, &mut values, host_dir);
    mcp_servers::with_fence(&mut server, &mut values, fence);
    mcp_servers::with_memory_copy(&mut server, &mut values, agent, thread, &host.memory_copy);
    let servers = std::slice::from_ref(&server);
    if let Some(session) = mcp_servers::session(agent, servers, &values) {
        let session = match grant(session.launchable.clone()) {
            Some((address, credential)) => {
                mcp_servers::session_entries(&host.program.to_string_lossy(), &address, &credential, &session)
                    .with_app_servers(mcp_servers::AppServers {
                        nexus: true,
                        ..mcp_servers::AppServers::default()
                    })
            }
            None => SessionMcp::unstarted(&session),
        };
        return CloudTools {
            names: session.names(),
            session,
            ..CloudTools::default()
        };
    }
    let (args, env) = mcp_servers::launch(agent, servers, &values);
    if args.is_empty() {
        return CloudTools::default();
    }
    CloudTools {
        args,
        env,
        names: vec![server.name],
        session: SessionMcp::default(),
    }
}

#[cfg(test)]
#[path = "cloud_tools_tests.rs"]
mod tests;

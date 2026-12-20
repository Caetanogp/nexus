//! The app's tools for the agents of a person's own server or a cloud machine, as the app answers its background
//! service's (`code_run.rs`, `ServiceSink`). The machine's host passes each granted call over the app's connection
//! (`host:app_call`, `nexus_desktop_mcp::service_relay`): SSH for a server, Gateway's relay for a cloud machine. This
//! build answers it with `host_app_reply`:
//!
//! - `request_secret`: the card opens in the session's window, as for a session here. The value goes back in the answer
//!   (`secret_request::answer_remote`), and the server's host writes the file the agent reads.
//! - The pull request tools: the same watch as a session here (`pr_watch.rs`).
//! - `nexus_browser`: the session's browser in this build, while the person is signed in to the run's organization.
//! - A cloud session's `remember`, `edit` and `forget`: the person's notes here (`cloud_memory.rs`).
//!
//! The machine also gets Settings' MCP servers with their values from the keychain (`host_mcp_servers`), when it
//! connects and after each save. A cloud machine's go through Gateway's relay, which lets only the machine's owner in.
//! Several apps connected to one machine: the first answer wins, as on the background service.
//!
//! A window command (`do_app_action`) of a server's or a cloud machine's agent runs in this build's window for the
//! sessions and projects it knows on that machine, and is refused for any other (`window_ids.rs`).

#[path = "window_ids.rs"]
mod window_ids;

use nexus_task::SpawnBoxed;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use nexus_desktop_mcp::service_relay::{Pushed, reply};
use nexus_remote::machine::Remote;
use nexus_workbench::event::ThreadSummary;
use serde_json::Value;

use super::Machines;

/// What this build answers a server's tool calls with, set by the session runner once it runs (`code_run.rs`).
#[derive(Clone)]
pub struct ServerTools {
    /// The open `request_secret` cards: the same as this computer's sessions', so the window shows them alike.
    pub secrets: crate::secret_request::GpuiSecrets,
    pub runtime: tokio::runtime::Handle,
    /// Hands a browser call to the windows.
    pub browser: crate::app_socket::BrowserPost,
    /// The store's folder, the browser calls' origin.
    pub data: PathBuf,
    /// The organization this build is signed in to (`<gateway>|<org>`): a call of another is refused.
    pub scope: Arc<dyn Fn() -> String + Send + Sync>,
}

/// What the server tools keep: the runner's handles, the runs that ended, and Settings' servers as last handed.
#[derive(Default)]
pub(super) struct Held {
    tools: Option<ServerTools>,
    ended: HashSet<String>,
    mcp: Option<Value>,
}

impl Held {
    /// The runner's handles, once it set them.
    pub(super) fn tools(&self) -> Option<ServerTools> {
        self.tools.clone()
    }

    /// The store's folder, once the session runner set the tools: where this computer's projects are read.
    pub(super) fn data(&self) -> Option<PathBuf> {
        self.tools.as_ref().map(|tools| tools.data.clone())
    }
}

/// Whether a server's browser call still holds: this build is signed in to the run's organization, and the run goes
/// on. The run's person is the server's own sign-in, never this build's, so it is not compared.
pub(super) fn call_holds(grant_scope: &str, run: &str, scope: &str, ended: &HashSet<String>) -> bool {
    grant_scope == scope && !ended.contains(run)
}

impl Machines {
    /// The session runner's handles for the servers' tool calls: from now on they are answered.
    pub fn set_server_tools(&self, tools: ServerTools) {
        if let Ok(mut held) = self.server_tools.lock() {
            held.tools = Some(tools);
        }
    }

    /// Whether a server said its run `run` ended.
    #[cfg(test)]
    pub(crate) fn server_run_ended(&self, run: &str) -> bool {
        self.server_tools.lock().is_ok_and(|held| held.ended.contains(run))
    }

    /// Every server's and cloud machine's sessions, as last read: `request_secret` finds its session's title here.
    pub fn server_threads(&self) -> Vec<ThreadSummary> {
        self.state
            .lock()
            .map(|state| {
                state
                    .servers
                    .iter()
                    .flat_map(|server| server.threads.values().cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What this build knows of machine `machine` for its agents' window commands: the sessions and projects read of
    /// it, and a cloud session's Gateway id. None: no such machine.
    fn window_ids(&self, machine: &str) -> Option<window_ids::MachineIds> {
        let state = self.state.lock().ok()?;
        let server = state.servers.iter().find(|server| server.setting.id == machine)?;
        let mut ids = window_ids::MachineIds {
            sessions: server.threads.keys().cloned().collect(),
            projects: server.projects.iter().map(|project| project.id.clone()).collect(),
            ..Default::default()
        };
        if let Some(cloud) = &server.setting.cloud
            && let Some(thread) = &cloud.thread_id
        {
            ids.sessions.insert(thread.clone());
            if let Some(session) = &cloud.session_id {
                ids.aliases.insert(session.clone(), thread.clone());
            }
        }
        Some(ids)
    }

    /// Session `thread` as machine `machine` (a server or a cloud machine) last said: a browser call of its agent
    /// opens that session's browser.
    pub fn server_session(&self, machine: &str, thread: &str) -> Option<ThreadSummary> {
        let state = self.state.lock().ok()?;
        let server = state.servers.iter().find(|server| server.setting.id == machine)?;
        server.threads.get(thread).cloned()
    }

    /// A server reached over SSH that never connects, holding session `summary`: a window test's server session. Its
    /// failed connect tells no one, so no window wakes off the test's thread.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_server_session(&self, machine: &str, summary: ThreadSummary) {
        struct Offline;
        impl nexus_remote::machine::Link for Offline {
            fn open(&self) -> futures::future::BoxFuture<'_, Result<nexus_remote::machine::Opened, String>> {
                Box::pin(async { Err("offline fixture".to_string()) })
            }
            fn update(&self) -> futures::future::BoxFuture<'_, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
        }
        impl nexus_remote::machine::Sink for Offline {
            fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

            fn push(&self, _: &nexus_remote::client::Pushed) {}
            fn status(&self, _: &nexus_remote::machine::Status) {}
        }
        let setting = nexus_desktop_core::settings::MachineSetting {
            id: machine.into(),
            name: machine.into(),
            kind: "ssh".into(),
            ssh: "fixture@invalid".into(),
            cloud: None,
        };
        let reach = {
            let _inside = self.runtime.enter();
            super::Reach::Ssh(Remote::start_manual(Arc::new(Offline), Arc::new(Offline), self.backoff))
        };
        let mut threads = std::collections::HashMap::new();
        threads.insert(summary.id.clone(), summary);
        if let Ok(mut state) = self.state.lock() {
            state.servers.push(super::Server {
                setting,
                reach,
                read: true,
                projects: Vec::new(),
                threads,
                followed: Default::default(),
                since_read: None,
            });
        }
    }

    /// Machine `machine`'s push for the app's tools: a server's or a cloud machine's. True when it was one.
    pub(super) fn app_tool(&self, machine: &str, push: &nexus_remote::client::Pushed) -> bool {
        let Some(pushed) = nexus_desktop_mcp::service_relay::read(&push.event, &push.payload) else {
            return false;
        };
        if self.caller(machine).is_err() {
            return true;
        }
        match pushed {
            Pushed::Call(call) => {
                let Some(tools) = self.server_tools.lock().ok().and_then(|held| held.tools.clone()) else {
                    return true;
                };
                let (me, machine) = (self.me.clone(), machine.to_string());
                std::thread::spawn(move || {
                    let args = reply(&call, &(tools.scope)(), |grant, input| {
                        answer(&tools, &me, &machine, grant, input)
                    });
                    send_reply(&me, &tools, &machine, args, "tool call");
                });
            }
            // A window runs it for the machine's sessions and projects this build knows (`window_ids.rs`).
            Pushed::Window(relayed) => {
                let Some(tools) = self.server_tools.lock().ok().and_then(|held| held.tools.clone()) else {
                    return true;
                };
                let (me, machine) = (self.me.clone(), machine.to_string());
                std::thread::spawn(move || {
                    let answer = run_window(&me, &machine, &relayed, &(tools.scope)());
                    send_reply(&me, &tools, &machine, relayed.reply(&answer), "window command");
                });
            }
            Pushed::RunEnded(run) => {
                if let Ok(mut held) = self.server_tools.lock() {
                    if let Some(tools) = &held.tools {
                        tools.secrets.end_run(&run);
                    }
                    held.ended.insert(run);
                }
                crate::services::browser_calls::prune_invalid();
            }
        }
        true
    }

    /// Settings' MCP servers with their values, as `crate::mcp::for_service` makes them: every server and every cloud
    /// machine with a relay gets them now, and each that connects later. A cloud machine's go through Gateway's relay,
    /// over TLS, to the person's own machine.
    pub fn hand_mcp_servers(&self, handed: Value) {
        if let Ok(mut held) = self.server_tools.lock() {
            held.mcp = Some(handed.clone());
        }
        for (machine, remote) in self.remotes() {
            self.send_mcp_servers(&machine, remote, handed.clone());
        }
    }

    /// Machine `machine` connected: it gets Settings' MCP servers as last handed.
    pub(super) fn hand_mcp_servers_to(&self, machine: &str) {
        let handed = self.server_tools.lock().ok().and_then(|held| held.mcp.clone());
        if let (Some(handed), Ok(remote)) = (handed, self.remote(machine)) {
            self.send_mcp_servers(machine, remote, handed);
        }
    }

    fn send_mcp_servers(&self, machine: &str, remote: Remote, handed: Value) {
        let machine = machine.to_string();
        self.runtime.spawn_boxed(async move {
            // An older host takes none: its agents go on without them, as before.
            if let Err(error) = remote.call(nexus_desktop_mcp::mcp::SERVICE_CALL, handed).await {
                eprintln!("nexus-desktop-gpui: {machine} took no MCP servers: {error}");
            }
        });
    }

    /// Each server's relay, and each cloud machine's once it has one. A sleeping cloud machine is not woken.
    fn remotes(&self) -> Vec<(String, Remote)> {
        let ids: Vec<String> = self
            .state
            .lock()
            .map(|state| state.servers.iter().map(|server| server.setting.id.clone()).collect())
            .unwrap_or_default();
        ids.into_iter()
            .filter_map(|id| Some((id.clone(), self.remote(&id).ok()?)))
            .collect()
    }
}

/// One granted call of server `machine`'s agent, answered as the app's own socket answers it. A browser call names
/// the server in its origin: a window admits it for that server's session only. Runs on a thread of its own.
fn answer(
    tools: &ServerTools,
    me: &std::sync::Weak<Machines>,
    machine: &str,
    grant: &nexus_desktop_mcp::app_socket::Grant,
    input: &Value,
) -> Value {
    let message = &input["message"];
    match input["tools"].as_str() {
        Some(nexus_desktop_mcp::secret_request::TOOLS) => tools.runtime.block_on(
            nexus_desktop_mcp::secret_request::answer_remote(&tools.secrets, &grant.thread, &grant.run, message),
        ),
        Some(nexus_workbench::mcp_servers::MEMORY_TOOLS) => match me.upgrade() {
            Some(machines) => machines.memory_write(tools, machine, grant, message),
            None => nexus_workbench::app_socket::relayed(message, Err("the app is closing".into())),
        },
        Some(_) => crate::app_socket::call(grant, input, &tools.runtime, &tools.secrets),
        None => {
            let valid: Arc<dyn Fn() -> bool + Send + Sync> = {
                let (me, scope, grant) = (me.clone(), tools.scope.clone(), grant.clone());
                Arc::new(move || {
                    let Some(machines) = me.upgrade() else {
                        return false;
                    };
                    let Ok(held) = machines.server_tools.lock() else {
                        return false;
                    };
                    call_holds(&grant.scope, &grant.run, &scope(), &held.ended)
                })
            };
            crate::app_socket::browser(&tools.browser, &tools.data, Some(machine), grant, message, valid)
        }
    }
}

/// Machine `machine`'s window command, run in this build's window while it is signed in to the command's organization.
/// Runs on a thread of its own: the window may take its whole wait.
fn run_window(
    me: &std::sync::Weak<Machines>,
    machine: &str,
    relayed: &nexus_desktop_mcp::app_socket::WindowRelayed,
    scope: &str,
) -> Result<Value, nexus_workbench::linked::OrchError> {
    use nexus_workbench::linked::{OrchCode, OrchError};
    if relayed.scope != scope {
        return Err(OrchError::new(
            OrchCode::OrgMismatch,
            "The Nexus app is signed in to another organization than this machine's.",
        ));
    }
    let Some(ids) = me.upgrade().and_then(|machines| machines.window_ids(machine)) else {
        return Err(nexus_workbench::app_actions::window::unavailable());
    };
    let call = window_ids::to_app(&ids, relayed.call.clone())?;
    crate::code_run::app_hooks::run_window(call).map(|answer| window_ids::to_machine(&ids, answer))
}

/// Sends `args` (`host_app_reply`'s) back to machine `machine` on its connection: a server's SSH relay, or a cloud
/// machine's relay through Gateway. Runs on the answer's own thread.
fn send_reply(me: &std::sync::Weak<Machines>, tools: &ServerTools, machine: &str, args: Value, what: &str) {
    let remote = me
        .upgrade()
        .ok_or_else(|| "the app is closing".to_string())
        .and_then(|machines| machines.remote(machine));
    let answered = match remote {
        Ok(remote) => tools
            .runtime
            .block_on(remote.call(nexus_desktop_mcp::app_socket::REPLY_CALL, args))
            .map_err(String::from),
        Err(error) => Err(error),
    };
    if let Err(error) = answered {
        eprintln!("nexus-desktop-gpui: could not answer {machine}'s {what}: {error}");
    }
}

/// Keeps the [`Held`] type private to the module while `Machines` holds it.
pub(super) type ServerToolsCell = Mutex<Held>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_call_holds_in_its_organization_while_its_run_goes_on() {
        let mut ended = HashSet::new();
        assert!(call_holds("gw|acme", "ns_1", "gw|acme", &ended));
        assert!(!call_holds("gw|acme", "ns_1", "gw|other", &ended));
        ended.insert("ns_1".to_string());
        assert!(!call_holds("gw|acme", "ns_1", "gw|acme", &ended));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_machines_window_ids_are_the_sessions_read_of_it_only() {
        let machines =
            crate::machines::tests::machines(&crate::machines::tests::Fake::new(nexus_workbench::api::PROTOCOL));
        let summary: ThreadSummary = serde_json::from_value(serde_json::json!({
            "id": "t_1", "projectId": "p_1", "title": "Fix", "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false
        }))
        .expect("a summary");
        machines.fixture_server_session("m1", summary);
        let ids = machines.window_ids("m1").expect("the machine");
        assert!(ids.sessions.contains("t_1"));
        assert!(ids.aliases.is_empty());
        assert!(machines.window_ids("m2").is_none(), "no such machine");
    }
}

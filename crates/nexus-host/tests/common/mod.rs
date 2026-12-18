//! What the host's tests share: a host in this process on a socket in a fresh folder, with the stand-ins
//! `claude` and `codex` (nexus-workbench's src/bin/fake-claude.rs and fake-codex.rs).
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use nexus_host::agent_files::AgentFiles;
use nexus_host::server::{HostInfo, Hub, PROTOCOL, Server};
use nexus_workbench::api::{AgentInfo, Api, Machine};
use nexus_workbench::event::{SessionAgent, Usage};
use nexus_workbench::process::Spawn;
use nexus_workbench::store::Store;
use nexus_workbench::{Config, Emit, Host, Launch, LaunchRequest, ProcessEnd, Workbench};
use tokio::sync::watch;

/// The stand-in agents, their events pushed to the hub as the real host's are.
pub struct TestHost {
    hub: Hub,
    memory: PathBuf,
    /// The host's folder: its `agent.env` and `mcp.json` reach the stand-in as they reach the real agents.
    files: AgentFiles,
    record_inputs: bool,
}

impl Host for TestHost {
    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
        let (program, dir) = match request.agent {
            SessionAgent::Codex => (env!("CARGO_BIN_EXE_fake-codex"), "FAKE_CODEX_DIR"),
            _ => (env!("CARGO_BIN_EXE_fake-claude"), "FAKE_CLAUDE_DIR"),
        };
        let mut env: HashMap<String, String> = [
            (dir.to_string(), self.memory.to_string_lossy().to_string()),
            // Background work that ends while the client is away.
            ("FAKE_CLAUDE_BACKGROUND_MS".to_string(), "300".to_string()),
        ]
        .into_iter()
        .collect();
        if self.record_inputs {
            let record = self.memory.join(format!("{}-input.txt", request.agent.as_str()));
            env.insert("FAKE_AGENT_INPUT_RECORD".into(), record.to_string_lossy().into());
        }
        let mut args = request.args.clone();
        self.files.apply(
            request.agent,
            request.via,
            request.account_dir.is_none(),
            &mut args,
            &mut env,
        );
        let refusal = self.files.launch_refusal(request.agent, request.via);
        Box::pin(async move {
            if let Some(refused) = refusal {
                return Err(refused);
            }
            Ok(Launch {
                session_mcp: Default::default(),
                attribution: None,
                spawn: Spawn {
                    program: PathBuf::from(program),
                    args,
                    env,
                    cwd: request.cwd,
                },
                nexus_session: Some("ns_1".into()),
                subscription_usage: None,
                local_run: None,
                local_provider: None,
                model: None,
            })
        })
    }

    fn ended(&self, _nexus_session: String, _end: ProcessEnd) -> BoxFuture<'static, bool> {
        Box::pin(async { true })
    }

    fn price(&self, _model: &str, _usage: &Usage) -> Option<f64> {
        None
    }

    /// A catalog with nothing to pay: a linked session's spend can be counted, and never trips its cap.
    fn top_price(&self, _usage: &Usage) -> Option<f64> {
        Some(0.0)
    }

    fn emit(&self, emit: Emit) {
        self.hub.publish(&emit);
    }
}

pub struct TestMachine {
    home: PathBuf,
    cloud: Option<AgentFiles>,
}

impl Machine for TestMachine {
    fn tool_path(&self) -> String {
        std::env::var("PATH").unwrap_or_default()
    }

    fn home(&self) -> Result<PathBuf, String> {
        Ok(self.home.clone())
    }

    fn agent(&self, agent: SessionAgent) -> AgentInfo {
        AgentInfo {
            agent,
            path: self.cloud.as_ref().map(|_| format!("/fixture/{}", agent.as_str())),
            version: None,
            models: None,
            problem: None,
        }
    }

    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        let allowed = self.cloud.is_some();
        Box::pin(async move { allowed })
    }

    fn switch_refusal(&self, target: &nexus_workbench::agent_switch::AgentSwitch) -> Option<String> {
        // No home: no agent has signed in on this fixture machine itself.
        self.cloud.as_ref()?.switch_refusal(target, &Default::default())
    }
}

pub const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub struct Running {
    pub root: PathBuf,
    pub socket: PathBuf,
    pub repo: PathBuf,
    pub api: Api,
    pub stop: watch::Sender<bool>,
    /// The same server the socket serves, for a connection a test opens itself.
    pub server: Arc<Server>,
    pub hub: Hub,
}

pub fn root(name: &str) -> PathBuf {
    // Short: a Unix socket's path has a length limit.
    let root = std::env::temp_dir().join(format!("nh-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::create_dir_all(&root);
    root
}

/// A host on a socket in a fresh folder, in this process.
pub fn start(name: &str) -> Running {
    start_with(name, false)
}

/// [`start`], with its sessions' shared terminal on (`terminal`), as a person's own server has it.
pub fn start_with(name: &str, terminal: bool) -> Running {
    start_configured(name, terminal, false)
}

/// A host with both coding agents installed and personal plans allowed. Cloud launch rules apply when the root has
/// `cloud.json`.
pub fn start_switch(name: &str) -> Running {
    start_configured(name, false, true)
}

fn start_configured(name: &str, terminal: bool, cloud: bool) -> Running {
    let root = root(name);
    let repo = root.join("repo");
    let memory = root.join("memory");
    let _ = std::fs::create_dir_all(&repo);
    let _ = std::fs::create_dir_all(&memory);
    let hub = Hub::new();
    let host = Arc::new(TestHost {
        hub: hub.clone(),
        memory,
        files: AgentFiles::new(root.clone()),
        record_inputs: cloud,
    });
    let store = Store::open(&root.join("workbench.sqlite3")).unwrap_or_else(|e| panic!("{e}"));
    let config = Config {
        scope: "gw|org".into(),
        // Linked sessions' worktrees (tests/orchestra.rs).
        worktrees: Some(root.join("worktrees")),
        accounts: cloud.then(|| root.join("accounts")),
        shell: nexus_workbench::process::Shell::sh(),
        terminal,
        ..Config::default()
    };
    let workbench = Workbench::new(store, host, config).unwrap_or_else(|e| panic!("{e}"));
    let api = Api::new(
        workbench,
        Arc::new(TestMachine {
            home: root.join("home"),
            cloud: cloud.then(|| AgentFiles::new(root.clone())),
        }),
    );
    let shells = nexus_workbench::shell_pty::Shells::new(
        nexus_workbench::process::Shell::sh(),
        Arc::new(String::new),
        nexus_workbench::shell_pty::Limits::default(),
    );
    // As the host does: a job in the person's shells holds the machine.
    shells.claim_in(api.workbench());
    let server = Arc::new(Server {
        api: api.clone(),
        hub: hub.clone(),
        token: TOKEN.into(),
        info: HostInfo {
            version: "9.9.9".into(),
            protocol: PROTOCOL,
            machine: "box".into(),
            org: Some("org".into()),
            features: api
                .workbench()
                .features()
                .into_iter()
                .chain([nexus_workbench::shell_pty::FEATURE.to_string()])
                .collect(),
        },
        shells: Some(shells),
        local: None,
        provision: Some(nexus_host::provision::Places::with_vars(
            root.clone(),
            root.join("home"),
            |_| None,
        )),
        runners: None,
        tools_host: None,
    });
    let socket = root.join("host.sock");
    let (stop, stopped) = watch::channel(false);
    // Windows has no host socket: its tests reach the server through `serve_socket` only.
    #[cfg(unix)]
    {
        let listener = tokio::net::UnixListener::bind(&socket).unwrap_or_else(|e| panic!("{e}"));
        tokio::spawn(nexus_host::server::serve_unix(listener, server.clone(), stopped));
    }
    #[cfg(not(unix))]
    drop(stopped);
    Running {
        root,
        socket,
        repo,
        api,
        stop,
        server,
        hub,
    }
}

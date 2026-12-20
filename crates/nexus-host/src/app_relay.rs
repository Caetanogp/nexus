//! The built-in Nexus server for the agents of the desktop app's own service ([`crate::local`]), as the app gives it
//! to the agents it starts itself: the app's binary with `--mcp`, signed in as the app, and the app's socket for its
//! pull request tools and `request_secret` (`nexus_workbench::app_socket`).
//!
//! The service's agents outlive the app, and the app may come back as another process on another port. So the
//! service binds the socket and hands out the credentials, one per agent run, ended with the run. It passes each
//! granted call to the app over the app's connection ([`CALL_EVENT`]). The app answers it as a call on its own socket
//! (`nexus_workbench::app_socket::REPLY_CALL`). With no app connected, the call answers at once that the app is not
//! open.
//!
//! A person's own server and a cloud machine relay their agents' calls the same way, over the app's SSH connection or
//! Gateway's relay. On a cloud machine, several of the person's apps may be connected: the first answer wins.
//!
//! A cloud session's `remember`, `edit` and `forget` go the same way (`MEMORY_TOOLS`): the app writes the person's
//! notes and sends a fresh copy first. With no app connected, a cloud machine keeps the change for the next connect
//! ([`crate::memory_queue`]).
//!
//! The agents also get the MCP servers from the app's Settings, with their keychain values, which the app hands the
//! service in its sign-in and again when Settings saves the list ([`AppTools::set_servers`]).
//!
//! They get the session's browser server too (`nexus_browser`), on the same socket with a credential of its own. Its
//! calls carry no `tools`; the app runs them on the session's browser tabs, with the rules of its own agents.
//!
//! A credential works only while the service is signed in to the same organization as the same person, as on the
//! app's own socket. When a run ends, the app hears it ([`RUN_ENDED_EVENT`]) and closes the run's card and files.
//!
//! The service's `do_app_action` hands an agent's window command to the app the same way ([`AppRelay::window`],
//! [`WINDOW_EVENT`]): with no app connected, no window takes it, and the agent hears `ui_unavailable`.

use nexus_task::SpawnBoxed;
use std::collections::HashMap;
use std::io::Write as _;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nexus_workbench::app_actions::{WindowCall, window};
use nexus_workbench::app_socket::{
    self, CALL_EVENT, Checked, Grant, Grants, Launchables, RUN_ENDED_EVENT, Relayed, WINDOW_EVENT, WindowRelayed,
    read_request, relayed,
};
use nexus_workbench::app_tools::SECRET_TTL;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::linked::OrchError;
use nexus_workbench::mcp_servers::{
    self, BROWSER, BROWSER_WAIT, Handed, MEMORY_TOOLS, MEMORY_WAIT, REPLY_WAIT, SECRET_TOOLS, SECRET_WAIT,
};
use nexus_workbench::secret_files;
use serde_json::{Value, json};

use crate::project_memory::service::{Handled, ProjectMemory};
use crate::server::Hub;

pub(crate) async fn launch_saved_provider(
    local: &nexus_workbench::provider::LocalProviders,
    request: &nexus_workbench::LaunchRequest,
    program: PathBuf,
    env: HashMap<String, String>,
    tools: Option<&AppTools>,
    files: &crate::agent_files::AgentFiles,
    check_owner: &(dyn Fn() -> Result<(), String> + Sync),
) -> Result<nexus_workbench::Launch, String> {
    let settings = nexus_desktop_core::provider_settings::read_for_launch().await?;
    let Handed { servers, values, .. } = tools.map(|tools| lock(&tools.servers).clone()).unwrap_or_default();
    let mut native = nexus_workbench::local_provider::NativeMcp::default();
    let mut request = request.clone();
    files.apply_local_mcp(request.agent, &mut request.args, &mut native)?;
    nexus_workbench::local_provider::prepare(
        &request,
        program,
        env,
        nexus_workbench::local_provider::Source {
            settings: &settings,
            local,
            check_owner,
        },
        nexus_workbench::local_provider::Mcp {
            program: tools.map(|tools| tools.program.as_path()),
            servers: &servers,
            values: &values,
            native,
        },
        |run, launchable| tools?.relay.as_ref()?.grant_local_launch(run, launchable),
    )
    .await
}

/// What the service is signed in to now: its scope (`<gateway>|<org>`) and the sign-in's identity.
pub type Current = Arc<dyn Fn() -> (String, String) + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) enum FileLocation {
    Desktop(PathBuf),
    Server(PathBuf),
}

/// The app's socket, served by the service, and the calls waiting for the app's answer.
pub struct AppRelay {
    address: SocketAddr,
    grants: Mutex<Grants>,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    next: AtomicU64,
    stop: Arc<AtomicBool>,
    hub: Hub,
    current: Current,
    /// On a cloud machine: the machine's own browser, which answers the browser's calls here ([`AppRelay::browse_here`]).
    browser: std::sync::OnceLock<Arc<crate::cloud_browser::Browsers>>,
    /// On a cloud machine: the note changes made while no app is connected ([`AppRelay::keep_memory`]).
    memory: std::sync::OnceLock<Arc<crate::memory_queue::MemoryQueue>>,
    /// On a cloud machine made for a project: its shared memory at Gateway ([`AppRelay::keep_project_memory`]).
    project_memory: std::sync::OnceLock<(Arc<ProjectMemory>, tokio::runtime::Handle)>,
    /// The store owner creates and expires files, even while no window is connected.
    secret_files: std::sync::OnceLock<(FileLocation, tokio::runtime::Handle)>,
    written: Arc<secret_files::Grants>,
}

fn secret_error(message: &Value, text: &str) -> Value {
    json!({"jsonrpc":"2.0","id":message["id"],"result":{"content":[{"type":"text","text":text}],"isError":true}})
}

impl AppRelay {
    /// Binds a port on 127.0.0.1 and answers on threads of its own, until [`AppRelay::close`].
    pub fn bind(hub: Hub, current: Current) -> Result<Arc<AppRelay>, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let relay = Arc::new(AppRelay {
            address,
            grants: Mutex::default(),
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            stop: stop.clone(),
            hub,
            current,
            secret_files: std::sync::OnceLock::new(),
            browser: std::sync::OnceLock::new(),
            memory: std::sync::OnceLock::new(),
            project_memory: std::sync::OnceLock::new(),
            written: Arc::default(),
        });
        let weak: Weak<AppRelay> = Arc::downgrade(&relay);
        std::thread::Builder::new()
            .name("nexus-host-app-socket".into())
            .spawn(move || {
                app_socket::serve(listener, stop, move |stream| {
                    if let Some(relay) = weak.upgrade() {
                        let _ = relay.answer(stream);
                    }
                });
            })
            .map_err(|error| error.to_string())?;
        Ok(relay)
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// A new credential for the run `run` of the session `thread`, in `scope`, signed in as `sign_in`.
    pub fn grant(&self, thread: &str, scope: &str, run: &str, sign_in: &str) -> String {
        lock(&self.grants).add(Grant {
            thread: thread.into(),
            scope: scope.into(),
            run: run.into(),
            sign_in: sign_in.into(),
        })
    }

    /// A new launch credential for the run `run`, which starts only `servers` (`nexus_desktop_mcp::launch`).
    pub fn grant_launch(&self, thread: &str, scope: &str, run: &str, sign_in: &str, servers: Launchables) -> String {
        let grant = Grant {
            thread: thread.into(),
            scope: scope.into(),
            run: run.into(),
            sign_in: sign_in.into(),
        };
        lock(&self.grants).add_launch(grant, servers)
    }

    fn grant_local_launch(&self, run: &str, servers: Launchables) -> Option<(String, String)> {
        let mut grants = lock(&self.grants);
        if self.stop.load(Ordering::SeqCst) {
            return None;
        }
        let token = grants.add_local_launch(run, servers);
        Some((self.address.to_string(), token))
    }

    pub(crate) fn end_local_run(&self, run: &str) {
        lock(&self.grants).end_run(run);
    }

    /// Initialize once after acquiring the session store.
    pub(crate) fn write_secrets_in(&self, base: FileLocation) {
        self.secret_files.get_or_init(|| {
            if let FileLocation::Server(path) = &base {
                let _ = std::fs::remove_dir_all(path);
            }
            (base, tokio::runtime::Handle::current())
        });
    }

    /// On a cloud machine: the agents' browser calls run on `browsers`, the machine's own, not in the app.
    pub fn browse_here(&self, browsers: Arc<crate::cloud_browser::Browsers>) {
        let _ = self.browser.set(browsers);
    }

    /// The machine's own browser, when it has one ([`AppRelay::browse_here`]).
    pub fn browsers(&self) -> Option<&Arc<crate::cloud_browser::Browsers>> {
        self.browser.get()
    }

    /// On a cloud machine: the note changes made while no app is connected wait in `queue`.
    pub fn keep_memory(&self, queue: Arc<crate::memory_queue::MemoryQueue>) {
        let _ = self.memory.set(queue);
    }

    /// On a cloud machine made for a project: its agents' memory calls go to the project's memory at Gateway first,
    /// on `runtime`. Today's path answers only when Gateway says the project has none ([`ProjectMemory::call`]).
    pub(crate) fn keep_project_memory(&self, memory: Arc<ProjectMemory>, runtime: tokio::runtime::Handle) {
        let _ = self.project_memory.set((memory, runtime));
    }

    /// The organization the host is signed in to now (`<gateway>|<org>`).
    pub(crate) fn scope(&self) -> String {
        (self.current)().0
    }

    /// The note changes that wait for the app, on a cloud machine ([`AppRelay::keep_memory`]).
    pub fn memory_queue(&self) -> Option<Arc<crate::memory_queue::MemoryQueue>> {
        self.memory.get().cloned()
    }

    /// The run `run` ended: its credentials go, and the app hears it.
    pub fn end_run(&self, run: &str) {
        let ended = lock(&self.grants).end_run(run);
        if self.written.end_run(run) {
            self.hub.push(secret_files::CHANGED, &Value::Null);
        }
        if ended {
            self.hub.push(RUN_ENDED_EVENT, &json!({ "run": run }));
        }
    }

    /// The app's answer to a call ([`REPLY_CALL`]'s arguments). A late answer, after the call gave up, is dropped.
    pub fn answered(&self, args: &Value) -> Result<(), String> {
        let id = args.get("id").and_then(Value::as_u64).ok_or("Say which call.")?;
        if let Some(waiter) = lock(&self.waiting).remove(&id) {
            let _ = waiter.send(args.get("reply").cloned().unwrap_or(Value::Null));
        }
        Ok(())
    }

    /// Stops listening; every credential goes.
    pub fn close(&self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        lock(&self.grants).clear();
        self.written.clear();
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.address);
    }

    /// One connection: its request, checked against the credentials, and the app's answer.
    fn answer(&self, mut stream: TcpStream) -> Result<(), String> {
        let input = read_request(&stream)?;
        let (scope, sign_in) = (self.current)();
        // A launch credential's call is answered here, from the run's servers: the service holds their values.
        let checked = lock(&self.grants).check(&input, &scope, &sign_in);
        let reply = match checked {
            Checked::Answered(reply) => reply,
            // A browser call (no `tools`) on a cloud machine runs on the machine's own browser.
            Checked::Call(grant) => match self.browser.get() {
                Some(browsers) if input["tools"].is_null() => browsers.answer(&grant.thread, &input["message"]),
                _ => self.ask(grant, &input),
            },
        };
        writeln!(stream, "{reply}").map_err(|error| error.to_string())
    }

    /// Passes a granted call to the app and waits for its answer, as long as the built-in server waits.
    fn ask(&self, grant: Grant, input: &Value) -> Value {
        let message = &input["message"];
        if input["tools"] == secret_files::OWNER_TOOLS {
            let files = self.secret_files.get().map(|_| self.written.as_ref());
            return secret_files::owner_reply(files, &grant, message, || {
                self.hub.push(secret_files::CHANGED, &Value::Null)
            });
        }
        let memory = input["tools"] == MEMORY_TOOLS;
        // A project's shared memory answers first: this runs on the socket's own thread, never the runtime's.
        if memory && let Some((project, runtime)) = self.project_memory.get() {
            let (tool, arguments) = (
                message["params"]["name"].as_str().unwrap_or_default(),
                &message["params"]["arguments"],
            );
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |now| now.as_secs());
            // A first try's operationId was made for it by the session; any other is a retry (D94).
            let fresh = message["params"][nexus_workbench::memory::OPERATION_NEW] == true;
            if let Handled::Answer(answer) = runtime.block_on(project.call(&grant.thread, tool, arguments, now, fresh))
            {
                return json!({"jsonrpc": "2.0", "id": message["id"], "result": answer});
            }
        }
        // `recall` is the host's alone: it never goes to the app, whose store holds the person's own notes too. With no
        // copy here, an error with no result: the session reads what it has itself.
        if memory && message["params"]["name"] == "recall" {
            return match self.memory.get() {
                Some(queue) => queue.recall(&grant.thread, message),
                None => json!({"jsonrpc": "2.0", "id": message["id"],
                               "error": {"code": nexus_workbench::memory::NO_COPY_CODE, "message": "this host keeps no copy of the notes"}}),
            };
        }
        if memory
            && let Some(queue) = self.memory.get()
            && let Some(kept) = queue.answer(&grant.thread, message, self.hub.clients() > 0)
        {
            return kept;
        }
        let local_secret =
            input["tools"] == SECRET_TOOLS && matches!(self.secret_files.get(), Some((FileLocation::Desktop(_), _)));
        if !local_secret && self.hub.clients() == 0 {
            if memory {
                return nexus_workbench::memory::no_app(message);
            }
            return relayed(message, Err("no Nexus app is connected to this machine".into()));
        }
        let wait = if memory {
            MEMORY_WAIT
        } else if input["tools"] == SECRET_TOOLS {
            SECRET_WAIT + Duration::from_secs(20)
        } else if input["tools"].is_null() {
            // The browser's: the person may be asked to allow it.
            BROWSER_WAIT + Duration::from_secs(20)
        } else {
            REPLY_WAIT
        };

        let call = Relayed {
            id: self.next.fetch_add(1, Ordering::SeqCst),
            grant,
            input: json!({ "tools": input["tools"], "message": message }),
        };
        let (waiter, answer) = mpsc::channel();
        lock(&self.waiting).insert(call.id, waiter);
        if local_secret {
            if !self.hub.request_secret(&call.payload()) {
                lock(&self.waiting).remove(&call.id);
                return secret_error(
                    message,
                    "Open or update Nexus Desktop to match the running service, then request the secret again.",
                );
            }
        } else {
            self.hub.push(CALL_EVENT, &call.payload());
        }
        let reply = answer.recv_timeout(wait);
        lock(&self.waiting).remove(&call.id);
        match reply {
            Ok(reply) if reply.get(secret_files::VALUE_FIELD).is_some() => {
                // Serialize the final consent check and registration with run end.
                let grants = lock(&self.grants);
                let (scope, sign_in) = (self.current)();
                let token = input["token"].as_str().unwrap_or_default();
                if input["tools"] != SECRET_TOOLS
                    || grants.authorize(token, &scope, &sign_in).as_ref() != Some(&call.grant)
                {
                    return secret_error(message, "The secret request ended.");
                }
                self.deliver_for(&call.grant, reply)
            }
            Ok(reply) if local_secret && reply["result"]["isError"] == false => secret_error(
                message,
                "Desktop did not send the secret to the service. Update Desktop and try again.",
            ),
            Ok(reply) => reply,
            Err(_) => relayed(message, Err("it took too long".into())),
        }
    }

    /// Whether an app is connected now to take a window command.
    pub fn app_connected(&self) -> bool {
        self.hub.clients() > 0
    }

    /// Passes an agent's window command to the app ([`WINDOW_EVENT`]) and waits for the window's answer. The service's
    /// `do_app_action` asks it after its checks; nothing on the socket reaches it. With no app connected, or no answer
    /// in time, no window took it: `ui_unavailable`.
    pub fn window(&self, call: WindowCall, scope: &str) -> Result<Value, OrchError> {
        if self.hub.clients() == 0 {
            return Err(window::unavailable());
        }
        let relayed = WindowRelayed {
            id: self.next.fetch_add(1, Ordering::SeqCst),
            scope: scope.to_string(),
            call,
        };
        let (waiter, answer) = mpsc::channel();
        lock(&self.waiting).insert(relayed.id, waiter);
        self.hub.push(WINDOW_EVENT, &relayed.payload());
        // The app waits up to `WAIT` for its window; a little longer here, so its own answer wins.
        let reply = answer.recv_timeout(relayed.call.command.wait() + Duration::from_secs(5));
        lock(&self.waiting).remove(&relayed.id);
        reply.map_or_else(|_| Err(window::unavailable()), window::from_reply)
    }

    /// The app's answer as the agent gets it. A `request_secret` value the app handed back is written to a file here
    /// first, and the agent gets its path; it goes when the run ends or after `SECRET_TTL`. A host without a folder refuses delivery.
    #[cfg(test)]
    pub(crate) fn deliver(&self, thread: &str, run: &str, reply: Value) -> Value {
        let (scope, sign_in) = (self.current)();
        self.deliver_for(
            &Grant {
                thread: thread.into(),
                run: run.into(),
                scope,
                sign_in,
            },
            reply,
        )
    }

    /// On a machine wake, old tool credentials no longer identify a live owner.
    pub(crate) fn credentials_changed(&self) {
        let _credentials = lock(&self.grants);
        let (scope, identity) = (self.current)();
        self.written.retire_previous(&scope, &identity);
        self.hub.push(secret_files::CHANGED, &Value::Null);
    }

    pub(crate) fn active_secrets(
        &self,
        authority: &(String, String),
        call: &str,
        args: Value,
    ) -> Result<Value, String> {
        let (scope, identity) = (self.current)();
        if self.secret_files.get().is_none() || identity.is_empty() || scope != authority.0 || identity != authority.1 {
            return Err("Secret controls are unavailable.".into());
        }
        if call == secret_files::REVOKE {
            let request = serde_json::from_value(args).map_err(|_| "Choose which secrets to revoke.")?;
            let result = self.written.revoke(&scope, &identity, &request);
            self.hub.push(secret_files::CHANGED, &Value::Null);
            result?;
            return Ok(Value::Null);
        }
        Ok(json!(self.written.snapshot(&scope, &identity)))
    }

    fn deliver_for(&self, owner: &Grant, mut reply: Value) -> Value {
        if reply.get(secret_files::VALUE_FIELD).is_none() {
            return reply;
        }
        let Some((name, value)) = secret_files::take_value(&mut reply) else {
            return secret_error(&reply, "The secret answer is incomplete.");
        };
        let Some((base, runtime)) = self.secret_files.get() else {
            return secret_error(&reply, "This Nexus host keeps no secret files.");
        };
        let result = match base {
            FileLocation::Desktop(base) => self.written.issue(base, owner, &name, &value, false),
            FileLocation::Server(path) => self.written.issue(path, owner, &name, &value, true),
        };
        let issued = match result {
            Ok(issued) => issued,
            Err(error) => return secret_error(&reply, &error),
        };
        let hub = self.hub.clone();
        hub.push(secret_files::CHANGED, &Value::Null);
        let files = Arc::downgrade(&self.written);
        let expires = tokio::time::Instant::now() + SECRET_TTL;
        let expired = issued.path.clone();
        runtime.spawn_boxed(async move {
            tokio::time::sleep_until(expires).await;
            if let Some(files) = files.upgrade()
                && files.discard(&expired)
            {
                hub.push(secret_files::CHANGED, &Value::Null);
            }
        });
        secret_files::provided(&reply, &name, &issued)
    }
}

impl Drop for AppRelay {
    fn drop(&mut self) {
        self.close();
    }
}

/// The servers for the service's agents: the app's binary for the built-in server, the socket the service serves for
/// it, and the servers from the app's Settings, as the app last handed them ([`AppTools::set_servers`]).
pub struct AppTools {
    local_memory: bool,
    /// A cloud machine only: the read-only copy of the person's notes (`crate::files::Paths::memory_copy`).
    memory_copy: Option<PathBuf>,
    redaction_dir: Option<PathBuf>,
    pub program: PathBuf,
    pub relay: Option<Arc<AppRelay>>,
    servers: Mutex<Handed>,
    /// A server's or a cloud machine's saved copy of `servers` (`mcp-servers.json`); None on the app's service.
    saved_servers: Option<PathBuf>,
}

/// What a run starts with: arguments to put before the agent's own, variables for its environment, and the enabled
/// servers' names (the session's attribution).
#[derive(Default)]
pub struct Launched {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub names: Vec<String>,
    /// For an agent that takes its servers in its session: the launcher's entries ([`mcp_servers::session_entries`]).
    pub session: mcp_servers::SessionMcp,
}

impl AppTools {
    pub fn new(program: PathBuf, relay: Arc<AppRelay>) -> AppTools {
        Self::with_relay(program, Some(relay))
    }

    pub(crate) fn with_relay(program: PathBuf, relay: Option<Arc<AppRelay>>) -> AppTools {
        AppTools {
            local_memory: false,
            memory_copy: None,
            redaction_dir: None,
            program,
            relay,
            servers: Mutex::default(),
            saved_servers: None,
        }
    }

    pub(crate) fn with_local_memory(mut self, local_memory: bool) -> Self {
        self.local_memory = local_memory;
        self
    }

    /// On a cloud machine: the memory tools read the notes' copy at `root`, as `crate::cloud_tools` gives them.
    pub(crate) fn with_memory_copy(mut self, root: Option<PathBuf>) -> Self {
        self.memory_copy = root;
        self
    }

    pub(crate) fn with_redaction_dir(mut self, redaction_dir: Option<PathBuf>) -> Self {
        self.redaction_dir = redaction_dir;
        self
    }

    /// On a server or a cloud machine: Settings' servers are saved at `path` on each hand-over, and the ones saved
    /// there before are used until the app hands them again ([`crate::saved_mcp`]).
    pub(crate) fn with_saved_servers(mut self, path: Option<PathBuf>) -> Self {
        if let Some(saved) = path.as_deref().and_then(crate::saved_mcp::load) {
            *lock(&self.servers) = saved;
        }
        self.saved_servers = path;
        self
    }

    /// Settings' servers and their values, as the app hands them in its sign-in and when Settings saves the list. Runs
    /// started from now on get them; a running agent keeps its own until it starts again, as in the app.
    pub fn set_servers(&self, servers: Handed) {
        if let Some(path) = &self.saved_servers
            && let Err(error) = crate::saved_mcp::save(path, &servers)
        {
            eprintln!("nexus-host: {error}");
        }
        *lock(&self.servers) = servers;
    }

    pub(crate) fn opencode_allow_mcp_reads(&self) -> bool {
        lock(&self.servers).opencode_allow_mcp_reads
    }

    pub(crate) fn configure_local(&self, launch: &mut nexus_workbench::Launch, agent: SessionAgent) {
        let Handed { servers, values, .. } = lock(&self.servers).clone();
        mcp_servers::configure_local(
            launch,
            agent,
            Some(&self.program),
            &servers,
            &values,
            |run, launchable| self.relay.as_ref()?.grant_local_launch(run, launchable),
        );
    }

    /// Start the built-in server, the custom servers and the browser server.
    /// Each built-in gets its own socket credential. When Gateway supplies a tools key,
    /// the Nexus server uses it and asks the socket for its connector link.
    /// The project sets the session's shared memory mode.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one fact of the launch, as the gateway hands them over"
    )]
    pub fn launch(
        &self,
        agent: SessionAgent,
        thread: &str,
        scope: &str,
        run: &str,
        gateway: &str,
        token: &str,
        tools_key: Option<&str>,
        memory: nexus_agent_memory::Sharing,
        fence: &[(String, String)],
    ) -> Launched {
        let Some(relay) = self.relay.as_ref() else {
            let mut launched = Launched::default();
            if agent == SessionAgent::Codex {
                launched.session = mcp_servers::SessionMcp::without_codex_relay(&lock(&self.servers).servers);
            }
            return launched;
        };
        let in_session = mcp_servers::in_session(agent);
        if !in_session && !nexus_workbench::harness::harness(agent).app_tools().offered() {
            return Launched::default();
        }
        let Handed {
            mut servers,
            mut values,
            ..
        } = lock(&self.servers).clone();
        let program = self.program.to_string_lossy();
        let address = relay.address().to_string();
        let sign_in = nexus_workbench::session_choice::sign_in_identity(token);
        let mut app_servers = mcp_servers::AppServers::default();
        if let Some((mut server, mut own)) =
            mcp_servers::builtin(&servers, &program, gateway, tools_key.unwrap_or(token))
        {
            if let Some(directory) = &self.redaction_dir {
                crate::mcp::with_redaction(&mut server, &mut own, directory);
            }
            let credential = relay.grant(thread, scope, run, &sign_in);
            mcp_servers::with_app_tools(&mut server, &mut own, &address, &credential);
            if mcp_servers::launcher_strips_fence(agent) {
                mcp_servers::with_fence(&mut server, &mut own, fence);
            }
            if let Some(root) = &self.memory_copy {
                mcp_servers::with_memory_copy(&mut server, &mut own, agent, thread, root);
            } else if self.local_memory {
                mcp_servers::with_shared_memory(&mut server, &mut own, agent, thread, memory);
            }
            app_servers.nexus = true;
            servers.insert(0, server);
            values.extend(own);
        }
        if !mcp_servers::named(&servers, BROWSER) {
            let credential = relay.grant(thread, scope, run, &sign_in);
            if let Some((server, own)) = mcp_servers::browser(&servers, &program, &address, &credential) {
                app_servers.browser = true;
                servers.push(server);
                values.extend(own);
            }
        }
        // Claude Code starts each local server through the launcher, which keeps the token out of it (`mcp_launch`).
        let launched =
            mcp_servers::through_launcher_or_builtin(agent, &program, &servers, &values, app_servers, |launchable| {
                let token = relay.grant_launch(thread, scope, run, &sign_in, launchable);
                Some((address.clone(), token))
            });
        let left_out = launched
            .as_ref()
            .map(|launched| launched.left_out.clone())
            .unwrap_or_default();
        let (args, env) = match launched {
            Some(launched) => (launched.args, launched.env),
            None => mcp_servers::launch(agent, &servers, &values),
        };
        let session = match mcp_servers::session(agent, &servers, &values) {
            Some(session) if in_session => {
                let token = relay.grant_launch(thread, scope, run, &sign_in, session.launchable.clone());
                mcp_servers::session_entries(&program, &address, &token, &session).with_app_servers(app_servers)
            }
            // The servers that did not start, for the session's notice.
            _ => mcp_servers::SessionMcp {
                left_out: left_out.clone(),
                ..mcp_servers::SessionMcp::default()
            },
        };
        let names = servers
            .iter()
            .filter(|server| server.enabled && !left_out.contains(&server.name))
            .map(|server| server.name.clone())
            .collect();
        Launched {
            args,
            env,
            names,
            session,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod codex_runs;
    use nexus_workbench::app_socket::INVALID;
    use nexus_workbench::mcp_servers::{APP_ADDRESS_VAR, APP_TOKEN_VAR, PULL_REQUEST_TOOLS};

    #[tokio::test]
    async fn release_secret_reaches_the_authenticated_owner_without_desktop() {
        use nexus_workbench::mcp_bridge::relay_to_app;
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("thr", "gw|acme", "run", "me");
        let call = |token: &str, message: Value| relay_to_app(&relay.address(), token, &message);
        let probe = || call(&token, json!({"id":1, "method":secret_files::CAPABILITIES}));
        let release = |token: &str, arguments: Value| {
            call(
                token,
                json!({"id":2,"method":"tools/call",
            "params":{"name":"release_secret","arguments":arguments}}),
            )
        };
        assert_eq!(probe()["result"]["release"], false);
        assert_eq!(release(&token, json!({"all":true}))["result"]["isError"], true);
        let dir = tempfile::tempdir().expect("store");
        relay.write_secrets_in(FileLocation::Server(dir.path().join("files")));
        assert_eq!(probe()["result"]["release"], true);
        let issue = || {
            relay.deliver(
                "thr",
                "run",
                json!({"id":3,secret_files::VALUE_FIELD:{"name":"key","value":"fixture"}}),
            )
        };
        let rows = || relay.written.snapshot("gw|acme", "me");
        let answer = issue();
        assert_eq!(answer["result"]["isError"], false);
        assert!(!answer.to_string().contains("fixture"));
        let delivery = &answer["result"]["structuredContent"];
        let id = delivery["grant_id"].as_str().expect("grant ID");
        let path = std::path::Path::new(delivery["path"].as_str().expect("secret file path"));
        assert!(path.starts_with(dir.path().join("files")));
        assert_eq!(std::fs::read_to_string(path).expect("secret file"), "fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(relay.hub.clients(), 0);
        for (thread, run) in [("other", "run"), ("thr", "other")] {
            let other = relay.grant(thread, "gw|acme", run, "me");
            assert_eq!(release(&other, json!({"grant_id":id}))["result"]["isError"], false);
            assert!(path.is_file());
            assert_eq!(rows().len(), 1);
        }
        assert_eq!(release(&token, json!({"grant_id":id}))["result"]["isError"], false);
        assert!(!path.exists());
        assert!(rows().is_empty());
        issue();
        let mut events = relay.hub.subscribe();
        assert_eq!(release(&token, json!({"all":true}))["result"]["isError"], false);
        assert!(events.try_recv().expect("event").contains(secret_files::CHANGED));
    }

    fn signed_in(scope: &'static str, sign_in: &'static str) -> Current {
        Arc::new(move || (scope.to_string(), sign_in.to_string()))
    }

    /// A server's host writes the secret the app handed back, tells the agent only the file's path, and deletes it
    /// when the run ends.
    #[tokio::test]
    async fn a_servers_secret_is_written_here_and_goes_with_its_run() {
        let base = std::env::temp_dir().join(format!("nh-secrets-{}", std::process::id()));
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        relay.write_secrets_in(FileLocation::Server(base.clone()));
        let reply = json!({"jsonrpc": "2.0", "id": 9, "result": {"content": [{"type": "text", "text": ""}], "isError": false},
            secret_files::VALUE_FIELD: {"name": "API key", "value": "sk-123"}});
        let delivered = relay.deliver("thr_1", "run_1", reply);
        assert!(delivered.get(secret_files::VALUE_FIELD).is_none());
        assert_eq!(delivered["result"]["isError"], false);
        let text = delivered["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .to_string();
        assert!(!text.contains("sk-123"), "{text}");
        let owner = ("gw|acme".to_string(), "me".to_string());
        let snapshot = || {
            relay
                .active_secrets(&owner, secret_files::SNAPSHOT, Value::Null)
                .expect("snapshot")
        };
        let rows = snapshot();
        assert_eq!(rows[0]["name"], "API key");
        assert!(!rows.to_string().contains("sk-123"));
        assert!(!rows.to_string().contains(&base.display().to_string()));
        let other = ("gw|acme".to_string(), "other".to_string());
        assert!(
            relay
                .active_secrets(&other, secret_files::SNAPSHOT, Value::Null)
                .is_err()
        );
        assert!(
            relay
                .active_secrets(
                    &other,
                    secret_files::REVOKE,
                    json!({"thread":"thr_1","ids":[rows[0]["id"]]})
                )
                .is_err()
        );
        let path = std::fs::read_dir(secret_files::session_dir(&base, "thr_1"))
            .expect("session folder")
            .next()
            .expect("delivered file")
            .expect("directory entry")
            .path();
        assert!(text.contains(&path.display().to_string()), "{text}");
        assert_eq!(std::fs::read_to_string(&path).expect("file"), "sk-123");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        relay.end_run("run_1");
        assert_eq!(snapshot(), json!([]));
        assert!(!path.exists());
        secret_files::clear_files(&base);
    }

    #[test]
    fn malformed_secret_answers_return_only_an_error() {
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind relay");
        let reply = json!({"id":4, "result":{"isError":false}, secret_files::VALUE_FIELD:{"value":"fixture"}});
        let result = relay.deliver("session", "run", reply);
        assert_eq!(result["id"], 4);
        assert_eq!(result["result"]["isError"], true);
        assert!(!result.to_string().contains("fixture"));
    }

    #[tokio::test(start_paused = true)]
    async fn local_service_secret_files_require_a_relay_and_expire_without_a_window() {
        let tmp = tempfile::tempdir().expect("temp dir");
        let data = tmp.path();
        let mode = crate::Mode::Local(crate::local::Options {
            data: data.into(),
            socket: data.join("socket"),
            worktrees: None,
            reviews: None,
            idle_exit: Duration::from_secs(60),
            app_program: Some("desktop".into()),
        });
        let mut features = vec![];
        let custom = data.join("custom-store");
        let stale = secret_files::write(&custom, "session", "old").expect("stale file");
        let location = crate::secret_file_location(&mode, data, |selected| {
            assert_eq!(selected, data);
            Some(custom.clone())
        });
        crate::configure_secret_files(location, None, &mut features);
        assert!(!stale.exists());
        assert!(features.is_empty());
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind relay");
        let location = crate::secret_file_location(&mode, data, crate::local::desktop_secrets);
        crate::configure_secret_files(location, Some(&relay), &mut features);
        assert_eq!(features, [secret_files::SERVICE_FEATURE, secret_files::ACTIVE_FEATURE]);
        let reply = json!({"id":1,secret_files::VALUE_FIELD:{"name":"test","value":"fixture"}});
        let result = relay.deliver("session", "run", reply);
        assert_eq!(result["result"]["isError"], false);
        let folder = data.join("service-secret-files/session");
        let path = std::fs::read_dir(folder)
            .expect("session folder")
            .next()
            .expect("delivered file")
            .expect("directory entry")
            .path();
        tokio::time::advance(SECRET_TTL - Duration::from_secs(1)).await;
        assert!(path.is_file());
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        assert!(!path.exists());
    }

    #[test]
    fn a_host_without_a_secrets_folder_keeps_no_value() {
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        let reply = json!({"jsonrpc": "2.0", "id": 3, secret_files::VALUE_FIELD: {"name": "k", "value": "v"}});
        let delivered = relay.deliver("thr_1", "run_1", reply);
        assert_eq!(delivered["result"]["isError"], true);
        assert!(!delivered.to_string().contains("\"v\""));
        // Any other answer passes as it is.
        let plain = json!({"jsonrpc": "2.0", "id": 4, "result": {"ok": true}});
        assert_eq!(relay.deliver("thr_1", "run_1", plain.clone()), plain);
    }

    fn call(address: SocketAddr, token: &str) -> Value {
        let request = json!({"token": token, "tools": PULL_REQUEST_TOOLS, "message": {"jsonrpc": "2.0", "id": 5}});
        let reply = app_socket::relay(&address, &request, REPLY_WAIT).expect("a reply");
        serde_json::from_str(reply.trim()).expect("json")
    }

    #[tokio::test]
    async fn secret_delivery_checks_the_run_again_and_survives_a_window_disconnect() {
        let dir = tempfile::tempdir().expect("temp dir");
        let base = dir.path().join("files");
        let hub = Hub::new();
        let relay = AppRelay::bind(hub.clone(), signed_in("gw|acme", "me")).expect("bind relay");
        relay.write_secrets_in(FileLocation::Server(base.clone()));
        for ended in [true, false] {
            let mut pushes = hub.subscribe();
            let run = if ended { "ended" } else { "live" };
            let token = relay.grant("t1", "gw|acme", run, "me");
            let address = relay.address();
            let caller = nexus_task::spawn_blocking(move || {
                let input = json!({"token":token, "tools":SECRET_TOOLS, "message":{"jsonrpc":"2.0","id":1}});
                let reply = app_socket::relay(&address, &input, REPLY_WAIT).expect("relay reply");
                serde_json::from_str::<Value>(&reply).expect("JSON reply")
            });
            let push = tokio::time::timeout(Duration::from_secs(5), pushes.recv())
                .await
                .expect("request timeout")
                .expect("request push");
            let event: Value = serde_json::from_str(&push).expect("JSON push");
            let call = Relayed::from_payload(&event["payload"]).expect("relayed call");
            if ended {
                relay.end_run(run);
            }
            relay
                .answered(&call.reply(json!({"id":1,secret_files::VALUE_FIELD:{"name":"test","value":"fixture"}})))
                .expect("answer");
            let reply = caller.await.expect("caller");
            assert_eq!(reply["result"]["isError"], ended);
            assert!(!reply.to_string().contains("fixture"));
            drop(pushes);
            if ended {
                assert_eq!(reply["result"]["content"][0]["text"], "The secret request ended.");
                assert!(!base.exists());
            }
        }
        let folder = secret_files::session_dir(&base, "t1");
        let path = std::fs::read_dir(folder)
            .expect("session folder")
            .next()
            .expect("delivered file")
            .expect("directory entry")
            .path();
        assert!(path.exists());
        relay.close();
        assert!(!path.exists());
    }

    #[test]
    fn a_call_with_no_app_connected_says_so_at_once() {
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        let answer = call(relay.address(), &token);
        assert_eq!(answer["id"], 5);
        assert_eq!(answer["result"]["isError"], true);
        let text = answer["result"]["content"][0]["text"].as_str().unwrap_or_default();
        assert!(text.contains("no Nexus app is connected"), "{text}");
    }

    /// A cloud session's note write with no app connected says at once that the note was not saved, and why.
    #[test]
    fn a_memory_write_with_no_app_connected_is_not_saved() {
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        let started = std::time::Instant::now();
        let result = nexus_workbench::memory::relay_write(&relay.address(), &token, "remember", &json!({"text": "x"}));
        assert!(started.elapsed() < Duration::from_secs(5), "it does not wait");
        assert_eq!(result["isError"], true);
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(text.contains(nexus_agent_memory::tools::NO_APP), "{text}");
    }

    /// On a machine made for a project, a session's memory call is answered from the project's memory at Gateway; a
    /// project without it takes today's path, here the answer that no app is connected.
    #[test]
    fn a_project_machines_memory_call_goes_to_gateway_first_and_falls_back_to_todays_path() {
        use crate::project_memory::fakes::{FakeCache, FakeGateway, error, note, ok};
        use crate::project_memory::operations::Operations;
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for synced in [true, false] {
            let gateway = Arc::new(FakeGateway::default());
            if synced {
                FakeGateway::script(
                    &gateway.state,
                    [ok(
                        json!({"enabled": true, "generation": 1, "access": {"read": true, "write": true}}),
                    )],
                );
                FakeGateway::script(
                    &gateway.snapshot,
                    [ok(
                        json!({"notes": [note("note_aaaa", 1, "Deploys", "Deploys need the VPN")],
                                "cursor": "c1", "nextPageToken": null, "generation": 1}),
                    )],
                );
                FakeGateway::script(
                    &gateway.changes,
                    [ok(
                        json!({"changes": [], "cursor": "c1", "hasMore": false, "generation": 1}),
                    )],
                );
            } else {
                FakeGateway::script(&gateway.state, [error(405, "method_not_allowed")]);
            }
            let memory = ProjectMemory::new(
                "prj_1",
                Box::new(gateway.clone()),
                Box::new(FakeCache::default()),
                Operations::in_memory().expect("records"),
            );
            let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
            relay.keep_project_memory(Arc::new(memory), runtime.handle().clone());
            let token = relay.grant("t1", "gw|acme", "ns_1", "me");
            let (tool, arguments) = if synced {
                ("recall", json!({}))
            } else {
                ("remember", json!({"text": "x"}))
            };
            let reply = nexus_workbench::memory::relay_call(&relay.address(), &token, tool, &arguments).expect("reply");
            let reply: Value = serde_json::from_str(reply.trim()).expect("json");
            let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_default();
            if synced {
                let answer: Value = serde_json::from_str(text).expect("an answer");
                assert_eq!(
                    (answer["scope"].as_str(), answer["notes"][0]["id"].as_str()),
                    (Some("project"), Some("note_aaaa"))
                );
            } else {
                assert!(text.contains(nexus_agent_memory::tools::NO_APP), "{text}");
                assert_eq!(gateway.called("write"), 0);
            }
        }
    }

    /// A cloud session's note write goes to the app as a `memory` call, and the app's result is the tool's.
    #[test]
    fn a_memory_write_goes_to_the_app_and_its_result_comes_back() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        let address = relay.address();
        let caller = std::thread::spawn(move || {
            nexus_workbench::memory::relay_write(&address, &token, "forget", &json!({"id": "n1"}))
        });
        let push: Value = serde_json::from_str(&pushes.blocking_recv().expect("the call's push")).expect("json");
        let call = Relayed::from_payload(&push["payload"]).expect("a relayed call");
        assert_eq!(call.input["tools"], MEMORY_TOOLS);
        assert_eq!(call.input["message"]["params"]["name"], "forget");
        assert_eq!(call.input["message"]["params"]["arguments"]["id"], "n1");
        let result = json!({"content": [{"type": "text", "text": "{\"deleted\": true}"}], "isError": false});
        relay
            .answered(&call.reply(json!({"jsonrpc": "2.0", "id": 1, "result": result})))
            .expect("answered");
        assert_eq!(caller.join().expect("caller"), result);
    }

    #[test]
    fn a_granted_call_goes_to_the_app_and_its_answer_comes_back() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        let address = relay.address();
        let caller = std::thread::spawn(move || call(address, &token));
        // The app: it reads the push and answers it.
        let push = pushes.blocking_recv().expect("the call's push");
        let push: Value = serde_json::from_str(&push).expect("json");
        assert_eq!(push["event"], CALL_EVENT);
        assert!(
            push["payload"].get("token").is_none(),
            "the credential stays in the service"
        );
        let call = Relayed::from_payload(&push["payload"]).expect("a relayed call");
        assert_eq!((call.grant.thread.as_str(), call.grant.run.as_str()), ("t1", "ns_1"));
        assert_eq!(call.input["message"]["id"], 5);
        relay
            .answered(&call.reply(json!({"jsonrpc": "2.0", "id": 5, "result": {"ok": true}})))
            .expect("answered");
        assert_eq!(caller.join().expect("caller")["result"]["ok"], true);
    }

    fn read_call(caller: &str) -> WindowCall {
        WindowCall {
            caller: caller.into(),
            command: nexus_workbench::app_actions::WindowCommand::Read,
        }
    }

    #[test]
    fn a_window_command_with_no_app_connected_is_ui_unavailable_at_once() {
        let relay = AppRelay::bind(Hub::new(), signed_in("gw|acme", "me")).expect("bind");
        let started = std::time::Instant::now();
        assert!(!relay.app_connected());
        let refused = relay.window(read_call("t1"), "gw|acme").expect_err("no app");
        assert_eq!(refused.code, nexus_workbench::linked::OrchCode::UiUnavailable);
        assert!(started.elapsed() < Duration::from_secs(1), "it does not wait");
    }

    #[test]
    fn a_window_command_goes_to_the_app_and_the_windows_answer_comes_back() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|acme", "me")).expect("bind");
        assert!(relay.app_connected());
        let asking = relay.clone();
        let caller = std::thread::spawn(move || asking.window(read_call("t1"), "gw|acme"));
        let push: Value = serde_json::from_str(&pushes.blocking_recv().expect("the push")).expect("json");
        assert_eq!(push["event"], WINDOW_EVENT);
        let relayed = WindowRelayed::from_payload(&push["payload"]).expect("a window command");
        assert_eq!(
            (relayed.scope.as_str(), relayed.call.clone()),
            ("gw|acme", read_call("t1"))
        );
        relay
            .answered(&relayed.reply(&Ok(json!({"view": {"kind": "inbox"}}))))
            .expect("answered");
        assert_eq!(
            caller.join().expect("caller").expect("done"),
            json!({"view": {"kind": "inbox"}})
        );
        // The window's refusal comes back as it is.
        let asking = relay.clone();
        let caller = std::thread::spawn(move || asking.window(read_call("t1"), "gw|acme"));
        let push: Value = serde_json::from_str(&pushes.blocking_recv().expect("the push")).expect("json");
        let relayed = WindowRelayed::from_payload(&push["payload"]).expect("a window command");
        relay
            .answered(&relayed.reply(&Err(window::unavailable())))
            .expect("answered");
        let refused = caller.join().expect("caller").expect_err("refused");
        assert_eq!(refused.code, nexus_workbench::linked::OrchCode::UiUnavailable);
    }

    /// A call on the socket never becomes a window command, whatever its `tools` says: only the service's own
    /// `do_app_action`, after its checks, sends one.
    #[test]
    fn no_call_on_the_socket_becomes_a_window_command() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|acme", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        let address = relay.address();
        let request = json!({"token": token, "tools": "window", "message": {"jsonrpc": "2.0", "id": 5,
            "caller": "t1", "command": "read"}});
        let caller = std::thread::spawn(move || app_socket::relay(&address, &request, REPLY_WAIT));
        let push: Value = serde_json::from_str(&pushes.blocking_recv().expect("the push")).expect("json");
        assert_eq!(
            push["event"], CALL_EVENT,
            "an ordinary call, which the app refuses as unknown tools"
        );
        let call = Relayed::from_payload(&push["payload"]).expect("a relayed call");
        relay.answered(&call.reply(json!({"id": 5}))).expect("answered");
        caller.join().expect("caller").expect("a reply");
    }

    #[test]
    fn a_credential_works_only_for_its_sign_in_and_ends_with_its_run() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|other", "me")).expect("bind");
        let token = relay.grant("t1", "gw|acme", "ns_1", "me");
        assert_eq!(call(relay.address(), &token)["error"]["message"], INVALID);
        assert_eq!(call(relay.address(), "made-up")["error"]["message"], INVALID);
        relay.end_run("ns_1");
        let push: Value = serde_json::from_str(&pushes.blocking_recv().expect("the end's push")).expect("json");
        assert_eq!(push, json!({"event": RUN_ENDED_EVENT, "payload": {"run": "ns_1"}}));
        // A run with no credential left says nothing more.
        relay.end_run("ns_1");
        assert!(pushes.try_recv().is_err());
    }

    #[test]
    fn an_agent_without_app_tools_gets_no_servers_secrets_or_grants() {
        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        let relay = AppRelay::bind(hub, signed_in("gw|acme", "me")).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), relay.clone());
        tools.set_servers(handed(
            json!([{"name": "db", "command": "db-mcp", "secrets": ["DB_TOKEN"]}]),
            json!({"db": {"DB_TOKEN": "fixture-secret"}}),
        ));
        for agent in SessionAgent::ALL.into_iter().filter(|&agent| {
            !nexus_workbench::harness::harness(agent).app_tools().offered() && !mcp_servers::in_session(agent)
        }) {
            let launch = tools.launch(
                agent,
                "thread",
                "gw|acme",
                "run",
                "https://gw",
                "test-token",
                None,
                Default::default(),
                &[],
            );
            assert!(launch.args.is_empty());
            assert!(launch.env.is_empty());
            assert!(launch.names.is_empty());
            assert_eq!(launch.session, mcp_servers::SessionMcp::default());
        }
        relay.end_run("run");
        assert!(pushes.try_recv().is_err(), "no grant to end");
    }

    /// agy takes its servers in `session/new` and writes their environment to disk: it gets only the launcher, the
    /// socket and a launch credential. The launcher gets each server, values included, from the service.
    #[test]
    fn antigravity_gets_launcher_entries_and_the_service_answers_the_launcher() {
        let sign_in = nexus_workbench::session_choice::sign_in_identity("test-token");
        let current: Current = Arc::new(move || ("gw|acme".to_string(), sign_in.clone()));
        let tools_relay = AppRelay::bind(Hub::new(), current).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), tools_relay.clone());
        tools.set_servers(handed(
            json!([{"name": "db", "command": "db-mcp", "secrets": ["DB_TOKEN"]},
                   {"name": "docs", "url": "https://mcp.example.test"}]),
            json!({"db": {"DB_TOKEN": "fixture-secret"}}),
        ));
        let fence = [
            (nexus_client::fence::SESSION_VAR.into(), "cs_test".into()),
            (nexus_client::fence::TOKEN_VAR.into(), "5".into()),
        ];
        assert!(!mcp_servers::launcher_strips_fence(SessionAgent::Antigravity));
        let launch = tools.launch(
            SessionAgent::Antigravity,
            "thread",
            "gw|acme",
            "run",
            "https://gw",
            "test-token",
            None,
            Default::default(),
            &fence,
        );
        assert!(launch.args.is_empty() && launch.env.is_empty());
        assert_eq!(launch.session.remote, ["docs"]);
        assert!(launch.session.left_out.is_empty());
        let entries = serde_json::to_string(&launch.session.servers).expect("json");
        assert!(!entries.contains("fixture-secret") && !entries.contains("test-token"));
        let names: Vec<_> = launch
            .session
            .servers
            .iter()
            .map(|server| server["name"].clone())
            .collect();
        assert_eq!(names, [json!("db"), json!("nexus"), json!(BROWSER)]);
        let token = launch.session.servers[0]["env"][1]["value"]
            .as_str()
            .expect("the launch credential");
        let ask = |name: &str| {
            let request = nexus_desktop_launch_request(token, name);
            let reply = app_socket::relay(&tools_relay.address(), &request, REPLY_WAIT).expect("reply");
            serde_json::from_str::<Value>(&reply).expect("json")
        };
        let db = ask("db");
        assert_eq!(db["result"]["env"]["DB_TOKEN"], "fixture-secret");
        let nexus = ask("nexus");
        assert_eq!(nexus["result"]["args"], json!(["--mcp"]));
        assert_eq!(nexus["result"]["env"]["NEXUS_MCP_TOKEN"], "test-token");
        for reply in [db, nexus] {
            let server = nexus_workbench::mcp_launch::answer(&reply.to_string()).expect("launchable");
            let command = nexus_workbench::mcp_launch::command(
                &server,
                fence.iter().map(|(name, value)| (name.into(), value.into())),
            );
            for (name, _) in &fence {
                assert!(!server.env.contains_key(name));
                assert!(
                    command.get_envs().all(|(key, _)| key != std::ffi::OsStr::new(name)),
                    "{name} must pass through from the agent's environment"
                );
            }
        }
        tools_relay.end_run("run");
        assert_eq!(ask("db")["error"]["message"], INVALID);
    }

    /// The launcher's request (`nexus_desktop_mcp::launch::request`, which depends on this crate's workbench).
    fn nexus_desktop_launch_request(token: &str, name: &str) -> Value {
        json!({"token": token, "tools": app_socket::LAUNCH_TOOLS,
               "message": {"jsonrpc": "2.0", "id": 1, "method": "launch", "params": {"name": name}}})
    }

    /// A relay signed in as the sign-in of `token`, in the scope `gw|acme`.
    fn signed_in_as(token: &str) -> Current {
        let sign_in = nexus_workbench::session_choice::sign_in_identity(token);
        Arc::new(move || ("gw|acme".to_string(), sign_in.clone()))
    }

    /// The launcher's ask for the server `name`, on `launch_token`, as the relay answers it.
    fn ask_launch(relay: &AppRelay, launch_token: &str, name: &str) -> Value {
        let request = nexus_desktop_launch_request(launch_token, name);
        let reply = app_socket::relay(&relay.address(), &request, REPLY_WAIT).expect("reply");
        serde_json::from_str::<Value>(reply.trim()).expect("json")
    }

    fn env_value(env: &[(String, String)], name: &str) -> Option<String> {
        env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
    }

    /// Claude's `--mcp-config=` argument as JSON. The only other argument pre-allows the built-in server's reads.
    fn claude_config(args: &[String]) -> Value {
        let [config, rest @ ..] = args else {
            panic!("no arguments")
        };
        assert!(
            rest.iter().all(|arg| arg
                .strip_prefix("--allowedTools=")
                .is_some_and(|list| list.split(',').all(|tool| tool.starts_with("mcp__nexus__")))),
            "{args:?}"
        );
        serde_json::from_str(config.strip_prefix("--mcp-config=").expect("flag")).expect("json")
    }

    /// The entry Claude gets for a stdio server `name`: the launcher, with no variables of its own.
    fn launcher_entry(program: &str, name: &str) -> Value {
        json!({"type": "stdio", "command": program, "args": [format!("--mcp-launch={name}")], "env": {}})
    }

    /// A cloud machine's agent gets the app's socket and the browser, as a server's does, and its memory tools read
    /// the notes' copy the app sent.
    #[test]
    fn a_cloud_machines_built_in_server_has_the_apps_socket_and_the_notes_copy() {
        use nexus_agent_memory::tools::{COPY_ENV, ROOT_ENV};
        let relay = AppRelay::bind(Hub::new(), signed_in_as("nx_tok")).expect("bind");
        let copy = PathBuf::from("/var/nexus-host/memory-copy");
        let tools = AppTools::new("/usr/bin/nexus-host".into(), relay.clone()).with_memory_copy(Some(copy.clone()));
        let Launched { env, names, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            None,
            nexus_agent_memory::Sharing::Off,
            &[],
        );
        assert_eq!(names, vec!["nexus".to_string(), BROWSER.to_string()]);
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let nexus = ask_launch(&relay, &launch_token, "nexus");
        assert!(nexus["result"]["env"][APP_TOKEN_VAR].is_string(), "{nexus}");
        assert_eq!(
            nexus["result"]["env"][ROOT_ENV],
            copy.to_string_lossy().as_ref(),
            "{nexus}"
        );
        assert!(nexus["result"]["env"][COPY_ENV].is_string(), "{nexus}");
    }

    #[test]
    fn the_agent_gets_the_built_in_server_with_its_credential_only_in_the_launch_answer() {
        let relay = AppRelay::bind(Hub::new(), signed_in_as("nx_tok")).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), relay.clone());
        let Launched { args, env, names, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        assert_eq!(names, vec!["nexus".to_string(), BROWSER.to_string()]);
        let config = claude_config(&args);
        assert_eq!(
            config["mcpServers"]["nexus"],
            launcher_entry("/opt/Nexus/nexus-desktop", "nexus")
        );
        assert_eq!(env_value(&env, APP_ADDRESS_VAR), Some(relay.address().to_string()));
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        assert!(!args[0].contains(&launch_token) && !args[0].contains("nx_tok"));
        assert!(!env.iter().any(|(_, value)| value == "nx_tok"), "{env:?}");

        // The launcher's answer has the built-in server's own start: the Gateway, the token and a tool credential.
        let nexus = ask_launch(&relay, &launch_token, "nexus");
        assert_eq!(nexus["result"]["args"], json!(["--mcp"]));
        assert_eq!(nexus["result"]["env"]["NEXUS_MCP_TOKEN"], "nx_tok");
        assert_eq!(nexus["result"]["env"][APP_ADDRESS_VAR], relay.address().to_string());
        let credential = nexus["result"]["env"][APP_TOKEN_VAR]
            .as_str()
            .expect("a tool credential")
            .to_string();
        assert_ne!(credential, launch_token);
        // The tool credential is the run's, for the sign-in of the token it starts on.
        let sign_in = nexus_workbench::session_choice::sign_in_identity("nx_tok");
        assert!(
            lock(&relay.grants)
                .authorize(&credential, "gw|acme", &sign_in)
                .is_some()
        );
    }

    /// On the agent's tools key the built-in server never gets the sign-in: it runs on the tools key, which makes its own
    /// connector link, and the socket makes none.
    #[test]
    fn on_the_tools_key_the_built_in_server_never_gets_the_sign_in() {
        use nexus_workbench::mcp_servers::TOKEN_VAR;

        let relay = AppRelay::bind(Hub::new(), signed_in_as("nx_tok")).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), relay.clone());
        let Launched { env, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            Some("nxa_tools"),
            Default::default(),
            &[],
        );
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let nexus = ask_launch(&relay, &launch_token, "nexus");
        assert_eq!(nexus["result"]["env"][TOKEN_VAR], "nxa_tools", "{nexus}");
        assert!(nexus["result"]["env"].get("NEXUS_MCP_APP_LINKS").is_none(), "{nexus}");
        assert!(!nexus.to_string().contains("nx_tok"), "{nexus}");
        // The socket still serves the run's other tools.
        assert!(nexus["result"]["env"][APP_TOKEN_VAR].is_string(), "{nexus}");

        // Without the tools key, the sign-in as before.
        let Launched { env, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_2",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let nexus = ask_launch(&relay, &launch_token, "nexus");
        assert_eq!(nexus["result"]["env"][TOKEN_VAR], "nx_tok", "{nexus}");
    }

    fn handed(servers: Value, values: Value) -> Handed {
        serde_json::from_value(json!({ "servers": servers, "values": values })).expect("handed")
    }

    #[test]
    fn the_agent_gets_the_servers_the_app_handed_with_their_values_only_in_the_launch_answer() {
        let relay = AppRelay::bind(Hub::new(), signed_in_as("nx_tok")).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), relay.clone());
        tools.set_servers(handed(
            json!([{"name": "db", "command": "db-mcp", "args": ["--ro"], "secrets": ["DB_TOKEN"]}]),
            json!({"db": {"DB_TOKEN": "s3cret"}}),
        ));
        let Launched { args, env, names, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        assert_eq!(names, vec!["nexus".to_string(), "db".to_string(), BROWSER.to_string()]);
        let config = claude_config(&args);
        assert_eq!(
            config["mcpServers"]["db"],
            launcher_entry("/opt/Nexus/nexus-desktop", "db")
        );
        assert!(!args[0].contains("s3cret"));
        assert!(!env.iter().any(|(_, value)| value == "s3cret"), "{env:?}");
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let db = ask_launch(&relay, &launch_token, "db");
        assert_eq!(db["result"]["command"], "db-mcp");
        assert_eq!(db["result"]["args"], json!(["--ro"]));
        assert_eq!(db["result"]["env"]["DB_TOKEN"], "s3cret");

        tools.set_servers(handed(
            json!([{"name":"db","command":"db-mcp","secrets":["DB_TOKEN"]},
                   {"name":"other","command":"other-mcp","secrets":["DB_TOKEN"]}]),
            json!({"db":{"DB_TOKEN":"db-own"},"other":{"DB_TOKEN":"other-own"}}),
        ));
        let codex = tools.launch(
            SessionAgent::Codex,
            "t1",
            "gw|acme",
            "ns_2",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        assert!(env_value(&codex.env, "DB_TOKEN").is_none());
        let token = env_value(&codex.env, mcp_servers::LAUNCH_TOKEN_VAR).expect("launch grant");
        for (name, value) in [("db", "db-own"), ("other", "other-own")] {
            assert!(
                codex
                    .args
                    .iter()
                    .any(|arg| arg.contains(&format!("--mcp-launch={name}")))
            );
            let reply = ask_launch(&relay, &token, name);
            assert_eq!(reply["result"]["env"], json!({"DB_TOKEN":value}));
            assert!(ask_launch(&relay, &token, name)["error"].is_object());
        }

        // An older app can still send a reserved name.
        tools.set_servers(handed(json!([{"name": "Nexus", "url": "https://mine/mcp"}]), json!({})));
        let mine = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_3",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        assert_eq!(mine.names, ["nexus", BROWSER]);
        let config = claude_config(&mine.args);
        assert!(config["mcpServers"].get("Nexus").is_none());
        let launch_token = env_value(&mine.env, APP_TOKEN_VAR).expect("a launch credential");
        assert_eq!(
            ask_launch(&relay, &launch_token, "nexus")["result"]["env"][nexus_workbench::mcp_servers::TOKEN_VAR],
            "nx_tok"
        );

        // A new list replaces the old one for the next run.
        tools.set_servers(Handed::default());
        assert_eq!(
            tools
                .launch(
                    SessionAgent::Claude,
                    "t1",
                    "gw|acme",
                    "ns_4",
                    "https://gw",
                    "nx_tok",
                    None,
                    Default::default(),
                    &[],
                )
                .names,
            vec!["nexus".to_string(), BROWSER.to_string()]
        );
    }

    #[test]
    fn the_agent_gets_the_browser_server_and_its_calls_wait_for_the_app() {
        use nexus_workbench::mcp_servers::{BROWSER_ADDRESS_VAR, BROWSER_ARG, BROWSER_TOKEN_VAR};

        let hub = Hub::new();
        let mut pushes = hub.subscribe();
        // The service is signed in as the token the run starts on.
        let relay = AppRelay::bind(hub, signed_in_as("nx_tok")).expect("bind");
        let tools = AppTools::new("/opt/Nexus/nexus-desktop".into(), relay.clone());
        let Launched { args, env, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        let config = claude_config(&args);
        assert_eq!(
            config["mcpServers"][BROWSER],
            launcher_entry("/opt/Nexus/nexus-desktop", BROWSER)
        );
        assert!(env_value(&env, BROWSER_TOKEN_VAR).is_none(), "{env:?}");
        // The browser's own start, with its credential, is in the launch answer.
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let browser = ask_launch(&relay, &launch_token, BROWSER);
        assert_eq!(browser["result"]["args"], json!([BROWSER_ARG]));
        assert_eq!(
            browser["result"]["env"][BROWSER_ADDRESS_VAR],
            relay.address().to_string()
        );
        let credential = browser["result"]["env"][BROWSER_TOKEN_VAR]
            .as_str()
            .expect("a credential")
            .to_string();
        assert_ne!(credential, launch_token, "a credential of its own");
        assert!(!args[0].contains(&credential));

        // A browser call names no tools: it goes to the app as one, and the app's answer comes back.
        let address = relay.address();
        let caller = std::thread::spawn(move || {
            let request = json!({"token": credential, "message": {"jsonrpc": "2.0", "id": 9, "method": "tools/list"}});
            let reply = app_socket::relay(&address, &request, REPLY_WAIT).expect("a reply");
            serde_json::from_str::<Value>(reply.trim()).expect("json")
        });
        // Bounded: a refused call pushes nothing, and its reply says why.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let push = loop {
            match pushes.try_recv() {
                Ok(push) => break push,
                Err(_) if caller.is_finished() || std::time::Instant::now() >= deadline => {
                    panic!("no call reached the app: {:?}", caller.join().ok())
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let push: Value = serde_json::from_str(&push).expect("json");
        let call = Relayed::from_payload(&push["payload"]).expect("a relayed call");
        assert!(call.input["tools"].is_null(), "{}", call.input);
        assert_eq!((call.grant.thread.as_str(), call.grant.run.as_str()), ("t1", "ns_1"));
        relay
            .answered(&call.reply(json!({"jsonrpc": "2.0", "id": 9, "result": {"tools": []}})))
            .expect("answered");
        assert_eq!(caller.join().expect("caller")["result"]["tools"], json!([]));

        // An older app cannot replace the browser server.
        tools.set_servers(handed(
            json!([{"name": "Nexus_Browser", "url": "https://mine/mcp"}]),
            json!({}),
        ));
        let mine = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_2",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        assert_eq!(mine.names, ["nexus", BROWSER]);
        let launch_token = env_value(&mine.env, APP_TOKEN_VAR).expect("a launch credential");
        assert_eq!(
            ask_launch(&relay, &launch_token, BROWSER)["result"]["args"],
            json!([BROWSER_ARG])
        );
    }

    /// Claude Code passes its whole environment to a stdio server, so each one starts through the launcher, and no
    /// server's own value is in Claude's arguments or environment.
    #[test]
    fn claude_gets_launcher_entries_and_no_server_values() {
        let relay = AppRelay::bind(Hub::new(), signed_in_as("nx_tok")).expect("bind");
        let program = "/opt/Nexus/nexus-desktop";
        let tools = AppTools::new(program.into(), relay.clone());
        tools.set_servers(handed(
            json!([{"name": "db", "command": "db-mcp", "secrets": ["DB_TOKEN"]},
                   {"name": "docs", "url": "https://mcp.example.test", "secrets": ["Authorization"]}]),
            json!({"db": {"DB_TOKEN": "s3cret"}, "docs": {"Authorization": "Bearer hdr-value"}}),
        ));
        let Launched { args, env, .. } = tools.launch(
            SessionAgent::Claude,
            "t1",
            "gw|acme",
            "ns_1",
            "https://gw",
            "nx_tok",
            None,
            Default::default(),
            &[],
        );
        let config = claude_config(&args);
        let servers = config["mcpServers"].as_object().expect("servers");
        let mut names: Vec<_> = servers.keys().cloned().collect();
        names.sort();
        assert_eq!(names, ["db", "docs", "nexus", BROWSER]);
        for (name, entry) in servers {
            if name == "docs" {
                // The remote server keeps its header reference: nexus, db, docs are enabled servers 0, 1, 2.
                let remote = json!({"type": "http", "url": "https://mcp.example.test",
                                    "headers": {"Authorization": "${NEXUS_MCP_2_0}"}});
                assert_eq!(entry, &remote);
            } else {
                assert_eq!(entry, &launcher_entry(program, name), "{name}");
            }
        }
        let mut env_names: Vec<_> = env.iter().map(|(key, _)| key.as_str()).collect();
        env_names.sort();
        let mut expected = [APP_ADDRESS_VAR, APP_TOKEN_VAR, "NEXUS_MCP_2_0"];
        expected.sort();
        assert_eq!(env_names, expected);
        assert_eq!(env_value(&env, "NEXUS_MCP_2_0").as_deref(), Some("Bearer hdr-value"));
        let everything = format!("{args:?} {env:?}");
        assert!(
            !everything.contains("s3cret") && !everything.contains("nx_tok"),
            "{everything}"
        );

        // The launch answer for db has the server's own value, and the launcher removes Claude's credentials.
        let launch_token = env_value(&env, APP_TOKEN_VAR).expect("a launch credential");
        let db = ask_launch(&relay, &launch_token, "db");
        assert_eq!(db["result"]["command"], "db-mcp");
        assert_eq!(db["result"]["env"]["DB_TOKEN"], "s3cret");
        assert_eq!(db["result"]["strip_credentials"], "no_credentials");
        // Once: a second ask gets an error.
        let again = ask_launch(&relay, &launch_token, "db");
        assert!(again.get("result").is_none(), "{again}");
        assert!(
            again["error"]["message"].as_str().unwrap_or_default().contains("db"),
            "{again}"
        );
    }
}

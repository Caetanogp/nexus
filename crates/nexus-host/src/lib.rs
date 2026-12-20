//! `nexus-host`: the desktop app's Code workbench with no window, for a person's own server.
//! It runs the same `nexus-workbench` as the app and answers the same `wb_*` commands
//! over a WebSocket on a private Unix socket, which the app reaches through an SSH tunnel ([`server`]). Agents keep
//! running while no app is connected; the app catches up from the event log when it comes back.
//!
//! - [`files`]: `~/.nexus/host` (the token, the host's own Gateway sign-in, the store, the socket, the lock).
//! - [`gateway`]: the [`nexus_workbench::Host`] that starts agents through Gateway with the host's token, and its
//!   [`nexus_workbench::api::Machine`].
//! - [`server`]: the hello, the requests and the pushed events. [`client`]: the same from the other end.
//! - [`cloud`]: a cloud machine's heartbeat to Gateway, which decides when the machine sleeps.
//!   [`git_push`]: a cloud session's `git push` and `gh`, with the person's own GitHub account.
//! - [`cloud_history`]: a cloud machine's session history, sent to Gateway.
//! - [`outputs`]: a cloud machine's outputs folder, copied to Nexus's storage so its files outlive the machine.
//! - [`relay`]: a cloud machine's line out to Gateway, which the desktop app reaches it through (no SSH).
//!   [`provision`]: the app's setup of the machine on each connection (`host_provision`).
//! - [`session_sync`]: the server as a trusted device, and its sessions synced, encrypted, through Gateway.
//!   [`local_sync`]: the desktop app's service syncs as the app's computer.
//! - [`local`]: the same host as the desktop app's own background service on this computer, so its agents keep
//!   running when the app quits. [`app_relay`]: its agents' built-in Nexus server and the app's socket.

pub mod agent_context;
pub mod agent_files;
pub mod app_relay;
mod child_gateway;
pub mod client;
pub mod cloud;
pub mod cloud_browser;
pub mod cloud_history;
pub mod cloud_tools;
pub mod files;
pub mod gateway;
pub mod git_push;
pub mod keep_awake;
pub mod local;
pub mod local_sync;
pub mod mcp;
pub mod memory_queue;
pub mod outputs;
mod owner_key;
pub mod personal_files;
mod plan_accounts;
mod project_memory;
pub mod project_secrets;
pub mod provision;
pub mod relay;
pub mod remote_control;
mod saved_mcp;
mod secrets;
pub mod server;
pub mod service;
pub mod session_runner;
pub mod session_sync;
pub mod setup_check;
mod subsession_settings;
#[cfg(test)]
mod test_http;

use nexus_task::SpawnBoxed;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nexus_workbench::Config;
use nexus_workbench::api::Api;
/// The shell [`serve`] hands the workbench and the agents ([`nexus_workbench::process::Shell`]).
pub use nexus_workbench::process::Shell;
use nexus_workbench::store::Store;
use tokio::sync::watch;

use crate::files::{Credentials, Lock, Paths};
use crate::gateway::{HeadlessHost, HeadlessMachine};
use crate::server::{HostInfo, Hub, PROTOCOL, Server};

pub type Result<T> = std::result::Result<T, String>;

/// The desktop app's version: an app asks for a host of exactly its own (build.rs).
pub const VERSION: &str = env!("NEXUS_HOST_VERSION");

/// The machine's name, as the approval page and the hello show it.
pub fn machine_name() -> String {
    nix::unistd::gethostname()
        .ok()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this server".into())
}

/// How `serve` listens.
#[derive(Debug, Clone, PartialEq)]
pub enum Listen {
    /// The private socket, `run/host.sock`.
    Socket,
    /// A loopback port (0: any free one, written to `run/host.port`), for an SSH that does not forward sockets.
    Port(u16),
}

/// Where the host listens, once it does.
#[derive(Debug, Clone, PartialEq)]
pub enum Listening {
    Socket(PathBuf),
    Port(u16),
}

/// What kind of host `serve` runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Mode {
    /// A person's own server: signed in with `nexus-host login`, its worktrees in the home folder.
    #[default]
    Server,
    /// The desktop app's own service on this computer ([`local`]).
    Local(local::Options),
}

/// Runs the host until `stop` turns true: one per person (the lock), the sessions of the organization it is signed in
/// to, the sessions a crash left open in Gateway ended first, idle agents stopped after 30 minutes. `ready` hears where
/// it listens. On stop it stops every agent the way quitting the app does (each turn shows "Continue" later). `shell`
/// runs terminal commands and gives the agents their `PATH`: the login shell, or `/bin/sh` in tests ([`Shell`]).
pub async fn serve(
    paths: Paths,
    home: PathBuf,
    listen: Listen,
    stop: watch::Receiver<bool>,
    shell: Shell,
    ready: impl FnOnce(&Listening),
) -> Result<()> {
    serve_as(Mode::Server, paths, home, listen, stop, shell, ready).await
}

/// The limits on a standalone host's subsessions: the loop guard only, as in the app (#1516). A cloud machine runs a
/// person's own sessions, so it caps no spend, starts, turns or children.
pub const SERVER_LIMITS: nexus_workbench::Limits = nexus_workbench::Limits::loop_guard();

/// The subsession settings a host runs with: the app's on its service (the defaults until the app hands them), and
/// subsessions on with [`SERVER_LIMITS`] on a standalone host.
fn subsession_config(mode: &Mode, from_app: Option<nexus_workbench::Subsessions>) -> Config {
    let settings = match mode {
        Mode::Local(_) => from_app.unwrap_or_default(),
        Mode::Server => nexus_workbench::Subsessions {
            limits: SERVER_LIMITS,
            ..Default::default()
        },
    };
    Config {
        orchestration: settings.limits,
        watch_notice_limit: settings.watch_notice_limit,
        subsessions: settings.on,
        subsessions_first_start: settings.first_start,
        subsessions_runs_on: settings.runs_on,
        cross_agent_off: settings.cross_agent_off,
        cross_project_on: settings.cross_project_on,
        subsession_agents: settings.agents,
        ..Config::default()
    }
}

/// The host `serve_as` runs. A server follows its credentials file: a cloud wake writes a fresh token there, and
/// this process keeps its memory across a wake. The app's own service has no sign-in of its own to follow (the app
/// hands it one in each hello).
fn build_host(
    mode: &Mode,
    credentials: Option<&Credentials>,
    paths: &Paths,
    hub: Hub,
    shell: Shell,
    local_providers_opt_in: nexus_workbench::provider::LocalProvidersOptIn,
) -> Arc<HeadlessHost> {
    let server = matches!(mode, Mode::Server);
    let host = Arc::new(HeadlessHost::new(
        credentials,
        paths.dir.clone(),
        hub,
        shell,
        server,
        local_providers_opt_in,
    ));
    if server {
        host.follow_credentials(paths.credentials());
    }
    host
}

/// One heartbeat: a wake's fresh token first, so the next launch and upload use it, then the beat itself.
async fn beat_once(host: &HeadlessHost, server: &Server, sources: &cloud::Sources) {
    host.reload_credentials();
    cloud::beat(server, sources).await;
}

// Select the locked store before workbench recovery can launch an agent, even without an app socket.
fn secret_file_location(
    mode: &Mode,
    data: &std::path::Path,
    desktop: impl FnOnce(&std::path::Path) -> Option<std::path::PathBuf>,
) -> app_relay::FileLocation {
    match mode {
        Mode::Local(_) => {
            let folder = desktop(data);
            let base = folder.unwrap_or_else(|| data.join("service-secret-files"));
            nexus_workbench::secret_files::clear_files(&base);
            app_relay::FileLocation::Desktop(base)
        }
        Mode::Server => app_relay::FileLocation::Server(data.join("secret-files")),
    }
}

/// On a cloud machine made for a project, its agents' memory calls go to the project's memory at Gateway when it is on
/// there ([`project_memory`]). Its first pull runs now, so a session's first recall finds the notes cached.
fn keep_project_memory(relay: &app_relay::AppRelay, paths: &files::Paths) {
    use project_memory::{http::HttpGateway, service::ProjectMemory};
    let Some(project) = cloud::CloudFile::load(&paths.cloud()).and_then(|file| file.project) else {
        return;
    };
    let gateway = Box::new(HttpGateway::in_dir(&paths.dir));
    let memory = match ProjectMemory::open(&paths.dir, &project.project_id, gateway) {
        Ok(memory) => Arc::new(memory),
        Err(error) => {
            // Today's path stays: the notes' copy and the queue.
            eprintln!("nexus-host: project memory: {error}");
            return;
        }
    };
    relay.keep_project_memory(memory.clone(), tokio::runtime::Handle::current());
    nexus_task::spawn(async move {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |now| now.as_secs());
        memory.refresh(now).await;
    });
}

fn configure_secret_files(
    location: app_relay::FileLocation,
    relay: Option<&app_relay::AppRelay>,
    features: &mut Vec<String>,
) {
    let Some(relay) = relay else { return };
    if matches!(location, app_relay::FileLocation::Desktop(_)) {
        features.push(nexus_workbench::secret_files::SERVICE_FEATURE.into());
    }
    features.push(nexus_workbench::secret_files::ACTIVE_FEATURE.into());
    relay.write_secrets_in(location);
}

/// [`serve`] as a server or as the desktop app's service. The service has no sign-in of its own: the app hands it
/// its own in each hello, and the lost sessions are ended once it has one. It also stops by itself once no app has
/// been connected and no session has been busy for its `idle_exit`.
pub async fn serve_as(
    mode: Mode,
    paths: Paths,
    home: PathBuf,
    listen: Listen,
    stop: watch::Receiver<bool>,
    shell: Shell,
    ready: impl FnOnce(&Listening),
) -> Result<()> {
    paths.create()?;
    let _lock = Lock::take(&paths.lock())?;
    let _ownership = nexus_workbench::owner::StoreOwner::take(&paths.dir)?;
    let secret_location = secret_file_location(&mode, &paths.dir, local::desktop_secrets);
    // End what the agent runs of a host that crashed, or was killed, left running. Runs of a host that still runs stay.
    nexus_workbench::run_mark::end_orphaned_runs_in_background();
    let token = files::token(&paths.token())?;
    let local = match &mode {
        Mode::Local(options) => Some(options.clone()),
        Mode::Server => None,
    };
    let credentials = match local {
        Some(_) => None,
        None => Credentials::load(&paths.credentials()),
    };
    let local_providers_opt_in = match &mode {
        Mode::Local(_) => nexus_workbench::provider::LocalProvidersOptIn::from_env(|| {
            Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys)
        }),
        Mode::Server => nexus_workbench::provider::LocalProvidersOptIn::Disabled,
    };
    let hub = Hub::new();
    let host = build_host(
        &mode,
        credentials.as_ref(),
        &paths,
        hub.clone(),
        shell.clone(),
        local_providers_opt_in,
    );
    let store = Store::open(&paths.store())?;
    let org = credentials.as_ref().and_then(|c| c.org.clone());
    let cloud_file = local
        .is_none()
        .then(|| cloud::CloudFile::load(&paths.cloud()))
        .flatten();
    // The Desktop service follows the app's settings. A standalone host has none, so it keeps its own ceiling.
    let subsessions = local.as_ref().and_then(|_| local::subsessions());
    let config = Config {
        // As the desktop app scopes its sessions: the Gateway and the organization (the one launches are checked against).
        scope: host.scope(),
        worktrees: Some(
            local
                .as_ref()
                .and_then(|l| l.worktrees.clone())
                .unwrap_or_else(|| home.join("nexus-worktrees")),
        ),
        reviews: Some(
            local
                .as_ref()
                .and_then(|l| l.reviews.clone())
                .unwrap_or_else(|| home.join("nexus-reviews")),
        ),
        accounts: Some(paths.accounts()),
        attachments: Some(paths.attachments()),
        instructions: Some(paths.dir.join("instructions")),
        transcripts: Some(paths.dir.join("transcripts")),
        // The app's service reads the person's store. A cloud machine reads the read-only copy the app sends with a new
        // session (`host_memory`), if any. A server has none.
        memory: match (&local, &cloud_file) {
            (Some(_), _) => nexus_agent_memory::Store::local().ok(),
            (None, Some(_)) => Some(nexus_agent_memory::Store::new(paths.memory_copy())),
            (None, None) => None,
        },
        // The app's service serves its schedules' webhooks, as the app does with the service off. A server has none.
        trigger_port: local
            .as_ref()
            .map(|_| nexus_workbench::schedules::trigger::DEFAULT_PORT),
        shell: shell.clone(),
        // Every host offers its sessions the shared terminal, as the app does when it runs them: the app's window shows
        // the commands and sends the person's actions (`host_terminal`). On a cloud machine they come through Gateway's
        // relay, which joins only the machine owner's app.
        terminal: true,
        // The app's service counts the phone's commands to `nexus claude` runs and `nexus devices serve` on this
        // computer in Settings › Devices' "Last used", as the app does, from the CLI's own files. A server has none.
        control_records: local
            .as_ref()
            .map(|_| nexus_workbench::session_sync::control_records::cli_records(&|name| std::env::var(name).ok()))
            .unwrap_or_default(),
        // Every host resumes a turn its restart cut, within `restart_resume`'s limits: a cloud machine's reboot, and the
        // app's service after a quit, a crash or an update. A turn the person stopped never resumes.
        resume_cut_turns: true,
        ..subsession_config(&mode, subsessions)
    };
    if let Some(cloud) = cloud_file {
        store.set_computer_origin(&nexus_workbench::computer::Origin::Cloud {
            machine_id: cloud.machine_id,
            name: None,
        })?;
    }
    // Read before the workbench takes the store: a cloud machine's history upload reads the log on its own connection.
    let log = store.reader();
    // And for the native sessions' crew members: each runs in its lead's session ([`session_runner`]).
    let lineage = store.reader();
    // And for a cloud machine's kept note changes: which agent made each one, and where ([`memory_queue`]).
    let sessions = store.reading()?;
    let machine = Arc::new(HeadlessMachine {
        home: home.clone(),
        host: host.clone(),
    });
    let api = Api::open(store, host.clone(), config, machine.clone())?;
    let workbench = api.workbench().clone();
    // The app's service runs the app's hooks, which only the app's binary hands it. A server runs none: the
    // app that is connected to it runs them, on the person's computer.
    if let Some(source) = local.as_ref().and_then(|_| local::hooks()) {
        workbench.set_hooks(source);
    }
    // The person's own shells, on a server or a cloud machine. The app's own service opens none: the app runs its own.
    let shells = local.is_none().then(|| {
        let machine = machine.clone();
        nexus_workbench::shell_pty::Shells::new(
            shell.clone(),
            Arc::new(move || nexus_workbench::api::Machine::tool_path(machine.as_ref())),
            nexus_workbench::shell_pty::Limits::default(),
        )
    });
    let mut features = workbench.features();
    // Every host reserves its machine for a stop (`host_reserve`): the app asks before it replaces the host.
    features.push(nexus_workbench::lease::RESERVE_FEATURE.into());
    if subsessions.is_some() {
        features.push(nexus_workbench::orchestra::LIMITS_FEATURE.into());
        features.push(nexus_workbench::orchestra::WATCH_NOTICE_LIMIT_FEATURE.into());
    }
    if shells.is_some() {
        features.push(nexus_workbench::shell_pty::FEATURE.into());
    }
    // A cloud machine's agents drive a browser of its own, whose tabs the app shows (`cloud_browser`).
    if local.is_none() && cloud::CloudFile::load(&paths.cloud()).is_some() {
        features.push(nexus_workbench::browser_routing::machine::FEATURE.into());
    }
    // A server or a cloud machine takes the app's subsession settings under its own ceiling.
    if local.is_none() {
        features.push(nexus_workbench::orchestra::handed_subsessions::SUBSESSIONS_FEATURE.into());
    }
    // A server runs native sessions (`/v1/sessions`) when Gateway starts them on it: it holds each one's runner lease,
    // as this machine. The app's own service runs none.
    // On a cloud machine Nexus made (`cloud.json`, not a paired server), an agent outside a native session runs in the
    // machine's own session.
    let runners = local.is_none().then(|| {
        let paired = cloud::CloudFile::load(&paths.paired());
        let made = paired
            .is_none()
            .then(|| cloud::CloudFile::load(&paths.cloud()))
            .flatten()
            .map(|file| file.machine_id);
        let machine_id = paired
            .map(|file| file.machine_id)
            .or_else(|| made.clone())
            .unwrap_or_else(machine_name);
        let parent: session_runner::Parent = Arc::new(move |thread: &str| {
            lineage
                .thread(thread)
                .ok()
                .flatten()
                .and_then(|record| record.summary.parent_thread_id)
        });
        let mut runners = session_runner::SessionRunners::new(format!("nexus-host:{machine_id}"))
            .saved_in(paths.native_sessions())
            .with_lineage(parent);
        if let Some(machine) = made {
            runners = runners.on_cloud_machine(machine);
        }
        let runners = Arc::new(runners);
        host.set_session_runners(runners.clone());
        runners
    });
    // On a cloud machine (`cloud.json`), clones are shallow and blobless. The app's own service clones whole.
    if local.is_none() {
        nexus_workbench::clone::blobless_when(Some(paths.cloud()));
        // A host that closed mid-deepen left its projects shallow: each known one picks its history up again now.
        let tool_path = nexus_workbench::api::Machine::tool_path(machine.as_ref());
        for project in workbench.projects().unwrap_or_default() {
            nexus_workbench::clone::resume_deepen_if_blobless(project.path.into(), tool_path.clone());
        }
    }
    // Every host's agents get the app's tools, as the app's own do. The service runs the app's binary for them; a server
    // and a cloud machine run this one (`mcp.rs`). A cloud machine's app comes through Gateway's relay, which lets only
    // the machine's owner in, and its agents read the notes' copy ([`app_relay::AppTools::with_memory_copy`]).
    let on_cloud = local.is_none() && cloud::CloudFile::load(&paths.cloud()).is_some();
    let program = match local.as_ref() {
        Some(local) => local.app_program.clone(),
        None => std::env::current_exe().ok(),
    };
    let relay = match program {
        Some(program) => {
            let signed_in = Arc::downgrade(&host);
            let current: app_relay::Current =
                Arc::new(move || signed_in.upgrade().map(|host| host.signed_in()).unwrap_or_default());
            let relay = match app_relay::AppRelay::bind(hub.clone(), current) {
                Ok(relay) => Some(relay),
                // A cloud machine's agents keep the Gateway tools alone (`cloud_tools`).
                Err(error) if on_cloud || nexus_workbench::Host::local_providers_opt_in(host.as_ref()).enabled() => {
                    eprintln!("nexus-host: the app tools socket: {error}");
                    None
                }
                Err(error) => return Err(error),
            };
            // A cloud machine's agents drive a browser on the machine; a server's drive the app's.
            if on_cloud && let Some(relay) = &relay {
                relay.browse_here(cloud_browser::Browsers::new(hub.clone(), paths.dir.join("browser")));
            }
            // A cloud machine keeps its agents' note changes while no app is connected.
            if let Some(relay) = relay.as_ref().filter(|_| on_cloud) {
                relay.keep_memory(Arc::new(memory_queue::MemoryQueue::of_machine(&paths, sessions)));
                keep_project_memory(relay, &paths);
            }
            if !on_cloud || relay.is_some() {
                host.set_app_tools(
                    app_relay::AppTools::with_relay(program, relay.clone())
                        .with_local_memory(local.is_some())
                        .with_memory_copy(on_cloud.then(|| paths.memory_copy()))
                        // A server or a cloud machine keeps Settings' MCP servers across a restart or a wake.
                        .with_saved_servers(local.is_none().then(|| paths.mcp_servers())),
                );
            }
            relay
        }
        None => None,
    };
    configure_secret_files(secret_location, relay.as_deref(), &mut features);
    // A cloud machine keeps the person's and its agents' holds across a restart or a wake.
    if on_cloud {
        api.workbench()
            .set_machine_awake(Arc::new(nexus_workbench::machine_awake::MachineAwake::load(
                &paths.keep_awake(),
            )));
    }
    // A job in the person's own shells holds the machine: a build, a server, a job in the background.
    if let Some(shells) = &shells {
        shells.claim_in(api.workbench());
    }
    let server = Arc::new(Server {
        api,
        hub: hub.clone(),
        token,
        info: HostInfo {
            version: VERSION.into(),
            protocol: PROTOCOL,
            machine: machine_name(),
            org,
            features,
        },
        shells: shells.clone(),
        local: local.as_ref().map(|_| host.clone()),
        provision: local
            .is_none()
            .then(|| provision::Places::new(paths.dir.clone(), home.clone())),
        runners,
        tools_host: Some(host.clone()),
    });
    // A cloud machine's Gateway tools alone (`cloud_tools`), when its app's socket could not open. They also mark the
    // host as a cloud machine for its launches.
    if local.is_none()
        && cloud::CloudFile::load(&paths.cloud()).is_some()
        && let Ok(program) = std::env::current_exe()
    {
        host.set_cloud_tools(cloud_tools::CloudHost {
            program,
            memory_copy: paths.memory_copy(),
        });
    }

    // The service's own stop, when it has been idle long enough, joins the caller's.
    let (quit, mut stop) = {
        let mut asked = stop;
        let (quit, stop) = watch::channel(false);
        let forward = quit.clone();
        nexus_task::spawn(async move {
            let _ = asked.wait_for(|stopped| *stopped).await;
            let _ = forward.send(true);
        });
        (quit, stop)
    };

    let (listening, accept) = match listen {
        Listen::Socket => {
            let socket = paths.socket();
            // Ours: we hold the lock, so a socket or port file left here is from a host that died. A stale port file
            // would send `nexus-host status` to a dead port.
            let _ = std::fs::remove_file(&socket);
            let _ = std::fs::remove_file(paths.port());
            let listener = tokio::net::UnixListener::bind(&socket)
                .map_err(|e| format!("Could not listen on {}: {e}", socket.display()))?;
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| format!("Could not protect {}: {e}", socket.display()))?;
            }
            let accept = nexus_task::spawn(server::serve_unix(listener, server.clone(), stop.clone()));
            (Listening::Socket(socket), accept)
        }
        Listen::Port(port) => {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .map_err(|e| format!("Could not listen on 127.0.0.1:{port}: {e}"))?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            nexus_client::config::write_private(&paths.port(), format!("{port}\n").as_bytes())
                .map_err(|e| e.to_string())?;
            let accept = nexus_task::spawn(server::serve_tcp(listener, server.clone(), stop.clone()));
            (Listening::Port(port), accept)
        }
    };
    let history_inputs = host.history_inputs();
    let credential_recorder =
        history_inputs.as_ref().and_then(|(_, secrets)| {
            match git_push::CredentialRecorder::start(&paths, secrets.clone()) {
                Ok(recorder) => Some(recorder),
                Err(error) => {
                    eprintln!("nexus-host: could not listen for GitHub credential registration: {error}");
                    None
                }
            }
        });
    ready(&listening);

    let upkeep = nexus_task::spawn({
        let workbench = workbench.clone();
        let signed_in = local.is_none();
        let shells = shells.clone();
        async move {
            // The app's service ends them once the app has signed it in (`Server::sign_in`).
            if signed_in {
                workbench.end_lost_sessions().await;
            }
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                workbench.reap_idle();
                // Shells an app left open and stopped reading.
                if let Some(shells) = shells.clone() {
                    let reaped = nexus_task::spawn_blocking(move || shells.reap()).await;
                    if let Err(error) = reaped {
                        eprintln!("nexus-host: reaping shells: {error}");
                    }
                }
                // The host owns its sessions, so it continues them when their plan's limit resets, and starts its
                // schedules' runs. The app's service also binds its webhooks' listener here.
                let now = nexus_workbench::now_ms();
                workbench.continue_at_resets(now).await;
                workbench.run_schedules(now).await;
            }
        }
    });

    // A cloud machine's heartbeat. A server without `cloud.json` sends nothing; the app's own service never does.
    let heartbeat = local.is_none().then(|| {
        let server = server.clone();
        let host = host.clone();
        let sources = cloud::Sources {
            cloud: paths.cloud(),
            credentials: paths.credentials(),
            memory_events: cloud::MEMORY_EVENTS.into(),
            vmstat: cloud::VMSTAT.into(),
        };
        nexus_task::spawn(async move {
            loop {
                // The heartbeat is the cheap clock that notices a wake's fresh token: agent launches use it from the
                // next start, and the history and outputs uploads read it for each call of their own.
                beat_once(&host, &server, &sources).await;
                // A turn that starts after an idle beat is told at once: Gateway sleeps by the last report.
                tokio::select! {
                    _ = tokio::time::sleep(cloud::HEARTBEAT) => {}
                    _ = server.hub.beat_now() => {}
                }
            }
        })
    });

    // A cloud machine tells Gateway when its agent first acts on a thread, to time the start. A server without
    // `cloud.json` sends nothing; the app's own service never does.
    if local.is_none() {
        let sources = cloud::Sources {
            cloud: paths.cloud(),
            credentials: paths.credentials(),
            memory_events: cloud::MEMORY_EVENTS.into(),
            vmstat: cloud::VMSTAT.into(),
        };
        let runtime = tokio::runtime::Handle::current();
        workbench.set_first_action(Arc::new(move |_thread: &str| {
            runtime.spawn_boxed(cloud::first_action(sources.clone()));
        }));
    }

    // A cloud machine's own setup at boot: the repository `cloud.json` names, cloned with no app connected.
    // A server without `cloud.json` looks for one, as the line out does; the app's own service never sets up.
    let setup = local.is_none().then(|| {
        let sources = cloud::Sources {
            cloud: paths.cloud(),
            credentials: paths.credentials(),
            memory_events: cloud::MEMORY_EVENTS.into(),
            vmstat: cloud::VMSTAT.into(),
        };
        nexus_task::spawn(cloud::begin_setup(server.clone(), host.clone(), sources, paths.setup()))
    });

    // A cloud session's `git push` and `gh`: git's helper points at this binary, and the agents' token stays in
    // memory. A machine whose `cloud.json` has no push grant does nothing; the app's own service never does.
    let pushing = history_inputs.as_ref().map(|(_, secrets)| {
        (
            nexus_task::spawn(git_push::begin(paths.clone())),
            nexus_task::spawn(git_push::keep_token(paths.clone(), secrets.clone())),
        )
    });

    // A cloud machine's session history, sent to Gateway so the apps read it while the machine sleeps. A
    // server without `cloud.json` looks for one, as the setup does; the app's own service never sends it.
    let history = history_inputs.map(|(files, secrets)| {
        nexus_task::spawn(cloud_history::begin(
            log,
            paths.cloud(),
            paths.credentials(),
            home,
            files,
            secrets,
        ))
    });

    // A cloud machine's outputs folder, copied to Nexus as files appear, so the person downloads them later.
    let outputs = host.upload_secrets().map(|secrets| {
        nexus_task::spawn(outputs::begin(
            paths.cloud(),
            paths.credentials(),
            paths.dir.join("outputs.json"),
            secrets,
        ))
    });

    // A cloud machine's line out to Gateway. A server without `cloud.json` looks for one every 2 seconds: the cloud provider may write
    // the file after the host starts, and the app waits only 30 seconds for the machine to come online.
    let line_out = local.is_none().then(|| {
        // A paired server dials out as a cloud machine does, and does nothing else a cloud machine does.
        let paired = paths.paired();
        let sources = relay::Sources {
            cloud: if paired.exists() { paired } else { paths.cloud() },
            credentials: paths.credentials(),
        };
        nexus_task::spawn(relay::run(server.clone(), sources, stop.clone()))
    });

    // Session sync, on a server behind its switch. The app's own service syncs as the app's computer, with the device
    // key the app hands it while the app's own sync would run ([`local_sync`]): the worker asks for it on each pass.
    let syncing = match (&local, session_sync::enabled(), host.client()) {
        (Some(_), _, _) => {
            host.local_sync().keys_at(paths.session_sync_keys());
            Some((None, workbench.clone()))
        }
        (None, false, _) => None,
        (None, true, None) => {
            eprintln!("{}", session_sync::NOT_SIGNED_IN);
            None
        }
        (None, true, Some(_)) => {
            // A wake writes a fresh token: each pass takes the host's sign-in again, so sync follows it.
            let fresh_host = host.clone();
            let watcher = nexus_task::spawn(host.sync().watch(
                move || fresh_host.client(),
                paths.clone(),
                host.scope(),
                stop.clone(),
            ));
            Some((Some(watcher), workbench.clone()))
        }
    }
    .map(|(watcher, worker)| {
        let computer = server.clone();
        let worker = nexus_task::spawn(async move {
            tokio::join!(
                worker.run_session_sync_until_shutdown(),
                computer.api.run_computer_control_until_shutdown()
            );
        });
        (watcher, worker)
    });

    let idle =
        local.map(|options| nexus_task::spawn(local::exit_when_idle(server.clone(), options.idle_exit, quit.clone())));

    let _ = stop.wait_for(|stopped| *stopped).await;
    let _ = accept.await;
    upkeep.abort();
    if let Some(heartbeat) = heartbeat {
        heartbeat.abort();
    }
    if let Some(line_out) = line_out {
        line_out.abort();
    }
    if let Some(history) = history {
        history.abort();
    }
    if let Some(outputs) = outputs {
        outputs.abort();
    }
    if let Some(setup) = setup {
        setup.abort();
    }
    if let Some((configuring, tokens)) = pushing {
        configuring.abort();
        tokens.abort();
    }
    if let Some(idle) = idle {
        idle.abort();
    }
    // The sessions it cuts say what happened: on a cloud machine the machine stopped (it sleeps or restarts), not Nexus.
    if on_cloud {
        workbench.shutdown_machine().await;
    } else {
        workbench.shutdown().await;
    }
    drop(credential_recorder);
    if let Some(shells) = shells {
        // Nothing an app left open outlives the host.
        if let Err(error) = nexus_task::spawn_blocking(move || shells.close_all()).await {
            eprintln!("nexus-host: closing shells: {error}");
        }
    }
    if let Some(relay) = relay {
        relay.close();
    }
    if let Some((watcher, worker)) = syncing {
        if let Some(watcher) = watcher {
            watcher.abort();
        }
        // The workbench's shutdown stopped the worker; an upload in flight stays staged for the next start.
        let _ = worker.await;
    }
    match listening {
        Listening::Socket(socket) => {
            let _ = std::fs::remove_file(socket);
        }
        Listening::Port(_) => {
            let _ = std::fs::remove_file(paths.port());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(token: &str, org: Option<&str>) -> Credentials {
        Credentials {
            gateway: "https://gateway.invalid".into(),
            token: token.into(),
            org: org.map(String::from),
            label: "box".into(),
        }
    }

    fn test_server(host: Arc<HeadlessHost>, dir: &std::path::Path) -> Server {
        let workbench =
            nexus_workbench::Workbench::new(Store::in_memory().expect("store"), host.clone(), Config::default())
                .expect("workbench");
        Server {
            api: Api::new(
                workbench,
                Arc::new(HeadlessMachine {
                    home: dir.to_path_buf(),
                    host: host.clone(),
                }),
            ),
            hub: Hub::new(),
            token: "test".into(),
            info: HostInfo {
                version: "test".into(),
                protocol: PROTOCOL,
                machine: "test".into(),
                org: None,
                features: Vec::new(),
            },
            local: None,
            provision: None,
            shells: None,
            runners: None,
            tools_host: None,
        }
    }

    /// `serve` gives a server its credentials file to follow, and never the app's own service.
    #[test]
    fn a_server_follows_its_credentials_file_and_the_app_service_does_not() {
        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("host folder");
        let paths = Paths::at(dir.path().join("host"));
        paths.create().expect("host paths");
        let old = saved(OLD, Some("acme"));
        old.save(&paths.credentials()).expect("credentials");
        let host = build_host(
            &Mode::Server,
            Some(&old),
            &paths,
            Hub::new(),
            Shell::sh(),
            nexus_workbench::provider::LocalProvidersOptIn::Disabled,
        );
        saved(FRESH, None)
            .save(&paths.credentials())
            .expect("fresh credentials");
        assert!(host.reload_credentials());
        assert_eq!(host.token().as_deref(), Some(FRESH));
        assert_eq!(
            host.scope(),
            "https://gateway.invalid|acme",
            "the scope never changes on a reload"
        );
        // Every call reads the file first, so a launch or a heartbeat need not be the thing that notices.
        saved("nx_newer_machine_token", None)
            .save(&paths.credentials())
            .expect("newer credentials");
        assert!(host.client().is_some());
        assert_eq!(host.token().as_deref(), Some("nx_newer_machine_token"));

        let local = Mode::Local(local::Options {
            data: "data".into(),
            socket: "socket".into(),
            worktrees: None,
            reviews: None,
            idle_exit: local::IDLE_EXIT,
            app_program: None,
        });
        let app = build_host(
            &local,
            None,
            &paths,
            Hub::new(),
            Shell::sh(),
            nexus_workbench::provider::LocalProvidersOptIn::Disabled,
        );
        assert!(!app.reload_credentials(), "the app's own service follows no file");
        assert_eq!(app.token(), None);
    }

    /// The heartbeat notices a wake's fresh token, so the next launch and upload use it without waiting for a start.
    #[tokio::test]
    async fn the_heartbeat_signs_in_again_from_the_credentials_file() {
        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("host folder");
        let paths = Paths::at(dir.path().join("host"));
        paths.create().expect("host paths");
        let old = saved(OLD, Some("acme"));
        old.save(&paths.credentials()).expect("credentials");
        let host = build_host(
            &Mode::Server,
            Some(&old),
            &paths,
            Hub::new(),
            Shell::sh(),
            nexus_workbench::provider::LocalProvidersOptIn::Disabled,
        );
        let sources = cloud::Sources {
            // No cloud machine: the beat itself sends nothing, and the reload before it is the point.
            cloud: dir.path().join("no-cloud.json"),
            credentials: paths.credentials(),
            memory_events: dir.path().join("memory.events"),
            vmstat: dir.path().join("vmstat"),
        };
        let server = test_server(host.clone(), dir.path());
        saved(FRESH, None)
            .save(&paths.credentials())
            .expect("fresh credentials");
        beat_once(&host, &server, &sources).await;
        assert_eq!(host.token().as_deref(), Some(FRESH));
    }

    /// A standalone host reads no Settings, so its subsessions stop at its own ceiling, spend included. The app's
    /// service follows the app: no limit until the person sets one.
    #[test]
    fn a_server_host_keeps_a_ceiling_and_the_app_service_follows_the_app() {
        use nexus_workbench::event::SessionAgent;
        let local = Mode::Local(local::Options {
            data: "data".into(),
            socket: "socket".into(),
            worktrees: None,
            reviews: None,
            idle_exit: local::IDLE_EXIT,
            app_program: None,
        });
        assert_eq!(
            subsession_config(&local, None).orchestration,
            nexus_workbench::Limits::loop_guard()
        );
        let saved: nexus_desktop_core::settings::Settings =
            serde_json::from_str(r#"{"subsessionAgents":{"antigravity":false,"codex":false}}"#)
                .expect("saved subsession switches");
        let set = nexus_workbench::Subsessions {
            watch_notice_limit: nexus_workbench::WatchNoticeLimit::try_from(Some(25)).expect("valid cap"),
            limits: nexus_workbench::Limits {
                max_starts: Some(3),
                ..Default::default()
            },
            ..saved.subsessions()
        };
        let service = subsession_config(&local, Some(set));
        assert_eq!(service.orchestration, set.limits);
        assert_eq!(service.watch_notice_limit, set.watch_notice_limit);
        assert!(!service.subsession_agents.allows(SessionAgent::Antigravity));
        assert!(!service.subsession_agents.allows(SessionAgent::Codex));
        assert!(service.subsession_agents.allows(SessionAgent::Claude));

        let server = subsession_config(&Mode::Server, Some(set));
        assert!(server.subsessions);
        assert_eq!(server.orchestration, SERVER_LIMITS);
        assert_eq!(server.watch_notice_limit, nexus_workbench::WatchNoticeLimit::UNLIMITED);
        assert_eq!(server.subsession_agents, nexus_workbench::SubsessionAgents::default());
    }
}

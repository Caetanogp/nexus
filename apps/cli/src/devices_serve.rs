//! `nexus devices serve`: a computer with the CLI and no desktop app answers the phone the way the desktop app does.
//! It publishes this computer's signed presence, takes the phone's sealed requests (projects, branches, agents and
//! models, start, settings, changes) and starts a phone's session headless, through the workbench engine. It syncs
//! that session like any, and takes Send, Stop and the approvals for it.
//!
//! The protocol is the desktop's, unchanged: `nexus_workbench::computer` owns identity, admission and execution, and
//! `GatewayBackend` the crypto. This process opens its own store in the CLI's config folder (`computer/`), so
//! `nexus claude` runs keep theirs. It shares their device key and inbox: it claims only its own sessions' commands
//! (`Host::shares_device_inbox`). The phone may start in the folders the person added with `nexus devices folders`, as
//! the desktop's are the projects the person opened. Remote control is this computer's Phone control switch
//! (`nexus devices control`). Under approvals it admits only the phones this computer granted with a connection code
//! (`nexus devices phone`, the desktop's Connect phone and Approve phone), and under Gateway's trust any of the person's
//! trusted devices, as the desktop does. When the desktop app answers the phone on this computer, the service waits.

mod host;
pub mod install;
mod phone;
#[cfg(all(test, unix))]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nexus_client::e2e::DeviceKey;
use nexus_client::{Client, ClientOptions};
use nexus_workbench::api::Api;
use nexus_workbench::computer::ClientTransport as _;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::session_sync::control_loop::{cli_control_in, set_granted_control};
use nexus_workbench::session_sync::{Backend as _, GatewayBackend, KeyStore};
use nexus_workbench::store::{Reader, Store};
use nexus_workbench::{Config, Workbench};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::cli::Cmd;
use crate::error::{CliError, Result, usage};
use crate::style::Style;

pub use host::{ServeHost, ServeMachine, agent_env};
pub use phone::phone_command;

/// The service's store, in [`dir`].
const STORE_FILE: &str = nexus_workbench::session_sync::control_records::SERVE_STORE_FILE;
/// The desktop app's store, in its data folder.
const DESKTOP_STORE: &str = "workbench.sqlite3";
/// How often the service asks Gateway whether the desktop app answers the phone here.
const DESKTOP_CHECK: Duration = Duration::from_secs(15);

/// The service's folder in the CLI's config folder: its store, its lock (`run/`) and its log.
pub fn dir(ctx: &crate::Context) -> PathBuf {
    nexus_workbench::session_sync::control_records::serve_dir(&crate::session_log::dir(ctx))
}

fn home(ctx: &crate::Context) -> PathBuf {
    nexus_client::config::home_dir(&ctx.env_fn())
}

/// Where the service keeps and reads things.
pub struct Places {
    /// [`dir`].
    pub dir: PathBuf,
    /// The CLI's session log: it keeps the Phone control switch.
    pub log: PathBuf,
    pub keys: PathBuf,
    pub home: PathBuf,
    /// The desktop app's store on this computer, when it has one.
    pub desktop: Option<PathBuf>,
    /// Whether the mailbox loops run beside the link (`NEXUS_LEGACY_MAILBOX`), as the CLI's environment says.
    pub legacy_mailbox: bool,
}

impl Places {
    pub fn of(ctx: &crate::Context) -> Places {
        let home = home(ctx);
        let desktop =
            nexus_workbench::accounts::desktop_data_dir(Some(&home), &|name| ctx.var(name).map(PathBuf::from))
                .map(|data| data.join(DESKTOP_STORE))
                .filter(|path| path.is_file());
        Places {
            dir: dir(ctx),
            log: crate::session_log::log_path(ctx),
            keys: crate::session_log::keys_path(ctx),
            home,
            desktop,
            legacy_mailbox: nexus_workbench::device_link::legacy_mailbox(&|name| ctx.var(name)),
        }
    }

    pub fn store(&self) -> PathBuf {
        self.dir.join(STORE_FILE)
    }
}

/// Whether a service holds the store's lock now. The probe takes a shared lock for an instant.
pub fn running(dir: &Path) -> bool {
    let Ok(file) = std::fs::File::open(dir.join("run").join("workbench.lock")) else {
        return false;
    };
    match file.try_lock_shared() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => false,
    }
}

/// The folders the phone may start in.
fn folders(store: &Path) -> Vec<nexus_workbench::event::Project> {
    if !store.is_file() {
        return Vec::new();
    }
    Store::open(store)
        .and_then(|store| store.projects())
        .map(|projects| projects.into_iter().filter(|project| !project.archived).collect())
        .unwrap_or_default()
}

/// Where the service stands on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub installed: bool,
    pub running: bool,
    pub folders: usize,
}

impl Status {
    pub fn of(ctx: &crate::Context) -> Status {
        let dir = dir(ctx);
        Status {
            installed: install::Manager::here().is_some_and(|manager| install::installed(manager, &home(ctx))),
            running: running(&dir),
            folders: folders(&dir.join(STORE_FILE)).len(),
        }
    }

    pub fn json(self) -> Value {
        json!({ "installed": self.installed, "running": self.running, "folders": self.folders })
    }

    /// One line for `nexus devices` and `nexus devices control`, and a second when it has no folder.
    pub fn lines(self, style: &Style) -> Vec<String> {
        let mut lines = vec![match (self.running, self.installed) {
            (true, _) => format!(
                "{} This computer answers your phone: `nexus devices serve` is running.",
                style.ok
            ),
            (false, true) => format!(
                "{} `nexus devices serve` starts at login, and it is not running now.",
                style.info
            ),
            (false, false) => style.dim(
                "To start sessions here from your phone, run `nexus devices serve`, or `nexus devices serve --install` to start it at login.",
            ),
        }];
        if (self.running || self.installed) && self.folders == 0 {
            lines.push(style.dim(
                "It has no folders yet. Run `nexus devices folders add <folder>` so your phone can start sessions there.",
            ));
        }
        lines
    }
}

/// The line `nexus auth login` may print under Gateway's trust. It suggests the service and installs nothing.
pub fn sign_in_hint(ctx: &crate::Context, style: &Style) -> Option<String> {
    let status = Status::of(ctx);
    (!status.installed && !status.running)
        .then(|| style.dim("To start sessions on this computer from your phone, run `nexus devices serve --install`."))
}

/// The desktop app's computer on this machine: the id its presence names, from its store.
pub fn desktop_computer(store: &Path) -> Option<String> {
    let db = rusqlite::Connection::open_with_flags(
        store,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    db.query_row("select computer_id from computer_identity where id=1", [], |row| {
        row.get(0)
    })
    .ok()
}

/// Whether Gateway's verified presences (`ClientTransport::computers`) show `desktop` awake with phone control on.
pub fn desktop_serves(computers: &Value, desktop: &str, now: i64) -> bool {
    computers["computers"].as_array().into_iter().flatten().any(|presence| {
        presence["computerId"].as_str() == Some(desktop)
            && presence["enabled"].as_bool() == Some(true)
            && presence["expiresAt"].as_i64().is_some_and(|expires| expires > now)
    })
}

/// Asks once whether the desktop app answers the phone here. None: Gateway did not say, so nothing changes.
async fn desktop_check(host: &ServeHost, places: &Places) -> Option<bool> {
    let desktop = places.desktop.as_deref();
    // Without the mailbox the desktop's record no longer expires: its link host's lock says whether it runs.
    if !places.legacy_mailbox {
        return Some(desktop.is_some_and(nexus_workbench::device_link::host_running));
    }
    let Some(desktop) = desktop.and_then(desktop_computer) else {
        return Some(false);
    };
    let computers = tokio::time::timeout(Duration::from_secs(10), host.backend().computers())
        .await
        .ok()?
        .ok()?;
    Some(desktop_serves(&computers, &desktop, nexus_workbench::now_ms()))
}

/// What the service says when the desktop app starts or stops answering the phone.
const YIELDS: &str = "The Nexus desktop app answers your phone on this computer, so this service waits.";
const RESUMES: &str = "The desktop app no longer answers your phone here, so this service does again.";

/// The workbench of a running service.
pub struct Serving {
    pub workbench: Workbench,
    pub api: Api,
    pub host: Arc<ServeHost>,
    reader: Reader,
}

fn client(gateway: &str, token: &str) -> Client {
    Client::new(ClientOptions {
        api_key: Some(token.to_string()),
        client: Some(format!("cli/{}", crate::VERSION)),
        ..ClientOptions::new(gateway)
    })
}

/// This person's backend, as a `nexus claude` run connects it, with the session keys in `keys`.
pub async fn backend(
    gateway: &str,
    token: &str,
    device: DeviceKey,
    keys: &Path,
) -> std::result::Result<GatewayBackend, String> {
    let client = client(gateway, token);
    let whoami = client
        .get("/v1/auth/whoami")
        .await
        .map_err(|_| "Nexus Gateway did not say who you are.".to_string())?;
    let tenant = whoami.get("tenantId").and_then(Value::as_str).unwrap_or_default();
    let scope = crate::session_log::scope(gateway, tenant);
    let keys = Arc::new(KeyStore::open(keys)?);
    GatewayBackend::connect(client, scope, device, keys, true).await
}

/// Connects this person's backend, as a `nexus claude` run does, and makes the service's host.
async fn connect(
    gateway: &str,
    token: &str,
    device: DeviceKey,
    places: &Places,
    ctx: &crate::Context,
) -> std::result::Result<ServeHost, String> {
    let backend = backend(gateway, token, device, &places.keys).await?;
    let client = client(gateway, token);
    Ok(ServeHost::new(
        Arc::new(backend),
        client,
        gateway,
        token,
        agent_env(&ctx.env),
        places.dir.clone(),
    ))
}

/// The service's workbench settings.
fn config(host: &ServeHost, places: &Places) -> Config {
    Config {
        scope: host.backend().identity().scope.clone(),
        worktrees: Some(places.home.join("nexus-worktrees")),
        attachments: Some(places.dir.join("attachments")),
        // No app tools reach its agents, so they start no subsessions. It runs unattended: none is offered.
        subsessions: false,
        // A phone connects with a signed decision, and its approval grants it this computer (`phone.rs`).
        remote_pairing_preview: true,
        legacy_mailbox: places.legacy_mailbox,
        ..Config::default()
    }
}

/// Opens the service's store and workbench over `host`, named `name` in the phone's list.
pub async fn open(host: ServeHost, places: &Places, name: &str) -> std::result::Result<Serving, String> {
    std::fs::create_dir_all(&places.dir)
        .map_err(|error| format!("Could not open {}: {error}", places.dir.display()))?;
    let store = Store::open(&places.store())?;
    let reader = store.reader();
    let host = Arc::new(host);
    let workbench = Workbench::new(store, host.clone(), config(&host, places))?;
    let machine = Arc::new(ServeMachine {
        home: places.home.clone(),
        host: host.clone(),
    });
    let api = Api::new(workbench.clone(), machine);
    api.computer_name_set(name.to_string()).await?;
    Ok(Serving {
        workbench,
        api,
        host,
        reader,
    })
}

/// The service's store and workbench beside a running service, for `nexus devices phone`: it recovers nothing and
/// starts no agent (`Workbench::attach`).
pub fn attach(host: ServeHost, places: &Places) -> std::result::Result<Api, String> {
    std::fs::create_dir_all(&places.dir)
        .map_err(|error| format!("Could not open {}: {error}", places.dir.display()))?;
    let host = Arc::new(host);
    let workbench = Workbench::attach(Store::open(&places.store())?, host.clone(), config(&host, places))?;
    let machine = Arc::new(ServeMachine {
        home: places.home.clone(),
        host,
    });
    Ok(Api::new(workbench, machine))
}

/// The service's Remote control follows the CLI's Phone control switch (`nexus devices control`), under the trust the
/// engine follows. Under approvals it stays scoped to the phones this computer granted (`nexus devices phone`). It
/// follows the person's answer to "Enable Remote control on this computer?" kept beside the switch too, and the
/// same-network switch (`nexus devices control same-network`).
fn follow_switch(places: &Places, host: &ServeHost, ours: &Store) -> std::result::Result<(), String> {
    use nexus_workbench::device_link::{same_network_in, set_same_network_in};
    let backend = host.backend();
    let (identity, trust) = (backend.identity(), backend.device_trust());
    let log = Store::open(&places.log)?;
    nexus_workbench::device_link::consent_answer::follow(&log, ours, identity)?;
    let same_network = same_network_in(&log);
    if same_network_in(ours) != same_network {
        set_same_network_in(ours, same_network)?;
    }
    let wanted = cli_control_in(&log, identity, trust)?;
    set_granted_control(ours, identity, trust, wanted)
}

/// The line for a session the phone started, with how to open it here.
fn started_line(serving: &Serving, id: &str) -> Option<String> {
    let record = serving.reader.thread(id).ok().flatten()?;
    let summary = &record.summary;
    let folder = summary
        .worktree
        .as_ref()
        .map(|worktree| worktree.path.clone())
        .or_else(|| {
            serving
                .workbench
                .project(&summary.project_id)
                .ok()
                .map(|project| project.path)
        })?;
    let open = match summary.agent {
        SessionAgent::Claude if !record.native_id.is_empty() => {
            format!(
                " To open it here once its turn ends: cd {folder} && nexus claude --resume {}",
                record.native_id
            )
        }
        SessionAgent::Codex if !record.native_id.is_empty() => {
            format!(
                " To open it here once its turn ends: cd {folder} && nexus codex resume {}",
                record.native_id
            )
        }
        _ => String::new(),
    };
    Some(format!(
        "Your phone started a {} session in {folder}.{open}",
        nexus_workbench::driver::label(summary.agent)
    ))
}

/// How often the service reads its device link host's state.
const LINK_CHECK: Duration = Duration::from_secs(2);

/// The line for the device link host's state.
pub fn link_line(state: &nexus_workbench::device_link::LinkState) -> String {
    format!("Remote control link: {}.", state.describe())
}

/// Runs the service until `stop` turns true, then stops its agents the way quitting the desktop app does.
pub async fn run(serving: &Serving, places: &Places, mut stop: watch::Receiver<bool>, say: &dyn Fn(&str)) {
    let (wb, host) = (&serving.workbench, &serving.host);
    let ours = match Store::open(&places.store()) {
        Ok(store) => store,
        Err(error) => return say(&error),
    };
    let _ = follow_switch(places, host, &ours);
    if desktop_check(host, places).await == Some(true) && host.set_serving(false) {
        say(YIELDS);
    }
    wb.end_lost_sessions().await;
    let switch = async {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let _ = follow_switch(places, host, &ours);
        }
    };
    let desktop = async {
        loop {
            tokio::time::sleep(DESKTOP_CHECK).await;
            if let Some(serves) = desktop_check(host, places).await
                && host.set_serving(!serves)
            {
                say(if serves { YIELDS } else { RESUMES });
            }
        }
    };
    let started = async {
        let ids = || -> HashSet<String> {
            wb.threads()
                .map(|threads| threads.into_iter().map(|thread| thread.id).collect())
                .unwrap_or_default()
        };
        let mut seen = ids();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let now = ids();
            for id in now.difference(&seen) {
                if let Some(line) = started_line(serving, id) {
                    say(&line);
                }
            }
            seen = now;
        }
    };
    let upkeep = async {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            wb.reap_idle();
        }
    };
    // Where the device link host stands (LINK.md, Reliability), each time it changes.
    let linked = async {
        let mut shown = None;
        loop {
            tokio::time::sleep(LINK_CHECK).await;
            let now = wb.link_state();
            if shown.as_ref() != Some(&now) {
                say(&link_line(&now));
                shown = Some(now);
            }
        }
    };
    let loops = async {
        tokio::join!(
            wb.run_session_sync_until_shutdown(),
            serving.api.run_computer_control_until_shutdown(),
            switch,
            desktop,
            started,
            upkeep,
            linked
        )
    };
    tokio::select! {
        _ = stop.wait_for(|stopped| *stopped) => {}
        _ = loops => {}
    }
    wb.shutdown().await;
}

/// Ctrl-C, or the service manager's stop.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{Signal, SignalKind, signal};
        async fn wait(signal: Option<Signal>) {
            match signal {
                Some(mut signal) => {
                    signal.recv().await;
                }
                None => std::future::pending::<()>().await,
            }
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = wait(signal(SignalKind::terminate()).ok()) => {}
            _ = wait(signal(SignalKind::hangup()).ok()) => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// `nexus devices serve [--install|--uninstall]`.
pub fn serve_command(cmd: &Cmd) -> Result<i32> {
    let switch = |name: &str| cmd.has(name) || cmd.flag(name).is_some();
    match (switch("install"), switch("uninstall")) {
        (true, true) => usage("Use --install or --uninstall, not both.", None),
        (true, false) => install_command(cmd),
        (false, true) => uninstall_command(cmd),
        (false, false) => serve(cmd),
    }
}

/// What `nexus devices serve` needs before it starts: a person's sign-in, session sync and this computer's key.
fn ready(cmd: &Cmd) -> Result<(String, DeviceKey)> {
    let ctx = cmd.ctx;
    let Some(token) = cmd.config.api_key.clone() else {
        return Err(CliError::hint(
            "You are not signed in to Nexus.",
            format!("Run `nexus auth login --url {}` first.", cmd.config.url),
        )
        .into());
    };
    if !crate::session_log::enabled(ctx) {
        return Err(CliError::hint(
            "Your phone reaches this computer through session sync, and it is off here.",
            format!("Unset {}=0 to turn it on.", crate::session_log::SWITCH),
        )
        .into());
    }
    if !crate::session_log::allow_local_cache() {
        return Err(CliError::new(
            "Your organization keeps nothing on this computer (AllowLocalCache), so your phone cannot start sessions here.",
        )
        .into());
    }
    let whoami = cmd.core.get("/v1/auth/whoami")?;
    if crate::this_computer::person_of(&whoami).is_none() {
        return Err(CliError::hint(
            "Your phone reaches a person's computer, and this sign-in is not a person's.",
            "Run `nexus login` as yourself.",
        )
        .into());
    }
    let say = |line: &str| ctx.io.err(&cmd.style.dim(line));
    let device = match crate::device_key::stored(ctx, &cmd.config.url)? {
        Some(device) => Some(device),
        None => match crate::this_computer::for_run(ctx, &cmd.config.url, &token, &say) {
            Some(device) => Some(device),
            None => offer_first_device(cmd)?,
        },
    };
    let Some(device) = device else {
        return Err(CliError::hint(
            "This computer has no device key, so your phone cannot reach it.",
            "Run `nexus devices pair`.",
        )
        .into());
    };
    Ok((token, device))
}

/// No key, under approvals, and the person has no trusted or revoked device: offer to make this computer their first
/// device, as `nexus devices pair` would, instead of stopping. Only a person at the terminal is asked, and only a yes
/// registers: end of input or a read error is a no. None when it is not the first device, or the answer is no.
fn offer_first_device(cmd: &Cmd) -> Result<Option<DeviceKey>> {
    let ctx = cmd.ctx;
    if !ctx.interactive || cmd.json {
        return Ok(None);
    }
    let directory = cmd.core.get("/v1/devices")?;
    if !crate::this_computer::is_first_device(&directory) {
        return Ok(None);
    }
    let question = "This computer is not paired, and you have no trusted device yet. Make it your first trusted device now? [Y/n] ";
    if !ctx.io.write(question) {
        cmd.out(question);
    }
    let answer = ctx.io.read_line().map(|line| line.trim().to_lowercase());
    if !matches!(answer.as_deref(), Some("" | "y" | "yes")) {
        return Ok(None);
    }
    let gateway = &cmd.config.url;
    let outcome =
        crate::this_computer::pair_first_device(&cmd.core, ctx, gateway, &crate::devices::device_name(ctx), &directory);
    crate::this_computer::note(ctx, gateway, &outcome);
    if outcome.is_ok()
        && let Some(line) = crate::this_computer::sign_in_line(cmd.style, &outcome, false)
    {
        cmd.out(line);
    }
    Ok(outcome?.key)
}

fn serve(cmd: &Cmd) -> Result<i32> {
    let ctx = cmd.ctx;
    let style = cmd.style;
    let (token, device) = ready(cmd)?;
    let places = Places::of(ctx);
    std::fs::create_dir_all(&places.dir)
        .map_err(|error| CliError::new(format!("Could not open {}: {error}", places.dir.display())))?;
    let _owner = nexus_workbench::owner::StoreOwner::take(&places.dir).map_err(|error| {
        if error.starts_with("Another Nexus app") {
            CliError::hint(
                "`nexus devices serve` already runs on this computer.",
                "`nexus devices control` says where it stands.",
            )
        } else {
            CliError::new(error)
        }
    })?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| CliError::new(format!("Could not start: {error}")))?;
    let gateway = cmd.config.url.clone();
    let name = crate::devices::device_name(ctx);
    runtime.block_on(async {
        let host = connect(&gateway, &token, device, &places, ctx).await.map_err(CliError::new)?;
        let serving = open(host, &places, &name).await.map_err(CliError::new)?;
        let info = serving.api.computer_info().await.map_err(CliError::new)?;
        if !info.available {
            serving.workbench.shutdown().await;
            return Err(CliError::hint(
                "This computer is not a trusted device, so your phone cannot reach it.",
                "Run `nexus devices pair`.",
            )
            .into());
        }
        if ctx.interactive && desktop_check(&serving.host, &places).await == Some(true) {
            serving.workbench.shutdown().await;
            return Err(CliError::hint(
                "The Nexus desktop app answers your phone on this computer, so this service does not start.",
                "Quit the desktop app or turn off its Remote control (Settings › Devices), then run it again.",
            )
            .into());
        }
        // "Enable Remote control on this computer?": asked here on a terminal, and only said how to answer elsewhere.
        let log = Store::open(&places.log).map_err(CliError::new)?;
        let how = crate::remote_control::How::of(ctx, cmd.json, false);
        let note = |line: &str| cmd.out(style.dim(line));
        let backend = serving.host.backend().as_ref();
        if let Err(error) = crate::remote_control::settle(ctx, cmd.config, &log, backend, how, &note).await {
            note(&error);
        }
        cmd.out(format!(
            "{} Your phone can start sessions on this computer, \"{}\", while this runs. Ctrl-C stops it.",
            style.ok, info.name
        ));
        let count = folders(&places.store()).len();
        if count == 0 {
            cmd.out(style.dim(
                "It has no folders yet. Run `nexus devices folders add <folder>` so your phone can start sessions there.",
            ));
        } else {
            cmd.out(style.dim(&format!(
                "{count} folder{} (`nexus devices folders`). Phone control: `nexus devices control`.",
                if count == 1 { "" } else { "s" }
            )));
        }
        let (stop, stopping) = watch::channel(false);
        tokio::spawn(async move {
            stopped().await;
            let _ = stop.send(true);
        });
        let say = |line: &str| cmd.out(line);
        run(&serving, &places, stopping, &say).await;
        Ok(0)
    })
}

/// The service file's variables: the CLI's config file, so the service signs in as the person who installed it, and
/// the agents' empty-CLI-config switch when it is set.
fn service_env(ctx: &crate::Context) -> Vec<(&'static str, String)> {
    let mut env = vec![(
        nexus_credentials::machine_key::CLI_CONFIG_ENV,
        ctx.config_path.to_string_lossy().into_owned(),
    )];
    if let Some(store) = ctx.var(crate::device_key::STORE_VARIABLE) {
        env.push((crate::device_key::STORE_VARIABLE, store));
    }
    // A switch set where the service is installed reaches the service too.
    let flag = nexus_workbench::agent_cli_config::HOST_FLAG;
    if let Some(on) = ctx.var(flag) {
        env.push((flag, on));
    }
    env
}

/// Writes the service file under `home` and answers its path. Starts nothing.
pub fn write_service(
    ctx: &crate::Context,
    manager: install::Manager,
    home: &Path,
    program: &Path,
) -> std::io::Result<PathBuf> {
    let log = dir(ctx).join("serve.log");
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    install::write(
        manager,
        home,
        &install::Service {
            program,
            env: service_env(ctx),
            log: &log,
        },
    )
}

fn install_command(cmd: &Cmd) -> Result<i32> {
    let ctx = cmd.ctx;
    let Some(manager) = install::Manager::here() else {
        return Err(CliError::hint(
            "Starting at login is for macOS and Linux, so nothing was installed.",
            "Run `nexus devices serve` in a terminal, or start it with Task Scheduler.",
        )
        .into());
    };
    // The service needs what a run needs: checked now, so it does not fail at every login.
    ready(cmd)?;
    let program = ctx
        .exe_path
        .clone()
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| CliError::new("Could not find this nexus binary."))?;
    let path = write_service(ctx, manager, &home(ctx), &program)
        .map_err(|error| CliError::new(format!("Could not write the service file: {error}")))?;
    install::start(manager, &path).map_err(CliError::new)?;
    if cmd.json {
        return Ok(cmd.print(&json!({ "installed": true, "path": path, "status": Status::of(ctx).json() })));
    }
    cmd.out(format!(
        "{} `nexus devices serve` starts at login from now on, and it runs now.",
        cmd.style.ok
    ));
    cmd.out(cmd.style.dim(&format!(
        "{} · log: {} · `nexus devices serve --uninstall` stops it.",
        path.display(),
        dir(ctx).join("serve.log").display()
    )));
    if folders(&dir(ctx).join(STORE_FILE)).is_empty() {
        cmd.out(cmd.style.dim(
            "It has no folders yet. Run `nexus devices folders add <folder>` so your phone can start sessions there.",
        ));
    }
    Ok(0)
}

fn uninstall_command(cmd: &Cmd) -> Result<i32> {
    let ctx = cmd.ctx;
    let Some(manager) = install::Manager::here() else {
        return Err(CliError::new("Nothing to uninstall: starting at login is for macOS and Linux.").into());
    };
    let path = manager.path(&home(ctx));
    let was = path.is_file();
    if was {
        let _ = install::stop(manager);
        std::fs::remove_file(&path)
            .map_err(|error| CliError::new(format!("Could not remove {}: {error}", path.display())))?;
    }
    if cmd.json {
        return Ok(cmd.print(&json!({ "installed": false, "removed": was, "path": path })));
    }
    if was {
        cmd.out(format!(
            "{} `nexus devices serve` no longer starts at login, and it stopped.",
            cmd.style.ok
        ));
    } else {
        cmd.out(format!("{} `nexus devices serve` was not installed.", cmd.style.info));
    }
    Ok(0)
}

/// `nexus devices folders [add|remove] [folder]`: the folders the phone may start sessions in.
pub fn folders_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let ctx = cmd.ctx;
    let style = cmd.style;
    let places = Places::of(ctx);
    let open = || -> Result<Store> {
        std::fs::create_dir_all(&places.dir)
            .map_err(|error| CliError::new(format!("Could not open {}: {error}", places.dir.display())))?;
        Store::open(&places.store()).map_err(|error| CliError::new(error).into())
    };
    let folder = |given: Option<&String>| -> Result<PathBuf> {
        let path = given.map_or_else(|| ctx.cwd.clone(), |given| ctx.cwd.join(given));
        std::fs::canonicalize(&path)
            .ok()
            .filter(|path| path.is_dir())
            .ok_or_else(|| CliError::new(format!("{} is not a folder.", path.display())).into())
    };
    match args.get(1).map(String::as_str) {
        None | Some("list") => {
            let listed = folders(&places.store());
            if cmd.json {
                let listed: Vec<Value> = listed
                    .iter()
                    .map(|project| json!({ "id": project.id, "name": project.name, "path": project.path }))
                    .collect();
                return Ok(cmd.print(&json!({ "folders": listed })));
            }
            if listed.is_empty() {
                cmd.out(format!(
                    "{} No folders yet. Run {} in a folder your phone may start sessions in.",
                    style.info,
                    style.cyan("nexus devices folders add")
                ));
                return Ok(0);
            }
            for project in &listed {
                cmd.out(format!("{}  {}", project.name, style.dim(&project.path)));
            }
            Ok(0)
        }
        Some("add") => {
            let path = folder(args.get(2))?;
            let project = open()?
                .add_project(&path, nexus_workbench::now_ms())
                .map_err(CliError::new)?;
            if cmd.json {
                return Ok(cmd.print(&json!({ "id": project.id, "name": project.name, "path": project.path })));
            }
            cmd.out(format!(
                "{} Your phone can start sessions in {} while `nexus devices serve` runs.",
                style.ok, project.path
            ));
            Ok(0)
        }
        Some("remove" | "rm") => {
            let Some(given) = args.get(2) else {
                return usage(
                    "Name the folder to remove: nexus devices folders remove <folder>.",
                    Some("`nexus devices folders` lists them."),
                );
            };
            let path = folder(Some(given)).ok().map(|path| path.to_string_lossy().into_owned());
            let store = open()?;
            let found =
                store.projects().map_err(CliError::new)?.into_iter().find(|project| {
                    Some(&project.path) == path.as_ref() || &project.id == given || &project.path == given
                });
            let Some(project) = found else {
                return Err(CliError::hint(
                    format!("{given} is not one of the folders."),
                    "`nexus devices folders` lists them.",
                )
                .into());
            };
            store.remove_project(&project.id).map_err(CliError::new)?;
            if cmd.json {
                return Ok(cmd.print(&json!({ "removed": project.path })));
            }
            cmd.out(format!(
                "{} Your phone can no longer start sessions in {}.",
                style.ok, project.path
            ));
            Ok(0)
        }
        Some(other) => usage(
            format!("Unknown folders command: {other}."),
            Some(
                "Run `nexus devices folders`, `nexus devices folders add [folder]` or `nexus devices folders remove <folder>`.",
            ),
        ),
    }
}

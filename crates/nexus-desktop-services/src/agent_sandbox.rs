//! Runs local coding agents and custom ACP agents in the read sandbox from `nexus_desktop_core::agent_sandbox`.
//! The policy (what is closed, the Seatbelt profile, bubblewrap's arguments) lives there; this module applies it on
//! each system:
//!
//! - [`serve`], first in `main` after the web helpers, installs the workbench's hook ([`wrap`]) in every process of
//!   this binary (the app and its background service), keeps this process's memory from agents ([`harden`]), and
//!   runs the Windows launcher when this process is one.
//! - macOS: the agent starts under `/usr/bin/sandbox-exec -p <profile>`.
//!   A custom ACP agent that starts `sandbox-exec` itself cannot apply a second Seatbelt profile.
//! - Linux: `bwrap` masks the bus and systemd paths in `$XDG_RUNTIME_DIR` and `/run/user/<uid>` that exist at launch.
//!   It also masks configured filesystem bus sockets and `~/.dbus/session-bus`. Later sockets stay open. The launch
//!   removes the D-Bus address and activation variables. Abstract and temporary addresses without a known socket path
//!   stay reachable on the shared network namespace and trigger a warning. The sandbox isolates SysV IPC and POSIX
//!   message queues. It leaves `/dev/shm` and memfd shared for Chromium, PipeWire, and Wayland. X11 MIT-SHM can fall
//!   back to the socket. The sandbox uses a separate process namespace and `/proc` when available. It logs a warning
//!   when it shares the host's `/proc` or runs the agent without a sandbox.
//! - Windows: under this binary as a launcher ([`OUTER`]): it closes the folders to restricted processes, waits until
//!   the workbench put it in the run's Job Object, and starts itself again on a restricted token ([`INNER`]), which
//!   starts the agent. So the agent and everything it starts are in the job, and on the restricted token.
//!
//! Closing the bus stops bus notifications and keyring-backed credential helpers such as `git-credential-libsecret`
//! and `docker-credential-secretservice`. Use `GH_TOKEN` for `gh` or a file credential store for your tool.
//! Rootless Docker and Podman, display input, and localhost SSH sit outside this protection.
//!
//! The launch's probes (version, login, plan) still run on the plain command: they run no agent turn.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use nexus_desktop_core::agent_sandbox::{self as policy, Os, Plan};
use nexus_desktop_mcp::secret_request::FOLDER;
use nexus_workbench::event::{SessionAgent, SessionKind};
use nexus_workbench::process::Spawn;

use crate::paths::home;

#[cfg(all(test, target_os = "linux"))]
mod local_acp_tests;
#[cfg(all(test, target_os = "macos"))]
mod seatbelt_tests;

/// The Windows launcher's first argument: close the folders and start [`INNER`] on a restricted token.
pub const OUTER: &str = "--nexus-agent-sandbox";
/// The restricted launcher's first argument: start the agent, wait for it, exit with its code.
pub const INNER: &str = "--nexus-agent-sandbox-run";

/// The folder of the Windows sealed vault (`nexus_desktop_core::sealed_vault`).
pub fn sealed_dir() -> Option<PathBuf> {
    crate::paths::person_dir("local-data", dirs::data_local_dir)
        .map(|dir| dir.join("nexus-desktop-gpui").join("sealed"))
}

/// Where the app keeps requested secrets (`nexus_desktop_core::agent_sandbox::secrets_base`), one folder per session.
/// Without a home folder, the app's cache folder: no sandbox starts then.
pub fn secrets_dir() -> PathBuf {
    home()
        .map(|home| policy::secrets_base(&home))
        .unwrap_or_else(|| crate::paths::cache_dir().join(FOLDER))
}

// The background service can receive a different store through --data.
static SERVICE_DATA: OnceLock<PathBuf> = OnceLock::new();

pub fn service_secrets(data: &Path) -> PathBuf {
    let data = SERVICE_DATA.get_or_init(|| data.to_owned());
    remove_old_secret_files(data);
    owned_secrets_dir()
}

fn store_secrets(root: &Path) -> PathBuf {
    let data = SERVICE_DATA.get().cloned().or_else(crate::paths::data_dir);
    match data {
        Some(data) => nexus_workbench::secret_files::store_base(root, &data),
        None => root.to_owned(),
    }
}

pub fn owned_secrets_dir() -> PathBuf {
    store_secrets(&secrets_dir())
}

/// Deletes the requested secrets that earlier builds kept in the app's cache folder.
pub fn remove_old_secret_files(data: &Path) {
    // Only the default store owns the unscoped cache from earlier builds.
    if crate::paths::data_dir().as_deref() != Some(data) {
        return;
    }
    let app_cache = crate::paths::cache_dir();
    let old = app_cache.join(FOLDER);
    if old == secrets_dir() {
        return;
    }
    remove_unless_linked(app_cache.parent().unwrap_or(&app_cache), &old);
}

/// Removes `dir` with everything in it, unless `root`, `dir` or a folder between them is a link: an agent could have
/// put one there to have another folder deleted. `remove_dir_all` itself does not follow a link inside `dir`.
fn remove_unless_linked(root: &Path, dir: &Path) {
    let linked = dir
        .ancestors()
        .take_while(|folder| folder.starts_with(root))
        .find(|folder| std::fs::symlink_metadata(folder).is_ok_and(|meta| meta.file_type().is_symlink()));
    if let Some(link) = linked {
        log::warn!(
            "agent sandbox: {} is a link, so the old requested-secrets folder {} stays",
            link.display(),
            dir.display()
        );
        return;
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// This computer's plan, with `session` the launching session's secrets folder. An open folder whose link leads out
/// of its closed folder is left out, and logged once.
fn plan(home: &Path, session: Option<&Path>) -> Plan {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    #[cfg(target_os = "linux")]
    // SAFETY: geteuid reads the process identity and does not use pointers.
    let linux_uid = Some(unsafe { libc::geteuid() });
    #[cfg(not(target_os = "linux"))]
    let linux_uid = None;
    let mut plan = policy::plan(
        Os::this(),
        home,
        &env,
        sealed_dir().as_deref(),
        cfg!(target_os = "linux") && nexus_desktop_core::secrets::linux_keyring_on(),
        session,
        linux_uid,
    );
    #[cfg(target_os = "linux")]
    if let Some(address) = env("DBUS_SESSION_BUS_ADDRESS")
        && add_session_bus_paths(&mut plan, &address)
    {
        static BUS_REACHABLE: OnceLock<()> = OnceLock::new();
        log_once(&BUS_REACHABLE, || {
            "agent sandbox: the session bus has a non-path address and stays reachable inside the sandbox".into()
        });
    }
    if cfg!(unix)
        && let Some(data) = crate::paths::data_dir()
    {
        use nexus_desktop_core::{service, settings::APP_IDENTIFIER};
        plan.files
            .extend(["token", "outside-access.json"].map(|name| data.join(name)));
        let fallback = service::socket(APP_IDENTIFIER, &data, None);
        let current = service::socket_here(APP_IDENTIFIER, &data);
        if current != fallback {
            plan.files.push(current);
        }
        plan.files.push(fallback);
    }
    let (plan, dropped) = policy::without_escaping_open(&plan, &|path| path.canonicalize().ok());
    if !dropped.is_empty() {
        static ESCAPING: OnceLock<()> = OnceLock::new();
        log_once(&ESCAPING, || {
            format!(
                "agent sandbox: these open folders lead out of their closed folder through a link, so they stay closed: {dropped:?}"
            )
        });
    }
    plan
}

/// Add the filesystem sockets named by the session bus. Return whether it also has a non-path address.
#[cfg(target_os = "linux")]
fn add_session_bus_paths(plan: &mut Plan, addresses: &str) -> bool {
    use std::os::unix::fs::FileTypeExt;

    let mut non_path = false;
    for address in addresses.split(';').filter(|address| !address.is_empty()) {
        let path = address
            .strip_prefix("unix:")
            .and_then(|options| options.split(',').find_map(|option| option.strip_prefix("path=")))
            .and_then(|path| percent_encoding::percent_decode_str(path).decode_utf8().ok());
        let Some(path) = path.as_deref().map(Path::new).filter(|path| path.is_absolute()) else {
            non_path = true;
            continue;
        };
        if !plan.files.iter().any(|file| file == path)
            && path.metadata().is_ok_and(|metadata| metadata.file_type().is_socket())
        {
            plan.files.push(path.to_path_buf());
        }
    }
    non_path
}

/// Logs `message` once per process for each `key`.
fn log_once(key: &'static OnceLock<()>, message: impl FnOnce() -> String) {
    if key.set(()).is_ok() {
        log::warn!("{}", message());
    }
}

/// Create `~/.nexus` and `~/.nexus/pages` when missing so the sandbox can mount them or set their access.
/// Refuse links and non-folders at `.nexus` and at its `pages`, `bin` and `lib` entries.
fn ensure_folders(home: &Path) -> io::Result<()> {
    let nexus = home.join(".nexus");
    ensure_directory(&nexus, true)?;
    check_reopened_nexus_folders(&nexus, true)
}

pub(crate) fn check_reopened_nexus_folders(nexus: &Path, create_pages: bool) -> io::Result<()> {
    for (name, create) in [("pages", create_pages), ("bin", false), ("lib", false)] {
        ensure_directory(&nexus.join(name), create)?;
    }
    Ok(())
}

fn ensure_directory(path: &Path, create: bool) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path).or_else(|error| {
        if error.kind() != io::ErrorKind::NotFound || !create {
            return Err(error);
        }
        nexus_client::config::create_private_dir(path)?;
        std::fs::symlink_metadata(path)
    });
    match metadata {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => Ok(()),
        result => Err(io::Error::other(match result {
            Ok(metadata) if metadata.is_symlink() => {
                format!("Replace the link at {} with a folder for the sandbox.", path.display())
            }
            Ok(_) => format!("The sandbox needs a directory at {}.", path.display()),
            Err(error) => format!("The sandbox cannot prepare {}. {error}", path.display()),
        })),
    }
}

/// The workbench's hook: the sandboxed command for a local agent's `spawn`, or `None` to start it as it is.
pub fn wrap(spawn: &Spawn, agent: SessionAgent, thread: &str) -> std::io::Result<Option<Spawn>> {
    if !policy::enabled() {
        return Ok(None);
    }
    match agent.kind() {
        SessionKind::Nexus => return Ok(None),
        SessionKind::Coding(_) | SessionKind::Acp => {}
    }
    if policy::left_out(Os::this(), agent) {
        static LEFT_OUT: OnceLock<()> = OnceLock::new();
        log_once(&LEFT_OUT, || {
            format!("agent sandbox: {agent:?} keeps its own sandbox here, which cannot start inside this one")
        });
        return Ok(None);
    }
    let Some(home) = home() else {
        return Ok(None);
    };
    wrap_with(spawn, agent, thread, &home)
}

fn wrap_with(spawn: &Spawn, agent: SessionAgent, thread: &str, home: &Path) -> std::io::Result<Option<Spawn>> {
    // macOS cannot start Claude Code's own Seatbelt sandbox inside this one: with it on, Claude Code keeps only its
    // own, which then holds the same closed folders.
    let own_sandbox = agent == SessionAgent::Claude
        && Os::this() == Os::Mac
        && policy::claude_sandbox_on(&claude_settings(spawn, home));
    let tool = if own_sandbox { None } else { Some(tool()) };
    if tool.as_ref().is_some_and(Option::is_none) {
        return Ok(None);
    }
    // A sandbox applies from here on. Its folders exist first, so bubblewrap covers and binds them.
    ensure_folders(home)?;
    let session = if matches!(Os::this(), Os::Mac | Os::Linux) {
        use nexus_workbench::secret_files;

        let base = store_secrets(&policy::secrets_base(home));
        let session = match agent.kind() {
            SessionKind::Coding(_) => secret_files::prepare_session_dir(&base, thread).map(Some),
            // Custom ACP has no requested-secrets tool. Make the base so the sandbox can cover it.
            SessionKind::Acp => secret_files::prepare_base_dir(&base).map(|()| None),
            SessionKind::Nexus => Ok(None),
        };
        session.map_err(|cause| {
            std::io::Error::other(format!(
                "Nexus could not prepare the agent sandbox's secrets folder: {cause}"
            ))
        })?
    } else {
        None
    };
    let plan = plan(home, session.as_deref());
    if session.as_ref().is_some_and(|path| !plan.open.contains(path)) {
        return Err(std::io::Error::other(
            "The sandbox cannot open this session's secrets folder.",
        ));
    }
    let mut spawn = spawn.clone();
    if agent == SessionAgent::Claude {
        #[cfg(target_os = "macos")]
        let (plan, shell_only) = if own_sandbox {
            (
                with_resolved_paths(&plan),
                with_resolved_spellings(vec![policy::secrets_base(home)]),
            )
        } else {
            (plan.clone(), Vec::new())
        };
        #[cfg(not(target_os = "macos"))]
        let shell_only: Vec<PathBuf> = Vec::new();
        policy::with_claude_denies(&mut spawn.args, &plan, home, own_sandbox, &shell_only);
        if own_sandbox {
            static OWN: OnceLock<()> = OnceLock::new();
            log_once(&OWN, || {
                "agent sandbox: Claude Code keeps its own sandbox here, with the closed folders denied".to_string()
            });
            return Ok(Some(spawn));
        }
    }
    Ok(tool.flatten().map(|tool| sandboxed_with(spawn, &plan, tool)))
}

/// Claude Code's settings layers for `spawn`, from lowest to highest precedence: user (`CLAUDE_CONFIG_DIR` or
/// `~/.claude`), the project's shared and local files, the launch's inline `--settings`, and managed settings.
fn claude_settings(spawn: &Spawn, home: &Path) -> Vec<Option<serde_json::Value>> {
    let read = |path: PathBuf| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    };
    let user = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    let inline = spawn
        .args
        .iter()
        .position(|arg| arg == "--settings")
        .and_then(|at| spawn.args.get(at + 1))
        .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok());
    let project = spawn.cwd.join(".claude");
    vec![
        read(user.join("settings.json")),
        read(project.join("settings.json")),
        read(project.join("settings.local.json")),
        inline,
        read(PathBuf::from(
            "/Library/Application Support/ClaudeCode/managed-settings.json",
        )),
    ]
}

#[cfg(target_os = "macos")]
fn with_resolved_paths(plan: &Plan) -> Plan {
    let (plan, _) = policy::without_escaping_open(plan, &|path| path.canonicalize().ok());
    Plan {
        closed: with_resolved_spellings(plan.closed.clone()),
        open: with_resolved_spellings(plan.open.clone()),
        files: with_resolved_spellings(plan.files.clone()),
        runtime_dirs: with_resolved_spellings(plan.runtime_dirs.clone()),
    }
}

#[cfg(target_os = "macos")]
fn with_resolved_spellings(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    // Seatbelt matches the real path: list the resolved one too when a folder is reached through a link.
    let resolved: Vec<PathBuf> = paths
        .iter()
        .filter_map(|path| path.canonicalize().ok().filter(|real| real != path))
        .collect();
    paths.extend(resolved);
    paths
}

/// `spawn` in the sandbox for `plan`, or as it is when this system cannot sandbox here.
#[cfg(all(test, unix))]
fn sandboxed(spawn: Spawn, plan: &Plan) -> Spawn {
    match tool() {
        Some(tool) => sandboxed_with(spawn, plan, tool),
        None => spawn,
    }
}

#[cfg(target_os = "macos")]
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// What starts the sandbox here: `sandbox-exec`, or `None` (logged once) when it is missing.
#[cfg(target_os = "macos")]
fn tool() -> Option<&'static Path> {
    static MISSING: OnceLock<()> = OnceLock::new();
    if !Path::new(SANDBOX_EXEC).is_file() {
        log_once(&MISSING, || {
            format!("agent sandbox: {SANDBOX_EXEC} is missing, so agents run unsandboxed")
        });
        return None;
    }
    Some(Path::new(SANDBOX_EXEC))
}

#[cfg(target_os = "macos")]
fn sandboxed_with(spawn: Spawn, plan: &Plan, sandbox_exec: &'static Path) -> Spawn {
    let mut args = vec!["-p".to_string(), policy::seatbelt_profile(&with_resolved_paths(plan))];
    args.push(spawn.program.to_string_lossy().into_owned());
    args.extend(spawn.args);
    Spawn {
        program: sandbox_exec.to_path_buf(),
        args,
        ..spawn
    }
}

/// `bwrap` on `PATH`, when it can make a sandbox here (some systems turn user namespaces off), and which processes
/// its sandbox sees: its own, or the host's where bwrap could not make its own process namespace and `/proc`.
/// [`policy::Processes::Own`] is cached once it works. Any other result is probed again at the next launch, so a
/// passing failure (such as too many processes) does not keep later agents on the host's `/proc`.
#[cfg(target_os = "linux")]
fn tool() -> Option<(&'static Path, policy::Processes)> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    static OWN_WORKS: OnceLock<()> = OnceLock::new();
    let Some(bwrap) = FOUND
        .get_or_init(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .map(|dir| dir.join("bwrap"))
                .find(|candidate| candidate.is_file())
        })
        .as_deref()
    else {
        static MISSING: OnceLock<()> = OnceLock::new();
        log_once(&MISSING, || {
            "agent sandbox: bubblewrap (bwrap) is missing, so agents run unsandboxed".into()
        });
        return None;
    };
    let probe = |processes| {
        nexus_workbench::process::command(bwrap)
            .args(policy::bwrap_args(&Plan::default(), processes, &|_| false))
            .args(["--", "true"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .output()
    };
    let own_works =
        OWN_WORKS.get().is_some() || probe(policy::Processes::Own).is_ok_and(|output| output.status.success());
    let processes = policy::choose(own_works, || {
        let reason = match probe(policy::Processes::Shared) {
            Ok(output) if output.status.success() => return true,
            Ok(output) if output.stderr.is_empty() => output.status.to_string(),
            Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            Err(error) => error.to_string(),
        };
        static FAILED: OnceLock<()> = OnceLock::new();
        log_once(&FAILED, || {
            format!(
                "agent sandbox: bubblewrap could not start the sandbox with IPC isolation, so agents run unsandboxed: {reason}"
            )
        });
        false
    })?;
    if processes == policy::Processes::Own {
        let _ = OWN_WORKS.set(());
    }
    Some((bwrap, processes))
}

#[cfg(target_os = "linux")]
fn sandboxed_with(mut spawn: Spawn, plan: &Plan, (bwrap, processes): (&'static Path, policy::Processes)) -> Spawn {
    static SHARED: OnceLock<()> = OnceLock::new();
    if processes == policy::Processes::Shared {
        log_once(&SHARED, || {
            "agent sandbox: bubblewrap could not make its own process namespace and /proc here, so agents share this \
             computer's /proc: the folder sandbox applies, but an agent can still reach closed folders through other \
             processes"
                .into()
        });
    }
    let mut args = policy::bwrap_args(plan, processes, &|path| path.exists());
    for name in [
        "DBUS_SESSION_BUS_ADDRESS",
        "DBUS_STARTER_ADDRESS",
        "DBUS_STARTER_BUS_TYPE",
    ] {
        spawn.env.remove(name);
    }
    args.push("--".into());
    args.push(spawn.program.to_string_lossy().into_owned());
    args.extend(spawn.args);
    Spawn {
        program: bwrap.to_path_buf(),
        args,
        ..spawn
    }
}

/// What starts the sandbox here: this binary as the launcher, or `None` (logged once) without one.
#[cfg(windows)]
fn tool() -> Option<PathBuf> {
    static MISSING: OnceLock<()> = OnceLock::new();
    let launcher = SERVES.get().and_then(|()| std::env::current_exe().ok());
    if launcher.is_none() {
        log_once(&MISSING, || {
            "agent sandbox: no launcher in this process, so agents run unsandboxed".into()
        });
    }
    launcher
}

#[cfg(windows)]
fn sandboxed_with(spawn: Spawn, _plan: &Plan, launcher: PathBuf) -> Spawn {
    let mut args = vec![OUTER.to_string(), spawn.program.to_string_lossy().into_owned()];
    args.extend(spawn.args);
    Spawn {
        program: launcher,
        args,
        ..spawn
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn tool() -> Option<std::convert::Infallible> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn sandboxed_with(_spawn: Spawn, _plan: &Plan, never: std::convert::Infallible) -> Spawn {
    match never {}
}

/// Closes `plan`'s folders to restricted processes, and opens its open ones again. Failures are logged; the agent
/// still starts on the restricted token.
#[cfg(windows)]
pub fn close_folders(plan: &Plan) {
    let icacls = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("icacls.exe"))
        .unwrap_or_else(|| "icacls.exe".into());
    let dirs = plan
        .closed
        .iter()
        .map(|dir| (dir, false))
        .chain(plan.open.iter().map(|dir| (dir, true)));
    for (dir, open) in dirs {
        if !dir.is_dir() {
            continue;
        }
        let listing = nexus_workbench::process::command(&icacls)
            .arg(dir)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        if listing.is_ok_and(|listing| policy::icacls_has_entry(&String::from_utf8_lossy(&listing.stdout), open)) {
            continue;
        }
        let done = nexus_workbench::process::command(&icacls)
            .args(policy::icacls_args(dir, open))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if !done.is_ok_and(|status| status.success()) {
            log::warn!("agent sandbox: could not set the access of {}", dir.display());
        }
    }
}

/// Set once [`serve`] ran in this process: it is a launcher Windows agents can start through.
#[cfg(windows)]
static SERVES: OnceLock<()> = OnceLock::new();

/// Keeps agents from reading this process's memory: on Linux no same-user attach (`PR_SET_DUMPABLE` 0), on Windows a
/// deny entry for restricted processes on this process. macOS already refuses another program this process's task.
fn harden() {
    #[cfg(target_os = "linux")]
    if let Err(error) = nexus_process_tree::not_dumpable() {
        log::warn!("agent sandbox: this process stays open to attach: {error}");
    }
    #[cfg(windows)]
    if let Err(error) = nexus_process_tree::restricted::close_this_process() {
        log::warn!("agent sandbox: this process stays open to restricted processes: {error}");
    }
}

/// Install local launch setup. With sandboxing on, install the shared wrapper and harden this process.
/// Return the Windows sandbox launcher's exit code when invoked as a launcher.
pub fn serve() -> Option<i32> {
    #[cfg(target_os = "macos")]
    crate::local_acp::install_registry_acl_check();
    #[cfg(target_os = "linux")]
    if crate::config::local_acp_enabled() {
        nexus_workbench::local_acp::install_launch_setup(
            crate::local_acp::check_launch_policy,
            crate::local_acp::prepare_cli_config,
        );
    }
    if !policy::enabled() {
        return None;
    }
    #[cfg(windows)]
    {
        let mut args = std::env::args().skip(1);
        match args.next().as_deref() {
            Some(OUTER) => return Some(outer(args.collect())),
            Some(INNER) => return Some(inner(args.collect())),
            _ => {
                let _ = SERVES.set(());
            }
        }
    }
    nexus_workbench::agent_sandbox::install(wrap);
    harden();
    None
}

/// The unrestricted launcher: closes the folders, waits to be in the run's job (so what it starts joins it), and
/// runs [`INNER`] on the restricted token.
#[cfg(windows)]
fn outer(command: Vec<String>) -> i32 {
    if let Some(home) = home() {
        if let Err(error) = ensure_folders(&home) {
            eprintln!("{error}");
            return 1;
        }
        close_folders(&plan(&home, None));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !nexus_process_tree::restricted::in_job() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let Ok(this) = std::env::current_exe() else {
        eprintln!("nexus agent sandbox: this program's path is unknown");
        return 1;
    };
    let mut line = vec![this.to_string_lossy().into_owned(), INNER.to_string()];
    line.extend(command);
    match nexus_process_tree::restricted::run_restricted(policy::windows_command_line(&line).as_ref()) {
        Ok(code) => i32::from_ne_bytes(code.to_ne_bytes()),
        Err(error) => {
            eprintln!("nexus agent sandbox: could not start the agent on a restricted token: {error}");
            1
        }
    }
}

/// The restricted launcher: starts the agent with this process's handles, environment and folder.
#[cfg(windows)]
fn inner(command: Vec<String>) -> i32 {
    let Some((program, args)) = command.split_first() else {
        eprintln!("nexus agent sandbox: no program to start");
        return 2;
    };
    match nexus_workbench::process::command(program).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("nexus agent sandbox: could not start {program}: {error}");
            1
        }
    }
}

#[cfg(test)]
#[path = "agent_sandbox_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
mod folder_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn the_sandbox_refuses_links_on_reopened_nexus_folders() {
        let home = tempfile::tempdir().expect("home");
        let nexus = home.path().join(".nexus");
        std::fs::create_dir(&nexus).expect("create .nexus");
        for name in ["pages", "bin", "lib"] {
            let link = nexus.join(name);
            symlink("local-acp", &link).expect("set an invalid sandbox folder");
            assert!(ensure_folders(home.path()).is_err());
            std::fs::remove_file(link).expect("remove fixture link");
        }
    }

    #[test]
    fn the_sandbox_explains_how_to_replace_a_linked_nexus_directory() {
        let home = tempfile::tempdir().expect("home");
        let nexus = home.path().join(".nexus");
        symlink("elsewhere", &nexus).expect("link .nexus");
        let error = ensure_folders(home.path()).expect_err("refuse a linked .nexus");
        let error = error.to_string();
        assert!(error.contains("Replace the link") && error.contains(&nexus.display().to_string()));
    }

    #[test]
    fn the_sandbox_requires_the_closed_nexus_directory() {
        let root = tempfile::tempdir().expect("home parent");
        let home = root.path().join("home");
        std::fs::write(&home, "a file in place of the home directory").expect("unusable home");
        assert!(ensure_folders(&home).is_err());
        assert!(!home.join(".nexus").exists());
    }
}

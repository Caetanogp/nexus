//! Runs local coding agents in the read sandbox `nexus_desktop_core::agent_sandbox` describes, with its switch on.
//! The policy (what is closed, the Seatbelt profile, bubblewrap's arguments) lives there; this module applies it on
//! each system:
//!
//! - [`serve`], first in `main` after the web helpers, installs the workbench's hook ([`wrap`]) in every process of
//!   this binary (the app and its background service), keeps this process's memory from agents ([`harden`]), and
//!   runs the Windows launcher when this process is one.
//! - macOS: the agent starts under `/usr/bin/sandbox-exec -p <profile>`.
//! - Linux: under `bwrap`, when it is installed and works here: with its own process namespace and `/proc` when bwrap
//!   can make them, else sharing the host's, logged once. Otherwise the agent runs unsandboxed, logged once.
//! - Windows: under this binary as a launcher ([`OUTER`]): it closes the folders to restricted processes, waits until
//!   the workbench put it in the run's Job Object, and starts itself again on a restricted token ([`INNER`]), which
//!   starts the agent. So the agent and everything it starts are in the job, and on the restricted token.
//!
//! The launch's probes (version, login, plan) still run on the plain command: they run no agent turn.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use nexus_desktop_core::agent_sandbox::{self as policy, Os, Plan};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::process::Spawn;

/// The Windows launcher's first argument: close the folders and start [`INNER`] on a restricted token.
pub const OUTER: &str = "--nexus-agent-sandbox";
/// The restricted launcher's first argument: start the agent, wait for it, exit with its code.
pub const INNER: &str = "--nexus-agent-sandbox-run";

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// The folder of the Windows sealed vault (`nexus_desktop_core::sealed_vault`).
pub fn sealed_dir() -> Option<PathBuf> {
    crate::paths::person_dir("local-data", dirs::data_local_dir)
        .map(|dir| dir.join("nexus-desktop-gpui").join("sealed"))
}

/// This computer's plan.
pub fn plan() -> Option<Plan> {
    let home = home()?;
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    Some(policy::plan(
        Os::this(),
        &home,
        &env,
        sealed_dir().as_deref(),
        cfg!(target_os = "linux") && nexus_desktop_core::secrets::linux_keyring_on(),
    ))
}

/// Logs `message` once per process for each `key`.
fn log_once(key: &'static OnceLock<()>, message: impl FnOnce() -> String) {
    if key.set(()).is_ok() {
        log::warn!("{}", message());
    }
}

/// Makes `~/.nexus` and `~/.nexus/pages` when missing, so the sandbox has something to cover (bubblewrap's tmpfs,
/// the Windows deny entry), a later `nexus auth login` saves into a folder already closed, and the agent's pages
/// folder is open from its first page on.
fn ensure_folders() {
    let Some(nexus) = home().map(|home| home.join(".nexus")) else {
        return;
    };
    for dir in [nexus.clone(), nexus.join("pages")] {
        if !dir.exists() {
            let _ = nexus_client::config::create_private_dir(&dir);
        }
    }
}

/// The workbench's hook: the sandboxed command for a coding agent's `spawn`, or `None` to start it as it is.
pub fn wrap(spawn: &Spawn, agent: SessionAgent) -> Option<Spawn> {
    if !policy::enabled() || agent.coding().is_none() {
        return None;
    }
    if policy::left_out(Os::this(), agent) {
        static LEFT_OUT: OnceLock<()> = OnceLock::new();
        log_once(&LEFT_OUT, || {
            format!("agent sandbox: {agent:?} keeps its own sandbox here, which cannot start inside this one")
        });
        return None;
    }
    ensure_folders();
    let plan = plan()?;
    let mut spawn = spawn.clone();
    if agent == SessionAgent::Claude
        && let Some(home) = home()
    {
        // macOS cannot start Claude Code's own Seatbelt sandbox inside this one: with it on, Claude Code keeps only its
        // own, which then holds the same closed folders.
        let own_sandbox = Os::this() == Os::Mac && policy::claude_sandbox_on(&claude_settings(&spawn, &home));
        policy::with_claude_denies(&mut spawn.args, &plan, &home, own_sandbox);
        if own_sandbox {
            static OWN: OnceLock<()> = OnceLock::new();
            log_once(&OWN, || {
                "agent sandbox: Claude Code keeps its own sandbox here, with the closed folders denied".to_string()
            });
            return Some(spawn);
        }
    }
    Some(sandboxed(spawn, &plan))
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
fn sandboxed(spawn: Spawn, plan: &Plan) -> Spawn {
    const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
    static MISSING: OnceLock<()> = OnceLock::new();
    if !Path::new(SANDBOX_EXEC).is_file() {
        log_once(&MISSING, || {
            format!("agent sandbox: {SANDBOX_EXEC} is missing, so agents run unsandboxed")
        });
        return spawn;
    }
    // Seatbelt matches the real path: list the resolved one too when a folder is reached through a link.
    let mut plan = plan.clone();
    for list in [&mut plan.closed, &mut plan.open, &mut plan.files] {
        let resolved: Vec<PathBuf> = list
            .iter()
            .filter_map(|path| path.canonicalize().ok().filter(|real| real != path))
            .collect();
        list.extend(resolved);
    }
    let mut args = vec!["-p".to_string(), policy::seatbelt_profile(&plan)];
    args.push(spawn.program.to_string_lossy().into_owned());
    args.extend(spawn.args);
    Spawn {
        program: SANDBOX_EXEC.into(),
        args,
        ..spawn
    }
}

/// `bwrap` on `PATH`, when it can make a sandbox here (some systems turn user namespaces off), and which processes
/// its sandbox sees: its own, or the host's where bwrap could not make its own process namespace and `/proc`.
/// [`policy::Processes::Own`] is cached once it works. Any other result is probed again at the next launch, so a
/// passing failure (such as too many processes) does not keep later agents on the host's `/proc`.
#[cfg(target_os = "linux")]
fn bwrap() -> Option<(&'static Path, policy::Processes)> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    static OWN_WORKS: OnceLock<()> = OnceLock::new();
    let bwrap = FOUND
        .get_or_init(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .map(|dir| dir.join("bwrap"))
                .find(|candidate| candidate.is_file())
        })
        .as_deref()?;
    let works = |processes| {
        nexus_workbench::process::command(bwrap)
            .args(policy::bwrap_args(&Plan::default(), processes, &|_| false))
            .args(["--", "true"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let own_works = OWN_WORKS.get().is_some() || works(policy::Processes::Own);
    let processes = policy::choose(own_works, || works(policy::Processes::Shared))?;
    if processes == policy::Processes::Own {
        let _ = OWN_WORKS.set(());
    }
    Some((bwrap, processes))
}

#[cfg(target_os = "linux")]
fn sandboxed(mut spawn: Spawn, plan: &Plan) -> Spawn {
    static MISSING: OnceLock<()> = OnceLock::new();
    static SHARED: OnceLock<()> = OnceLock::new();
    let Some((bwrap, processes)) = bwrap() else {
        log_once(&MISSING, || {
            "agent sandbox: bubblewrap (bwrap) is not installed or cannot make a sandbox here, so agents run \
             unsandboxed"
                .into()
        });
        return spawn;
    };
    if processes == policy::Processes::Shared {
        log_once(&SHARED, || {
            "agent sandbox: bubblewrap could not make its own process namespace and /proc here, so agents share this \
             computer's /proc: the folder sandbox applies, but an agent can still reach closed folders through other \
             processes"
                .into()
        });
    }
    let mut args = policy::bwrap_args(plan, processes, &|path| path.exists());
    // The bus socket is covered: an address in the environment would still name an abstract one.
    if !plan.files.is_empty() {
        spawn.env.remove("DBUS_SESSION_BUS_ADDRESS");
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

#[cfg(windows)]
fn sandboxed(spawn: Spawn, _plan: &Plan) -> Spawn {
    static MISSING: OnceLock<()> = OnceLock::new();
    let Some(launcher) = SERVES.get().and_then(|()| std::env::current_exe().ok()) else {
        log_once(&MISSING, || {
            "agent sandbox: no launcher in this process, so agents run unsandboxed".into()
        });
        return spawn;
    };
    let mut args = vec![OUTER.to_string(), spawn.program.to_string_lossy().into_owned()];
    args.extend(spawn.args);
    Spawn {
        program: launcher,
        args,
        ..spawn
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn sandboxed(spawn: Spawn, _plan: &Plan) -> Spawn {
    spawn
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

/// Installs the hook, hardens this process, and runs the Windows launcher when this process is one: its exit code
/// then, `None` otherwise. Off, it does nothing.
pub fn serve() -> Option<i32> {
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
    ensure_folders();
    if let Some(plan) = plan() {
        close_folders(&plan);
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

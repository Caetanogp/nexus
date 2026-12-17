//! Keep the desktop sign-in out of local coding agents' processes. With [`FLAG`] on, a coding agent and everything it
//! starts (its shells, its MCP servers) run in a read sandbox that closes the folders holding a Nexus sign-in:
//!
//! - `~/.nexus`, where `nexus auth login` saves its key and a Nexus host keeps its machine key. `~/.nexus/pages`
//!   stays open, since the built-in `nexus` MCP server keeps the pages an agent edits there, and so do `bin` and
//!   `lib`, where the installer puts the `nexus` CLI.
//! - Linux: the app's config folder (`~/.config/xyz.nexus.desktop`), where `vault.json` keeps the sign-in. With the
//!   sign-in in the Secret Service (`NEXUS_DESKTOP_LINUX_KEYRING`), also the session bus socket and the keyring's
//!   own folder, so the agent cannot ask the Secret Service for it.
//! - Windows: the folder of the sealed vault, where the app keeps the sign-in in place of Credential Manager while the
//!   switch is on. Any process of the person's can read Credential Manager, a restricted one too.
//!
//! On macOS and Windows the app's data folder is also its config folder. It stays open: agents work in its
//! worktrees, read their plan accounts and model catalogs there, and it holds no sign-in. On macOS the sign-in stays
//! in the Keychain, where its item's access list makes macOS ask the person before another program reads it; closing
//! the Keychain would also close Claude Code's own login there.
//!
//! How each system enforces it:
//!
//! - macOS: `sandbox-exec` with a Seatbelt profile ([`seatbelt_profile`]): everything allowed, then the closed folders
//!   denied, then the open ones allowed again.
//! - Linux: bubblewrap ([`bwrap_args`]): the whole file system bound as it is, an empty tmpfs over each closed folder,
//!   the open ones bound back. The agent gets its own process namespace, so it cannot reach other processes' files
//!   through `/proc`. Where bwrap cannot make its own process namespace and `/proc`, the agent shares the host's
//!   ([`Processes::Shared`]): it can then still reach closed folders through other processes, and the app logs it
//!   once. Without a working `bwrap` (not installed, or user namespaces off) the agent runs
//!   unsandboxed, and the app logs it once. Landlock is not used: it only grants access below chosen folders, so
//!   closing `~/.nexus` would mean listing every other entry of the home folder, and closing everything the agent
//!   creates there later.
//! - Windows: a restricted token (`nexus_process_tree::restricted`), and a deny entry for `NT AUTHORITY\RESTRICTED`
//!   on each closed folder ([`icacls_args`]). The person's own processes never carry that SID, so the entry changes
//!   nothing for them.
//!
//! On Linux and macOS, the requested-secrets folder ([`secrets_base`], `~/.nexus-secrets`) is closed too, and only
//! the launching session's folder in it is open. It is a folder of its own in the home folder: a closed folder is a
//! mount point that the agent cannot rename, and its parent is the home folder, which the agent cannot rename either.
//! On Windows, requested-secret folders stay open because all sandboxed agents share the RESTRICTED SID.
//!
//! Nexus's own agent is left as it is for now, as with the empty CLI config ([`crate::agent_cli_config`]). So is Codex
//! on macOS ([`left_out`]): its own Seatbelt sandbox cannot start inside this one.
//!
//! Claude Code also gets read deny rules for the closed folders ([`with_claude_denies`]): permission rules for its
//! file tools, and the same folders in its own sandbox's `sandbox.filesystem.denyRead`, with the open ones in
//! `allowRead`. The secrets folder gets only the sandbox rule: a `Read` deny rule also covers the file commands
//! Claude Code recognises in Bash, and no allow rule beats a deny, so it would block the agent's own secret.
//! Claude Code's own sandbox holds only its shell commands. On macOS that sandbox is Seatbelt too, so a Claude Code
//! with its own sandbox on is left out of this one ([`claude_sandbox_on`]) and keeps its own, with these folders
//! denied and no command allowed to leave it (`allowUnsandboxedCommands: false`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The switch: `on`, `1` or `true`. Off, which is the default, agents start as before.
pub const FLAG: &str = "NEXUS_DESKTOP_AGENT_SANDBOX";

/// Whether [`FLAG`] is on in this process, read once, so every launch of a run agrees.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| flag_on(std::env::var(FLAG).ok().as_deref()))
}

fn flag_on(value: Option<&str>) -> bool {
    value.is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true"))
}

/// The app's config folder's name (`crate::settings::APP_IDENTIFIER`).
const APP_FOLDER: &str = crate::settings::APP_IDENTIFIER;

/// The system a plan is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    pub fn this() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// What a sandboxed agent may not read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// Folders closed, with everything in them.
    pub closed: Vec<PathBuf>,
    /// Folders inside a closed one that stay open, for reading and writing.
    pub open: Vec<PathBuf>,
    /// Single files closed (Linux: the session bus socket).
    pub files: Vec<PathBuf>,
}

/// Whether `agent` starts outside the sandbox on `os`. macOS does not start a Seatbelt sandbox inside another, and
/// Codex runs each shell command under a Seatbelt profile of its own: inside this one, none would start. So Codex on
/// macOS keeps only its own sandbox.
pub fn left_out(os: Os, agent: nexus_workbench::event::SessionAgent) -> bool {
    os == Os::Mac && agent == nexus_workbench::event::SessionAgent::Codex
}

/// The folder where the desktop app keeps the secrets a person types into a `request_secret` card, one folder per
/// session. It sits directly in `home`, so a closed sandbox covers it as a mount point that the agent cannot rename.
pub fn secrets_base(home: &Path) -> PathBuf {
    home.join(".nexus-secrets")
}

/// The plan for `os`. `env` reads this process's environment, `sealed` is the Windows sealed vault's folder, and
/// `keyring` says whether the Linux sign-in is in the Secret Service. `session` is the launching session's folder in
/// [`secrets_base`]: on macOS and Linux it is the only one left open there.
pub fn plan(
    os: Os,
    home: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    sealed: Option<&Path>,
    keyring: bool,
    session: Option<&Path>,
) -> Plan {
    // `/`-rooted counts too, so a plan for another system reads the same on this one (its tests).
    let absolute = |name: &str| {
        env(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() || path.has_root())
    };
    let nexus = home.join(".nexus");
    let mut plan = Plan {
        open: ["pages", "bin", "lib"].map(|name| nexus.join(name)).to_vec(),
        closed: vec![nexus],
        files: Vec::new(),
    };
    match os {
        Os::Linux => {
            let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
            plan.closed.push(config.join(APP_FOLDER));
            if keyring && let Some(runtime) = absolute("XDG_RUNTIME_DIR") {
                plan.files.push(runtime.join("bus"));
                plan.closed.push(runtime.join("keyring"));
            }
        }
        Os::Windows => plan.closed.extend(sealed.map(Path::to_path_buf)),
        Os::Mac => {}
    }
    if matches!(os, Os::Mac | Os::Linux) {
        plan.closed.push(secrets_base(home));
        plan.open.extend(session.map(Path::to_path_buf));
    }
    plan
}

/// `plan` without the open folders whose real location escapes the closed folder they belong to, with those dropped.
/// `resolve` gives a path's real location (`None` when it does not exist). An open folder stays when its real
/// location is inside its closed folder's, is not a closed folder or holds one, holds no other open folder, and lies
/// in no other closed folder. Otherwise a link (say `~/.nexus/pages` to another session's secrets) would open what is
/// closed.
pub fn without_escaping_open(plan: &Plan, resolve: &dyn Fn(&Path) -> Option<PathBuf>) -> (Plan, Vec<PathBuf>) {
    let real = |path: &Path| resolve(path).unwrap_or_else(|| path.to_path_buf());
    let closed: Vec<(&PathBuf, PathBuf)> = plan.closed.iter().map(|dir| (dir, real(dir))).collect();
    let open: Vec<(&PathBuf, PathBuf)> = plan.open.iter().map(|dir| (dir, real(dir))).collect();
    let stays = |dir: &PathBuf, at: &PathBuf| {
        let Some((_, owner)) = closed.iter().find(|(closed, _)| dir.starts_with(closed)) else {
            return false;
        };
        at.starts_with(owner)
            && closed.iter().all(|(other, other_at)| {
                !other_at.starts_with(at) && (!at.starts_with(other_at) || dir.starts_with(other))
            })
            && open
                .iter()
                .all(|(other, other_at)| other == &dir || !other_at.starts_with(at))
    };
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    for (dir, at) in &open {
        if stays(dir, at) {
            kept.push((*dir).clone());
        } else {
            dropped.push((*dir).clone());
        }
    }
    (
        Plan {
            open: kept,
            ..plan.clone()
        },
        dropped,
    )
}

/// A Seatbelt string: the path between quotes, with `\` and `"` escaped.
fn seatbelt_string(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The Seatbelt profile for `plan`: all allowed, the closed folders and files denied, the open folders allowed again
/// (a later rule wins).
pub fn seatbelt_profile(plan: &Plan) -> String {
    let mut profile = String::from("(version 1)\n(allow default)\n");
    let filters: Vec<String> = plan
        .closed
        .iter()
        .map(|dir| format!("(subpath {})", seatbelt_string(dir)))
        .chain(
            plan.files
                .iter()
                .map(|file| format!("(literal {})", seatbelt_string(file))),
        )
        .collect();
    if !filters.is_empty() {
        profile.push_str(&format!("(deny file-read* file-write*\n  {})\n", filters.join("\n  ")));
    }
    // Seatbelt checks connections to Unix sockets separately from file access.
    if !plan.files.is_empty() {
        let sockets = plan
            .files
            .iter()
            .map(|path| format!("(remote unix-socket (path-literal {}))", seatbelt_string(path)))
            .collect::<Vec<_>>()
            .join("\n  ");
        profile.push_str(&format!("(deny network-outbound\n  {sockets})\n"));
    }
    if !plan.open.is_empty() {
        let open: Vec<String> = plan
            .open
            .iter()
            .map(|dir| format!("(subpath {})", seatbelt_string(dir)))
            .collect();
        profile.push_str(&format!("(allow file-read* file-write*\n  {})\n", open.join("\n  ")));
    }
    profile
}

/// Which processes a bubblewrap sandbox sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Processes {
    /// Its own process namespace and `/proc`: other processes and their files under `/proc` are out of reach.
    Own,
    /// The host's processes and `/proc`, where bwrap could not make its own (some containers). The folder sandbox
    /// applies, but `/proc` is shared, so the agent can still reach closed folders through other processes.
    Shared,
}

/// Which processes a sandbox gets, from the probes: [`Processes::Own`] when `own_works`, else [`Processes::Shared`]
/// when `shared_works()`, else `None` (no sandbox). `shared_works` runs only when `own_works` is false.
pub fn choose(own_works: bool, shared_works: impl FnOnce() -> bool) -> Option<Processes> {
    if own_works {
        Some(Processes::Own)
    } else if shared_works() {
        Some(Processes::Shared)
    } else {
        None
    }
}

/// bubblewrap's arguments for `plan`, before `--` and the command: the whole file system as it is, the sandbox's own
/// processes when `processes` is [`Processes::Own`], an empty tmpfs over each closed folder, `/dev/null` over each
/// closed file, and each open folder bound back. Only paths that exist are listed: bubblewrap would make a missing one
/// on the real file system.
pub fn bwrap_args(plan: &Plan, processes: Processes, exists: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let mut args: Vec<String> = ["--dev-bind", "/", "/"].map(String::from).to_vec();
    if processes == Processes::Own {
        // Mount the sandbox's procfs after the root bind so it covers the host's /proc.
        args.extend(["--unshare-pid", "--proc", "/proc"].map(String::from));
    }
    args.push("--die-with-parent".into());
    for dir in plan.closed.iter().filter(|dir| exists(dir)) {
        args.extend(["--tmpfs".into(), text(dir)]);
    }
    for file in plan.files.iter().filter(|file| exists(file)) {
        args.extend(["--ro-bind".into(), "/dev/null".into(), text(file)]);
    }
    for dir in plan.open.iter().filter(|dir| exists(dir)) {
        args.extend(["--bind".into(), text(dir), text(dir)]);
    }
    args
}

/// `icacls`'s arguments that close `dir` (and what is and will be in it) to restricted processes, or, with `open`,
/// open it again inside a closed folder. An explicit entry comes before inherited ones, so the open one wins.
pub fn icacls_args(dir: &Path, open: bool) -> Vec<String> {
    let sid = "*S-1-5-12";
    let (verb, rights) = if open {
        ("/grant", format!("{sid}:(OI)(CI)(M)"))
    } else {
        ("/deny", format!("{sid}:(OI)(CI)(R)"))
    };
    vec![dir.to_string_lossy().into_owned(), verb.into(), rights]
}

/// Whether `listing` (what `icacls <dir>` prints) already has the entry [`icacls_args`] adds: `icacls` adds a
/// copy on every call. The account's name is translated, the rights are not.
pub fn icacls_has_entry(listing: &str, open: bool) -> bool {
    let rights = if open { ":(OI)(CI)(M)" } else { ":(OI)(CI)(DENY)(R)" };
    listing.lines().any(|line| line.trim_end().ends_with(rights))
}

/// Whether Claude Code's own sandbox is on, from its settings `layers` from lowest to highest precedence (user,
/// project, local, the launch's `--settings`, managed): the highest layer that sets `sandbox.enabled` wins. Off when
/// none does, as in Claude Code.
pub fn claude_sandbox_on(layers: &[Option<serde_json::Value>]) -> bool {
    layers
        .iter()
        .rev()
        .flatten()
        .find_map(|layer| layer["sandbox"]["enabled"].as_bool())
        .unwrap_or(false)
}

/// Claude Code's sandbox path for `path`: `~/`-relative under `home`, absolute elsewhere, with `/` separators.
fn claude_sandbox_path(path: &Path, home: &Path) -> String {
    let slashes = |path: &Path| {
        path.components()
            .filter_map(|part| match part {
                std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                std::path::Component::Prefix(prefix) => {
                    Some(prefix.as_os_str().to_string_lossy().trim_end_matches(':').to_string())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", slashes(rest)),
        Err(_) => format!("/{}", slashes(path)),
    }
}

/// Adds each of `items` to the JSON array at `keys` in `settings`, made when missing, without doubles.
fn add_to(settings: &mut serde_json::Value, keys: &[&str], items: Vec<serde_json::Value>) {
    let mut at = settings;
    for key in keys {
        let Some(object) = at.as_object_mut() else { return };
        at = object.entry(*key).or_insert_with(|| serde_json::json!({}));
    }
    if at.as_object().is_some_and(serde_json::Map::is_empty) {
        *at = serde_json::json!([]);
    }
    let Some(list) = at.as_array_mut() else { return };
    for item in items {
        if !list.contains(&item) {
            list.push(item);
        }
    }
}

/// Claude Code's read rule for `dir`: `~/`-relative under `home`, `//`-absolute elsewhere, with `/` separators.
fn claude_rule(dir: &Path, home: &Path) -> String {
    let path = claude_sandbox_path(dir, home);
    if path.starts_with("~/") {
        format!("Read({path}/**)")
    } else {
        format!("Read(/{path}/**)")
    }
}

/// Adds read deny rules for `plan`'s closed folders to Claude Code's arguments: into the JSON of an existing
/// `--settings`, or as a `--settings` of their own. Permission rules for its file tools, and its own sandbox's
/// `denyRead` (the closed folders and files) and `allowRead` (the open folders). With `own_sandbox`, Claude Code's
/// sandbox is the one that holds them, so no command may leave it (`allowUnsandboxedCommands: false`).
/// [`secrets_base`], and each other spelling of it in `shell_only`, gets only the sandbox deny: a permission rule would
/// also refuse the agent's own secret, in its open session folder, to its shell.
pub fn with_claude_denies(args: &mut Vec<String>, plan: &Plan, home: &Path, own_sandbox: bool, shell_only: &[PathBuf]) {
    if plan.closed.is_empty() && plan.files.is_empty() {
        return;
    }
    let secrets = secrets_base(home);
    let rules: Vec<serde_json::Value> = plan
        .closed
        .iter()
        .filter(|dir| **dir != secrets && !shell_only.contains(dir))
        .map(|dir| serde_json::Value::String(claude_rule(dir, home)))
        .collect();
    let existing = args.iter().position(|arg| arg == "--settings").filter(|at| {
        args.get(at + 1)
            .is_some_and(|value| value.trim_start().starts_with('{'))
    });
    let mut settings = existing
        .and_then(|at| serde_json::from_str::<serde_json::Value>(&args[at + 1]).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let sandbox_path = |path: &PathBuf| serde_json::Value::String(claude_sandbox_path(path, home));
    if !rules.is_empty() {
        add_to(&mut settings, &["permissions", "deny"], rules);
    }
    add_to(
        &mut settings,
        &["sandbox", "filesystem", "denyRead"],
        plan.closed.iter().chain(&plan.files).map(sandbox_path).collect(),
    );
    add_to(
        &mut settings,
        &["sandbox", "filesystem", "allowRead"],
        plan.open.iter().map(sandbox_path).collect(),
    );
    if own_sandbox && let Some(sandbox) = settings["sandbox"].as_object_mut() {
        sandbox.insert("allowUnsandboxedCommands".into(), serde_json::Value::Bool(false));
    }
    let text = settings.to_string();
    match existing {
        Some(at) => args[at + 1] = text,
        None => args.extend(["--settings".into(), text]),
    }
}

/// One Windows command line from `args`, quoted the way the C runtime (and Rust's `std::env::args`) splits it again.
pub fn windows_command_line(args: &[String]) -> String {
    let mut line = String::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\r', '"']) {
            line.push_str(arg);
            continue;
        }
        line.push('"');
        let mut backslashes = 0;
        for ch in arg.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    line.push('"');
                    backslashes = 0;
                }
                _ => {
                    line.extend(std::iter::repeat_n('\\', backslashes));
                    line.push(ch);
                    backslashes = 0;
                }
            }
        }
        line.extend(std::iter::repeat_n('\\', backslashes * 2));
        line.push('"');
    }
    line
}

#[cfg(test)]
#[path = "agent_sandbox_tests.rs"]
mod tests;

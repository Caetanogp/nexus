//! `host_provision`: a cloud machine's setup, from the desktop app, once
//! per connection through Gateway. The arguments are [`HostProvision`]; nexus-workbench's `provision` says what each
//! one means. This is the SSH start's preparation script in Rust, without what the machine
//! image now does itself (Playwright, linger, the pre-stop hook):
//!
//! - `agent.env` and `mcp.json` in the host's folder, 0600, written whole (a temporary file, then a rename). These are
//!   the files [`crate::agent_files`] reads.
//! - The app's block in each agent's instructions file (nexus-workbench's `cloud_agent`: Claude Code's
//!   `~/.claude/CLAUDE.md`, Codex's `$CODEX_HOME/AGENTS.md` or `~/.codex`), between [`BLOCK_BEGIN`] and
//!   [`BLOCK_END`]. The rest of the file is the person's and stays. A symlinked file is written through to its target,
//!   which keeps its mode. Under a lock on `<folder>/.nexus-md.lock`.
//! - The person's own instructions and skills, when the app sends them ([`crate::personal_files`]).
//! - git's global name and email; `gh auth login --with-token` and `gh auth setup-git` when `gh` is there and its
//!   token differs. The token goes on standard input, never the command line. With `gitCredential` on a machine that
//!   has a push grant ([`crate::git_push`]), none of that: the token stays off the disk, a sign-in with the same token
//!   is signed out, and git's helper for github.com is this host, which asks Gateway for a short-lived token per push.
//!   Without a Desktop token, install the helper and keep the machine's own `gh` sign-in.
//! - The extra plan accounts the person picked for a session here, each in its own private file
//!   ([`crate::plan_accounts`]).
//! - Each agent's first-run marks (nexus-workbench's `cloud_agent`: Claude Code's `hasCompletedOnboarding` and
//!   `autoUpdates: false` in `~/.claude.json`), so the agent starts without its welcome.
//!
//! Running it twice changes nothing more. It fails only when one of the two files cannot be written: a machine without
//! its Claude token would start sessions that cannot sign in. Every other step is best effort, and the answer says
//! how each went. Nothing is installed.

use std::ffi::OsString;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use nexus_workbench::cloud_agent::{FirstRun, InstructionsFile, first_run_files, instructions_files};
use nexus_workbench::provision::{BLOCK_BEGIN, BLOCK_END, HostProvision};
use serde_json::{Map, Value, json};

/// How long one `git` or `gh` command may take.
const COMMAND_LIMIT: Duration = Duration::from_secs(60);

/// Where the setup goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    /// The host's folder (`~/.nexus/host`): `agent.env` and `mcp.json`.
    pub root: PathBuf,
    pub home: PathBuf,
    /// Each agent's instructions file and the folder it is in, in the order the report lists them.
    pub instructions: Vec<(InstructionsFile, PathBuf)>,
}

impl Places {
    /// The places with this process's environment.
    pub fn new(root: PathBuf, home: PathBuf) -> Places {
        Places::with_vars(root, home, |var| std::env::var_os(var))
    }

    /// The places with `var` as the environment: each instructions file's folder is its variable when that is set and
    /// not empty, else its folder under `home`.
    pub fn with_vars(root: PathBuf, home: PathBuf, var: impl Fn(&str) -> Option<OsString>) -> Places {
        let instructions = instructions_files()
            .into_iter()
            .map(|file| {
                let folder = file
                    .var
                    .and_then(&var)
                    .filter(|dir| !dir.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(file.dir));
                (file, folder)
            })
            .collect();
        Places {
            root,
            home,
            instructions,
        }
    }
}

/// Applies `provision` at `places`: `{ "agentEnv", "mcp", "claudeMd", "codexMd", "gitName", "gitEmail", "github",
/// "claude", "planAccounts" }`, each step's outcome as PREPARE reported it (`written`, `kept`, `none`, `removed`, `set`, `already`,
/// `failed`…). Blocks on files and commands: run it off the async threads.
pub fn apply(places: &Places, provision: &HostProvision) -> Result<Value, String> {
    let mut report = Map::new();
    let mut said = |key: &str, outcome: &str| {
        report.insert(key.into(), Value::String(outcome.into()));
    };
    std::fs::create_dir_all(&places.root).map_err(|e| format!("Could not make {}: {e}", places.root.display()))?;
    let _ = crate::files::chmod(&places.root, 0o700);

    // agent.env: null keeps it, an empty text removes it. mcp.json: null (or empty) removes it.
    let agent_env = match provision.agent_env.as_deref() {
        None => Kept,
        Some("") => Remove,
        Some(text) => Write(text),
    };
    said(
        "agentEnv",
        file(&places.root.join(nexus_credentials::AGENT_ENV_FILE), agent_env)?,
    );
    let mcp = match provision.mcp.as_deref() {
        None | Some("") => Remove,
        Some(text) => Write(text),
    };
    said("mcp", file(&places.root.join("mcp.json"), mcp)?);

    let block = provision
        .instructions
        .as_deref()
        .map(|text| text.trim_end_matches('\n'))
        .filter(|text| !text.trim().is_empty());
    for (file, folder) in &places.instructions {
        said(file.report, agent_md_in(folder, file.name, block));
    }
    let personal = provision
        .personal
        .as_ref()
        .map(|personal| crate::personal_files::apply(&places.instructions, personal));

    let use_helper = provision.git_credential && has_push_grant(places);
    if !use_helper {
        for name in [crate::git_push::GH_MARKER, crate::git_push::GH_PENDING] {
            let path = places.root.join(name);
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let token = if let Some(github) = &provision.github {
        let line = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
                .map(str::to_string)
        };
        if let Some(name) = line(&github.name) {
            said("gitName", git_config(places, "user.name", &name));
        }
        if let Some(email) = line(&github.email) {
            said("gitEmail", git_config(places, "user.email", &email));
        }
        line(&github.token).filter(|token| !token.chars().any(char::is_whitespace))
    } else {
        None
    };
    if use_helper {
        for (key, outcome) in helper_only(places, token.as_deref()) {
            said(key, outcome);
        }
        let outcome = crate::git_push::install_gh(&crate::files::Paths::at(places.root.clone()), &places.home);
        said("ghCredential", if outcome.is_ok() { "set" } else { "failed" });
    } else if let Some(token) = token {
        let (github, setup_git) = gh_login(places, &token);
        said("github", github);
        if let Some(setup_git) = setup_git {
            said("setupGit", setup_git);
        }
    }
    for first_run in first_run_files() {
        said(first_run.report, first_run_marks(&places.home, &first_run));
    }
    if let Some(personal) = personal {
        report.insert("personal".into(), personal);
    }
    if !provision.plan_accounts.is_empty() {
        report.insert(
            nexus_workbench::provision::PLAN_ACCOUNTS_REPORT.into(),
            crate::plan_accounts::apply(&places.root, &provision.plan_accounts),
        );
    }
    Ok(Value::Object(report))
}

use Change::{Kept, Remove, Write};

/// What becomes of one of the host's files.
enum Change<'a> {
    Kept,
    Remove,
    Write(&'a str),
}

/// One of the host's files, 0600 and written whole. An error only when it cannot be written or removed.
fn file(path: &Path, change: Change) -> Result<&'static str, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("the file");
    match change {
        Kept if path.is_file() => Ok("kept"),
        Kept => Ok("none"),
        Remove => match std::fs::remove_file(path) {
            Ok(()) => Ok("removed"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("none"),
            Err(e) => Err(format!("Could not remove {name}: {e}")),
        },
        Write(text) => {
            replace(path, text.as_bytes(), 0o600).map_err(|e| format!("Could not write {name}: {e}"))?;
            Ok("written")
        }
    }
}

/// Writes `bytes` to `path` whole, as [`replace`] does: for the host's other files.
pub(crate) fn replace_file(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    replace(path, bytes, mode)
}

/// Writes `bytes` to `path` through a temporary file beside it with `mode`, then renames it over.
fn replace(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let part = part_path(path);
    let written = (|| {
        let mut out = crate::files::private_file_options()
            .write(true)
            .create_new(true)
            .open(&part)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        crate::files::chmod(&part, mode)?;
        std::fs::rename(&part, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// `<dir>/.<name>.nexus-<pid>-<n>`: a temporary file of this call's own.
fn part_path(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.nexus-{}-{n}", std::process::id()))
}

/// The app's block in `<folder>/<name>`, under the folder's lock (`.nexus-md.lock`).
fn agent_md_in(folder: &Path, name: &str, block: Option<&str>) -> &'static str {
    marked_block_in(folder, name, block, (BLOCK_BEGIN, BLOCK_END))
}

/// The block between `marks` (a begin line and an end line) in `<folder>/<name>`, under the folder's lock
/// (`.nexus-md.lock`): the old one goes, then `block` goes last. None only removes. The rest of the file stays. Answers
/// `written`, `removed`, `none` or `failed`.
pub(crate) fn marked_block_in(folder: &Path, name: &str, block: Option<&str>, marks: (&str, &str)) -> &'static str {
    let Some(_held) = folder_lock(folder) else {
        return "failed";
    };
    agent_md(&folder.join(name), block, marks)
}

/// The lock on an agent's folder (`<folder>/.nexus-md.lock`, the folder made first), held until it is dropped. None
/// when it cannot be taken.
pub(crate) fn folder_lock(folder: &Path) -> Option<File> {
    std::fs::create_dir_all(folder).ok()?;
    let lock = crate::files::private_file_options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(".nexus-md.lock"))
        .ok()?;
    lock.lock().ok()?;
    Some(lock)
}

/// The block between `marks` in the instructions file at `link`: the old one goes, then `block` goes last. None only
/// removes.
fn agent_md(link: &Path, block: Option<&str>, (begin, end): (&str, &str)) -> &'static str {
    let symlink = link.symlink_metadata().is_ok_and(|meta| meta.file_type().is_symlink());
    let md = if symlink {
        match std::fs::canonicalize(link) {
            Ok(target) => target,
            // A dangling link: its target is made.
            Err(_) => match std::fs::read_link(link) {
                Ok(target) if target.is_absolute() => target,
                Ok(target) => link.parent().unwrap_or(Path::new("/")).join(target),
                Err(_) => return "failed",
            },
        }
    } else {
        link.to_path_buf()
    };
    let text = match std::fs::read(&md) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Some(text),
            Err(_) => return "failed",
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return "failed",
    };
    if block.is_none() && !text.as_deref().is_some_and(|text| text.contains(begin)) {
        return "none";
    }
    let mut lines = without_block(text.as_deref().unwrap_or(""), begin, end);
    if let Some(block) = block {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(begin.into());
        lines.extend(block.split('\n').map(String::from));
        lines.push(end.into());
    }
    if lines.is_empty() {
        // Nothing of the person's was left, and no block to add: the file only ever held ours. A symlink's target is
        // emptied, not deleted, so the link stays whole.
        let gone = if symlink {
            File::create(&md).map(|_| ())
        } else {
            std::fs::remove_file(&md)
        };
        return match gone {
            Ok(()) => "removed",
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "removed",
            Err(_) => "failed",
        };
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let mode = std::fs::metadata(&md)
        .ok()
        .and_then(|meta| crate::files::permission_bits(&meta))
        .unwrap_or(0o600);
    match replace(&md, out.as_bytes(), mode) {
        Ok(()) => "written",
        Err(_) => "failed",
    }
}

/// `text`'s lines without the app's block, as PREPARE's awk keeps them: a line that starts with `begin` opens a block,
/// one that starts with `end` closes it, and a blank line right after a removed block goes too. A begin line with no
/// end before the next begin or the end of the file is the person's text and stays. Blank lines at the end go.
pub fn without_block(text: &str, begin: &str, end: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut hold: Vec<&str> = Vec::new();
    let (mut inside, mut gone) = (false, false);
    let mut all: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') || text.is_empty() {
        all.pop();
    }
    let blank = |line: &str| line.chars().all(|c| c == ' ' || c == '\t');
    for line in all {
        if line.starts_with(begin) {
            lines.extend(hold.drain(..).map(String::from));
            inside = true;
            hold.push(line);
            continue;
        }
        if inside {
            hold.push(line);
            if line.starts_with(end) {
                inside = false;
                hold.clear();
                gone = true;
            }
            continue;
        }
        if gone && blank(line) {
            gone = false;
            continue;
        }
        gone = false;
        lines.push(line.to_string());
    }
    if inside {
        lines.extend(hold.into_iter().map(String::from));
    }
    while lines.last().is_some_and(|line| blank(line)) {
        lines.pop();
    }
    lines
}

/// Runs `command` with `input` on its standard input, for at most [`COMMAND_LIMIT`]. None when it could not start;
/// else whether it succeeded and its standard output.
fn run(mut command: Command, input: Option<&str>) -> Option<(bool, String)> {
    command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    // Unit tests give each command a temporary HOME. Keep Git and gh inside it.
    #[cfg(test)]
    command
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GH_CONFIG_DIR")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN");
    let mut child = command.spawn().ok()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(input.as_bytes());
    }
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(out) = stdout.as_mut() {
            use std::io::Read as _;
            let _ = out.read_to_string(&mut text);
        }
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < COMMAND_LIMIT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader.join().unwrap_or_default();
    Some((status.is_some_and(|s| s.success()), text))
}

fn git_config(places: &Places, key: &str, value: &str) -> &'static str {
    let mut git = nexus_workbench::process::command("git");
    git.args(["config", "--global", key, value]).env("HOME", &places.home);
    match run(git, None) {
        Some((true, _)) => "set",
        _ => "failed",
    }
}

fn gh_command(home: &Path, args: &[&str]) -> std::process::Command {
    let mut command = nexus_workbench::process::command("gh");
    command.args(args).env("HOME", home);
    command
}

pub(crate) fn github_token_command(home: &Path) -> std::process::Command {
    gh_command(home, &["auth", "token", "--hostname", crate::git_push::HOST])
}

/// `gh` signed in with `token`, and git using it for github.com: `no-gh`, `already`, `set` or `failed`, and
/// `failed` for `gh auth setup-git` when only that failed.
fn gh_login(places: &Places, token: &str) -> (&'static str, Option<&'static str>) {
    let gh = |args: &[&str]| gh_command(&places.home, args);
    let Some((_, current)) = run(github_token_command(&places.home), None) else {
        return ("no-gh", None);
    };
    if current.trim() == token {
        return ("already", None);
    }
    let login = gh(&[
        "auth",
        "login",
        "--hostname",
        "github.com",
        "--git-protocol",
        "https",
        "--with-token",
    ]);
    if !matches!(run(login, Some(&format!("{token}\n"))), Some((true, _))) {
        return ("failed", None);
    }
    match run(gh(&["auth", "setup-git", "--hostname", "github.com"]), None) {
        Some((true, _)) => ("set", None),
        _ => ("set", Some("failed")),
    }
}

/// Whether Gateway gave this machine a push grant (`cloud.json`'s `push`): then git has the host's own helper, and
/// pushes need no token on disk.
fn has_push_grant(places: &Places) -> bool {
    crate::cloud::CloudFile::load(&places.root.join("cloud.json")).is_some_and(|file| file.push.is_some())
}

/// Use the host as git's only helper for github.com. Only remove a `gh` login that matches the desktop token.
/// With no desktop token, leave the machine's own login alone.
fn helper_only(places: &Places, token: Option<&str>) -> Vec<(&'static str, &'static str)> {
    let mut report = vec![("github", "helper")];
    if let Some(token) = token
        && let Some((true, current)) = run(github_token_command(&places.home), None)
        && current.trim() == token
    {
        let logout = gh_command(&places.home, &["auth", "logout", "--hostname", crate::git_push::HOST]);
        let outcome = match run(logout, None) {
            Some((true, _)) => "yes",
            _ => "failed",
        };
        report.push(("githubLogout", outcome));
    }
    let helper = match std::env::current_exe() {
        Ok(exe) => {
            let set = crate::git_push::config_pairs(&exe).into_iter().all(|(key, value)| {
                let mut git = nexus_workbench::process::command("git");
                git.args(["config", "--global", "--replace-all", key, &value])
                    .env("HOME", &places.home);
                matches!(run(git, None), Some((true, _)))
            });
            if set { "set" } else { "failed" }
        }
        Err(_) => "failed",
    };
    report.push(("gitHelper", helper));
    report
}

/// An agent's first-run marks ([`FirstRun`], from its `CloudAgent`) in `~/<file>` (through a symlink), the rest kept.
fn first_run_marks(home: &Path, first_run: &FirstRun) -> &'static str {
    let link = home.join(first_run.file);
    let path = std::fs::canonicalize(&link).unwrap_or(link);
    let mut data = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(data)) => data,
            _ => return "unreadable",
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(_) => return "unreadable",
    };
    let marks = first_run.marks;
    if marks
        .iter()
        .all(|(field, value)| data.get(*field) == Some(&json!(value)))
    {
        return "already";
    }
    for (field, value) in marks {
        data.insert((*field).into(), json!(value));
    }
    let Ok(mut text) = serde_json::to_string_pretty(&Value::Object(data)) else {
        return "failed";
    };
    text.push('\n');
    let mode = std::fs::metadata(&path)
        .ok()
        .and_then(|meta| crate::files::permission_bits(&meta))
        .unwrap_or(0o600);
    match replace(&path, text.as_bytes(), mode) {
        Ok(()) => "set",
        Err(_) => "failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_workbench::provision::Github;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-provision-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        dir
    }

    fn places(dir: &Path) -> Places {
        Places::with_vars(dir.join(".nexus/host"), dir.to_path_buf(), |_| None)
    }

    /// Each agent's instructions file, from its `CloudAgent`, where the SSH setup writes it.
    #[test]
    fn each_agents_instructions_file() {
        let home = PathBuf::from("/home/ada");
        let folders = |places: Places| -> Vec<(&'static str, PathBuf)> {
            places
                .instructions
                .into_iter()
                .map(|(file, folder)| (file.report, folder.join(file.name)))
                .collect()
        };
        assert_eq!(
            folders(Places::with_vars(home.join(".nexus/host"), home.clone(), |_| None)),
            vec![
                ("claudeMd", home.join(".claude/CLAUDE.md")),
                ("codexMd", home.join(".codex/AGENTS.md")),
            ]
        );
        let moved = |var: &str| Some(OsString::from(format!("/moved/{var}")));
        assert_eq!(
            folders(Places::with_vars(home.join(".nexus/host"), home.clone(), moved)),
            vec![
                ("claudeMd", home.join(".claude/CLAUDE.md")),
                ("codexMd", PathBuf::from("/moved/CODEX_HOME/AGENTS.md")),
            ]
        );
        let empty = |_: &str| Some(OsString::new());
        assert_eq!(
            folders(Places::with_vars(home.join(".nexus/host"), home.clone(), empty))[1].1,
            home.join(".codex/AGENTS.md")
        );
    }

    /// Checks `path`'s mode on Unix. Windows has no modes to check.
    fn assert_mode(path: &Path, want: u32) {
        if cfg!(unix) {
            let meta = std::fs::metadata(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(
                crate::files::permission_bits(&meta).map(|mode| mode & 0o777),
                Some(want),
                "{}",
                path.display()
            );
        }
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn writes_the_files_private_and_again_changes_nothing() {
        let dir = temp("files");
        let places = places(&dir);
        let provision = HostProvision {
            github: None,
            agent_env: Some("CLAUDE_CODE_OAUTH_TOKEN=x\n".into()),
            mcp: Some("{\"mcpServers\":{}}".into()),
            instructions: Some("# Nexus\nUse the tools.\n".into()),
            git_credential: false,
            personal: None,
            plan_accounts: Vec::new(),
        };
        let first = apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(first["agentEnv"], "written");
        assert_eq!(first["mcp"], "written");
        assert_eq!(first["claudeMd"], "written");
        assert_eq!(first["codexMd"], "written");
        assert_eq!(first["claude"], "set");
        let env = places.root.join("agent.env");
        assert_eq!(read(&env), "CLAUDE_CODE_OAUTH_TOKEN=x\n");
        assert_mode(&env, 0o600);
        assert_mode(&places.root.join("mcp.json"), 0o600);
        // What the host reads them with takes them.
        let files = crate::agent_files::AgentFiles::new(places.root.clone());
        assert_eq!(files.agent_env(), vec![("CLAUDE_CODE_OAUTH_TOKEN".into(), "x".into())]);
        let claude_md = dir.join(".claude/CLAUDE.md");
        let once = read(&claude_md);
        assert_eq!(once, format!("{BLOCK_BEGIN}\n# Nexus\nUse the tools.\n{BLOCK_END}\n"));
        let claude: Value = serde_json::from_str(&read(&dir.join(".claude.json"))).unwrap_or_default();
        assert_eq!(claude["hasCompletedOnboarding"], true);
        assert_eq!(claude["autoUpdates"], false);
        assert_mode(&dir.join(".claude.json"), 0o600);

        let second = apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(second["claude"], "already");
        assert_eq!(read(&claude_md), once);
        assert_eq!(read(&dir.join(".codex/AGENTS.md")), once);

        // Null keeps agent.env, an empty text removes it; null mcp and instructions remove theirs.
        let kept = apply(&places, &HostProvision::default()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(kept["agentEnv"], "kept");
        assert_eq!(kept["mcp"], "removed");
        assert_eq!(kept["claudeMd"], "removed");
        assert!(env.is_file() && !claude_md.exists());
        let removed = apply(
            &places,
            &HostProvision {
                agent_env: Some(String::new()),
                ..HostProvision::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(removed["agentEnv"], "removed");
        assert!(!env.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_the_persons_own_instructions_and_settings() {
        let dir = temp("persons");
        let places = places(&dir);
        std::fs::create_dir_all(dir.join(".claude")).unwrap_or_else(|e| panic!("{e}"));
        let md = dir.join(".claude/CLAUDE.md");
        std::fs::write(&md, format!("Mine.\n\n{BLOCK_BEGIN}\nold\n{BLOCK_END}\n\nAlso mine.\n"))
            .unwrap_or_else(|e| panic!("{e}"));
        crate::files::chmod(&md, 0o644).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join(".claude.json"), "{\"theme\":\"dark\"}").unwrap_or_else(|e| panic!("{e}"));
        let provision = HostProvision {
            instructions: Some("new".into()),
            ..HostProvision::default()
        };
        apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            read(&md),
            format!("Mine.\n\nAlso mine.\n\n{BLOCK_BEGIN}\nnew\n{BLOCK_END}\n")
        );
        assert_mode(&md, 0o644);
        let claude: Value = serde_json::from_str(&read(&dir.join(".claude.json"))).unwrap_or_default();
        assert_eq!(claude["theme"], "dark");
        assert_eq!(claude["hasCompletedOnboarding"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unterminated_begin_is_the_persons_text() {
        let text = format!("a\n{BLOCK_BEGIN}\nb\n\n");
        assert_eq!(
            without_block(&text, BLOCK_BEGIN, BLOCK_END),
            vec!["a", BLOCK_BEGIN, "b"]
        );
        let two = format!("{BLOCK_BEGIN}\nx\n{BLOCK_BEGIN}\ny\n{BLOCK_END}\n\nz");
        assert_eq!(without_block(&two, BLOCK_BEGIN, BLOCK_END), vec![BLOCK_BEGIN, "x", "z"]);
        assert!(without_block("", BLOCK_BEGIN, BLOCK_END).is_empty());
    }

    /// Unix only: a symlink on Windows needs a privilege a test cannot count on.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_file_is_written_through() {
        let dir = temp("symlink");
        let places = places(&dir);
        let dotfiles = dir.join("dotfiles");
        std::fs::create_dir_all(&dotfiles).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(dir.join(".claude")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dotfiles.join("CLAUDE.md"), "Mine.\n").unwrap_or_else(|e| panic!("{e}"));
        let link = dir.join(".claude/CLAUDE.md");
        std::os::unix::fs::symlink(dotfiles.join("CLAUDE.md"), &link).unwrap_or_else(|e| panic!("{e}"));
        let provision = HostProvision {
            instructions: Some("ours".into()),
            ..HostProvision::default()
        };
        apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        assert!(link.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()));
        assert_eq!(
            read(&dotfiles.join("CLAUDE.md")),
            format!("Mine.\n\n{BLOCK_BEGIN}\nours\n{BLOCK_END}\n")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sets_gits_name_and_email() {
        let dir = temp("git");
        let places = places(&dir);
        let provision = HostProvision {
            github: Some(Github {
                token: None,
                name: Some("Ada Lovelace".into()),
                email: Some("ada@example.com".into()),
            }),
            ..HostProvision::default()
        };
        let report = apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        // No token: gh is left as it is.
        assert!(report.get("github").is_none());
        if report["gitName"] == "set" {
            assert!(read(&dir.join(".gitconfig")).contains("Ada Lovelace"));
            assert_eq!(report["gitEmail"], "set");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_push_grant_installs_the_git_helper_without_a_desktop_token() {
        let dir = temp("connector");
        let places = places(&dir);
        std::fs::create_dir_all(&places.root).expect("host folder");
        std::fs::write(
            places.root.join("cloud.json"),
            r#"{"machineId":"m1","push":{"grant":"sealed"}}"#,
        )
        .expect("push grant");
        let login = dir.join(".config/gh/hosts.yml");
        std::fs::create_dir_all(dir.join(".config/gh")).expect("GitHub config folder");
        std::fs::write(&login, "existing login").expect("independent login");
        for github in [
            None,
            Some(Github {
                name: Some("Ada".into()),
                email: None,
                token: None,
            }),
        ] {
            let provision = HostProvision {
                github,
                git_credential: true,
                ..HostProvision::default()
            };
            let report = apply(&places, &provision).expect("provision");
            assert_eq!(report["github"], "helper");
            assert_eq!(report["gitHelper"], "set");
            assert!(report.get("githubLogout").is_none());
            assert_eq!(read(&login), "existing login");
            let git = read(&dir.join(".gitconfig"));
            assert!(git.contains("git-credential") && git.contains("useHttpPath"), "{git}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With `gitCredential` on a machine Gateway gave a push grant, `gh` is not signed in: git's helper for github.com
    /// is this host. Without a push grant the switch changes nothing ([`has_push_grant`]).
    #[test]
    fn a_push_grant_keeps_the_github_token_off_the_disk() {
        let dir = temp("helper");
        let places = places(&dir);
        let provision = HostProvision {
            github: Some(Github {
                token: Some("gho_kept_off_disk".into()),
                name: None,
                email: None,
            }),
            git_credential: true,
            ..HostProvision::default()
        };
        assert!(!has_push_grant(&places), "no cloud.json");
        std::fs::create_dir_all(&places.root).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(places.root.join("cloud.json"), r#"{"machineId":"m1"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert!(!has_push_grant(&places), "no push grant");
        std::fs::write(
            places.root.join("cloud.json"),
            r#"{"machineId":"m1","push":{"grant":"sealed"}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(has_push_grant(&places));

        let report = apply(&places, &provision).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(report["github"], "helper");
        assert!(report.get("setupGit").is_none());
        assert!(!dir.join(".config/gh/hosts.yml").exists(), "gh was not signed in");
        if report["gitHelper"] == "set" {
            let git = read(&dir.join(".gitconfig"));
            assert!(git.contains("git-credential") && git.contains("useHttpPath"), "{git}");
            assert!(!git.contains("gho_kept_off_disk"), "{git}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

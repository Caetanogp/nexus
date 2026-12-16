//! A Nexus session marks the commits it makes. The run's environment adds a `commit-msg` hook through git
//! config (`GIT_CONFIG_PARAMETERS`, git's own `-c`), so nothing is written to the repository or to the person's
//! config. The hook ([`HOOK`], `commit_trailer.sh`) adds a `Co-authored-by` trailer that names the surface. GitHub keeps
//! the trailer when it squashes a pull request, so `git log` on main says which merged work came from a Nexus session.
//!
//! - The hook only adds the Nexus trailer. Every co-author already named stays: the trailer Claude Code adds for
//!   Anthropic (`<noreply@anthropic.com>`) and any person.
//! - Every signed-in person, on Desktop and the CLIs, in any repository. Only new commits: not a merge, a rebase, a
//!   cherry-pick or a revert. The hook never fails a commit, and the repository's own hooks still run after it.
//! - Git 2.54 and later run hooks from config; older git ignores the setting and commits as before.
//! - On by default. A person turns it off for every surface with `git config --global hook.nexus-commit-trailer.enabled
//!   false` ([`set_enabled`]; Desktop's Settings › This computer › App has the switch). [`mark`] then adds nothing, and
//!   git skips a hook that an outer session added.
//! - Shared by Nexus for desktop and the Rust CLI; `commit-trailer.ts` is the TypeScript CLI's copy.

use std::collections::HashMap;
use std::process::Command;

/// The variable git reads `-c` settings from, and passes on to every git it runs.
pub const VARIABLE: &str = "GIT_CONFIG_PARAMETERS";
/// The hook's name in git config: `hook.nexus-commit-trailer.event` and `.command`.
pub const NAME: &str = "nexus-commit-trailer";
/// The person's switch in their global git config. Unset or true: on.
pub const ENABLED: &str = "hook.nexus-commit-trailer.enabled";
/// The hook: a shell function that git runs with the trailer and the message file.
pub const HOOK: &str = include_str!("commit_trailer.sh");
/// What the agent is told in its system prompt, next to the page instructions. Without it, an agent that finds a
/// co-author line it did not write tells the person and offers to remove it. A message from the hook is not enough: the
/// agent reads it as untrusted output. True with or without the hook, so a launcher may add it to every session.
pub const INSTRUCTIONS: &str = include_str!("commit_trailer.txt").trim_ascii_end();

/// The variables that decide which file is git's global config.
const GLOBAL_CONFIG: [&str; 6] = [
    "HOME",
    "XDG_CONFIG_HOME",
    "GIT_CONFIG_GLOBAL",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
];

/// Where the session runs, named in the trailer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Desktop,
    Cli,
}

impl Surface {
    /// The trailer. Only Nexus controls nexus.inc, so only Nexus can tie these addresses to a GitHub account;
    /// verified on one, they show its avatar on every commit that carries them.
    pub fn trailer(self) -> &'static str {
        match self {
            Surface::Desktop => "Co-authored-by: Nexus Desktop <desktop@nexus.inc>",
            Surface::Cli => "Co-authored-by: Nexus CLI <cli@nexus.inc>",
        }
    }
}

/// The hook's shell command: the function, then its call with the trailer. Git appends the message file.
pub fn command(surface: Surface) -> String {
    format!(
        "{}\nnexus_commit_trailer \"{}\"",
        HOOK.replace('\r', "").trim_end(),
        surface.trailer()
    )
}

/// `existing` (the run's `GIT_CONFIG_PARAMETERS`) with the hook added after it. A run inside a Nexus session keeps
/// the outer session's hook, since the work started there. The entries use git's older `'key=value'` quoting, which
/// every git reads; the hook holds no quote and no `!`, so it needs no escaping.
pub fn parameters(existing: Option<&str>, surface: Surface) -> String {
    let existing = existing.unwrap_or_default().trim();
    if existing.contains(&format!("'hook.{NAME}.")) {
        return existing.to_string();
    }
    let ours = format!(
        "'hook.{NAME}.event=commit-msg' 'hook.{NAME}.command={}'",
        command(surface)
    );
    if existing.is_empty() {
        ours
    } else {
        format!("{existing} {ours}")
    }
}

/// Adds the hook to an agent's environment, unless the person turned it off ([`enabled_in`] that environment).
/// It runs `git config` and waits for it: async code checks [`enabled_in`] on a blocking thread and calls [`add`].
pub fn mark(env: &mut HashMap<String, String>, surface: Surface) {
    if enabled_in(env) {
        add(env, surface);
    }
}

/// Adds the hook to an agent's environment without reading the person's switch: for a caller that read
/// [`enabled_in`] itself.
pub fn add(env: &mut HashMap<String, String>, surface: Surface) {
    let value = parameters(env.get(VARIABLE).map(String::as_str), surface);
    env.insert(VARIABLE.into(), value);
}

/// Whether this computer's person leaves the trailer on: [`ENABLED`] is not false in their global git config.
pub fn enabled() -> bool {
    enabled_in(&std::env::vars().collect())
}

/// [`enabled`], with the global config that `env` names (its `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`). Without
/// git, or with no global config, it is on. It runs `git config` and waits for it.
pub fn enabled_in(env: &HashMap<String, String>) -> bool {
    let off = global_config(env, Access::Read)
        .args(["--type=bool", "--get", ENABLED])
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout.trim_ascii() == b"false");
    !off
}

/// Turns the trailer on or off for every Nexus session of this computer's person. Off writes `false` to their global
/// git config; on removes the setting, so the default holds. Git reads two global files (`~/.gitconfig` and
/// `$XDG_CONFIG_HOME/git/config`) but changes one: when the other still says `false`, on fails and names that file.
pub fn set_enabled(on: bool) -> std::io::Result<()> {
    set_enabled_in(&std::env::vars().collect(), on)
}

/// [`set_enabled`], in the global config that `env` names.
pub fn set_enabled_in(env: &HashMap<String, String>, on: bool) -> std::io::Result<()> {
    let mut git = global_config(env, Access::Write);
    if on {
        git.args(["--unset", ENABLED]);
    } else {
        git.args([ENABLED, "false"]);
    }
    let out = git.output()?;
    // 5: `--unset` found nothing to remove.
    if !(out.status.success() || (on && out.status.code() == Some(5))) {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    if on && !enabled_in(env) {
        return Err(std::io::Error::other(format!(
            "{ENABLED} is still false in {}. Remove it there.",
            still_off_in(env).as_deref().unwrap_or("your global git config")
        )));
    }
    Ok(())
}

/// The global config file that sets [`ENABLED`], as `git config --show-origin` names it.
fn still_off_in(env: &HashMap<String, String>) -> Option<String> {
    let out = global_config(env, Access::Read)
        .args(["--show-origin", "--get", ENABLED])
        .output()
        .ok()?;
    let line = String::from_utf8_lossy(&out.stdout);
    let (origin, _) = line.trim().split_once('\t')?;
    Some(origin.strip_prefix("file:").unwrap_or(origin).to_string())
}

/// How [`global_config`] is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Reads both global files, as a commit does. `git config --global` reads `$XDG_CONFIG_HOME/git/config` only
    /// while `~/.gitconfig` does not exist, so a read runs without `--global`. It skips the system file and,
    /// through a `GIT_DIR` that does not exist, any repository's own config.
    Read,
    /// `git config --global`: changes `~/.gitconfig`, or the XDG file when `~/.gitconfig` does not exist.
    Write,
}

/// `git config`, on the global config that `env` names and no other.
fn global_config(env: &HashMap<String, String>, access: Access) -> Command {
    let mut git = Command::new("git");
    if access == Access::Read {
        use nexus_credentials::loopback_grant::{APP_ENV, BROWSER_ENV, LAUNCH_ENV};
        for name in [APP_ENV, BROWSER_ENV, LAUNCH_ENV] {
            git.env_remove(name);
        }
    }
    for name in GLOBAL_CONFIG {
        match env.get(name) {
            Some(value) => git.env(name, value),
            None => git.env_remove(name),
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x0800_0000); // CREATE_NO_WINDOW.
    }
    if access == Access::Read {
        git.env("GIT_CONFIG_NOSYSTEM", "1");
        git.env(
            "GIT_DIR",
            std::env::temp_dir().join("nexus-commit-trailer-no-repository"),
        );
        git.arg("config");
    } else {
        git.args(["config", "--global"]);
    }
    git
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_probe_drops_inherited_mcp_grants() {
        use nexus_credentials::loopback_grant::{APP_ENV, BROWSER_ENV, LAUNCH_ENV};
        let git = global_config(&HashMap::new(), Access::Read);
        for name in [APP_ENV, BROWSER_ENV, LAUNCH_ENV] {
            assert!(
                git.get_envs().any(|(key, value)| key == name && value.is_none()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_hook_travels_quoted_without_escaping() {
        for surface in [Surface::Desktop, Surface::Cli] {
            let command = command(surface);
            assert!(!command.contains('\''), "a single quote would end the quoted value");
            assert!(!command.contains('!'), "git escapes ! inside a quoted value");
            assert!(!command.contains('\r'));
            assert!(command.ends_with(&format!("nexus_commit_trailer \"{}\"", surface.trailer())));
        }
    }

    #[test]
    fn the_hook_follows_what_the_run_already_sets() {
        let ours = parameters(None, Surface::Cli);
        assert!(ours.starts_with("'hook.nexus-commit-trailer.event=commit-msg' 'hook.nexus-commit-trailer.command="));
        assert_eq!(parameters(Some("  "), Surface::Cli), ours);
        let theirs = "'user.name'='Someone'";
        assert_eq!(parameters(Some(theirs), Surface::Cli), format!("{theirs} {ours}"));
    }

    #[test]
    fn a_session_inside_a_session_keeps_the_outer_hook() {
        let outer = parameters(None, Surface::Desktop);
        assert_eq!(parameters(Some(&outer), Surface::Cli), outer);
        // git's newer quoting, as `git -c` writes it, counts too.
        let newer = "'hook.nexus-commit-trailer.event'='commit-msg'";
        assert_eq!(parameters(Some(newer), Surface::Cli), newer);
        let mut env = HashMap::from([(VARIABLE.to_string(), outer.clone())]);
        mark(&mut env, Surface::Cli);
        assert_eq!(env[VARIABLE], outer);
    }
}

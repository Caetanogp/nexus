//! A coding agent that is not installed or not signed in, as a setup line (`crate::setup`, board P3 of "Desktop ·
//! Setup that blocks an action"). Install and the agent's own sign-in run in the Workbench terminal, where the person
//! sees them; an agent that Nexus signs in itself (Claude, Codex) uses the browser sign-in of Settings › Agents and plans.
//! "Agents and plans ›" opens that agent's section. Never red: this is setup, not a failure.

use gpui_kit::assets::IconName as Lucide;
use nexus_workbench::event::SessionAgent;

use super::{Fix, FixKey, SetupLine, SignIn, TerminalStep};
use nexus_desktop_agents::Mode;
use nexus_desktop_models::page_id::PageId;

/// What an agent lacks, read from an error's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// Not installed. `here`: on this computer, where the Workbench can install it.
    Missing { here: bool },
    /// Not signed in to its own account.
    SignedOut,
}

/// What an agent lacks, when `error` says it: the launch's "… is not installed on this computer. Install it with …",
/// nexus-host's "… on this machine", and the agent's own "… is not signed in (…)" (`acp.rs`) or "… is not signed in.
/// Run `agy` …". A server's Nexus sign-in ("This machine is not signed in to Nexus") is not the agent's.
pub fn gap(error: &str) -> Option<Gap> {
    if error.contains(" is not installed on this computer") {
        Some(Gap::Missing { here: true })
    } else if error.contains(" is not installed on this machine") {
        Some(Gap::Missing { here: false })
    } else if error.contains(" is not signed in (") || error.contains(" is not signed in. Run ") {
        Some(Gap::SignedOut)
    } else {
        None
    }
}

/// The anchor of the agent's section in Settings › Agents and plans (`pages/agents.rs`).
pub fn anchor(agent: SessionAgent) -> &'static str {
    nexus_desktop_agents::ui(agent).settings_anchor()
}

/// The vendor's install command for this computer or a server.
pub fn install_command(agent: SessionAgent, here: bool) -> Option<&'static str> {
    agent.coding().map(|coding| {
        if here {
            coding.local_install_command()
        } else {
            coding.entry().install.command
        }
    })
}

/// "Codex is not installed on this computer. Install it with `npm i -g @openai/codex`, then try again.": what a
/// step says when it needs an agent that is missing. It is the launch's own sentence, so [`gap`] reads it and the
/// places that draw a setup line offer Install.
pub fn not_installed(agent: SessionAgent) -> String {
    let name = nexus_workbench::driver::label(agent);
    // The sentence is for the person to read and copy from: the form that works typed in their own terminal.
    match copy_command(agent, true) {
        Some(command) => {
            format!("{name} is not installed on this computer. Install it with `{command}`, then try again.")
        }
        None => {
            format!("{name} is not installed on this computer. Install it in Settings › Coding agents, then try again.")
        }
    }
}

/// The install command shown to a person to copy: [`install_command`] is what the Workbench runs, and on Windows it
/// is written for `cmd.exe`, which PowerShell does not read.
pub fn copy_command(agent: SessionAgent, here: bool) -> Option<&'static str> {
    agent.coding().map(|coding| {
        if here {
            coding.copy_install_command()
        } else {
            coding.entry().install.command
        }
    })
}

/// The agent's own sign-in command, run in a terminal (`agy`, `codex login`).
pub fn login_command(agent: SessionAgent) -> Option<&'static str> {
    agent.coding().map(|coding| coding.entry().sign_in.login)
}

/// Whether Nexus signs the agent in itself, from Settings › Agents and plans (`connect_on_open`).
pub fn signs_in_here(agent: SessionAgent) -> bool {
    nexus_desktop_agents::ui(agent).login_args(None, Mode::Browser).is_ok()
}

/// The name of the Settings page that holds each agent's setup, as its row in the Settings sidebar and its heading
/// say it. A person finds the page by this name, so every setup line and sentence that points there uses it. A test in
/// the desktop (`settings_registry`) keeps it equal to the page's title.
pub const SETTINGS_PAGE: &str = "Agents and plans";

/// The setup line's link to the agent's section: [`SETTINGS_PAGE`] and a chevron.
pub const SETTINGS_LINK: &str = "Agents and plans ›";

/// [`SETTINGS_LINK`]: the agent's section in Settings.
pub fn open_agent(agent: SessionAgent) -> Fix {
    Fix::open_at(PageId::Agents, anchor(agent))
}

/// Install `command` in the Workbench terminal, in a tab named after the agent.
pub fn install_fix(agent: SessionAgent, command: impl Into<String>) -> Fix {
    let mut step = TerminalStep::new(command);
    step.name = Some(format!("Install {}", nexus_workbench::driver::label(agent)));
    step.installs = Some(agent);
    Fix::RunInTerminal(step)
}

/// The agent's sign-in: Nexus's browser sign-in where it has one, else its own command in the Workbench terminal.
pub fn sign_in_fix(agent: SessionAgent) -> Option<Fix> {
    if signs_in_here(agent) {
        return Some(Fix::SignIn(SignIn::Agent(agent)));
    }
    let mut step = TerminalStep::new(login_command(agent)?);
    step.name = Some(format!("Sign in to {}", nexus_workbench::driver::label(agent)));
    Some(Fix::RunInTerminal(step))
}

/// "Codex isn't installed on this computer.", with Install when the Workbench can run `install`, and "Agents and plans ›"
/// when `settings` (the agent is this computer's). The command shows under the line with Copy
/// (`workspace/agent_setup.rs`).
pub fn missing_line(
    key: impl Into<FixKey>,
    agent: SessionAgent,
    place: &str,
    install: Option<&str>,
    settings: bool,
) -> SetupLine {
    let name = nexus_workbench::driver::label(agent);
    let mut line = SetupLine::new(
        key,
        Lucide::SquareTerminal,
        format!("{name} isn't installed on {place}."),
    );
    match install {
        Some(command) => line = line.fix("Install", install_fix(agent, command)),
        None => line = line.why("Install it there, then try again."),
    }
    if settings {
        line = line.fix(SETTINGS_LINK, open_agent(agent));
    }
    line
}

/// "Antigravity isn't signed in.", with `sign_in` (the agent's own, [`sign_in_fix`], when `None`), then "Coding
/// agents ›" when `settings` and Sign in does not open them already.
pub fn signed_out_line(
    key: impl Into<FixKey>,
    agent: SessionAgent,
    what: String,
    sign_in: Option<Fix>,
    settings: bool,
) -> SetupLine {
    let here = signs_in_here(agent);
    let mut line = SetupLine::new(key, Lucide::KeyRound, what).why(if here {
        "Sign-in opens your browser. Nexus never sees the password."
    } else {
        "Sign-in runs in the terminal. Nexus never sees the password."
    });
    if let Some(fix) = sign_in.or_else(|| sign_in_fix(agent)) {
        line = line.fix("Sign in", fix);
    }
    if settings && !here {
        line = line.fix(SETTINGS_LINK, open_agent(agent));
    }
    line
}

/// Whether a press of `fix` starts something whose end resumes the blocked action: a terminal step or a sign-in.
pub fn resumes(fix: &Fix) -> bool {
    matches!(fix, Fix::RunInTerminal(_) | Fix::SignIn(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "grok")]
    #[test]
    fn grok_install_uses_the_destinations_shell() {
        let server = Some("curl -fsSL https://x.ai/cli/install.sh | bash");
        let local = if cfg!(windows) {
            Some("irm https://x.ai/cli/install.ps1 | iex")
        } else {
            server
        };
        assert_eq!(install_command(nexus_desktop_agents::grok_for_test(), true), local);
        assert_eq!(install_command(nexus_desktop_agents::grok_for_test(), false), server);
    }

    #[test]
    fn the_errors_name_what_the_agent_lacks() {
        assert_eq!(
            gap("Codex is not installed on this computer. Install it with `npm i -g @openai/codex`, then try again."),
            Some(Gap::Missing { here: true })
        );
        assert_eq!(
            gap("Codex is not installed on this machine. Install it with `npm i -g @openai/codex`, then try again."),
            Some(Gap::Missing { here: false })
        );
        assert_eq!(
            gap("Antigravity is not signed in. Run `agy` to sign in."),
            Some(Gap::SignedOut)
        );
        // A server's Nexus sign-in is P4's, and anything else stays an error.
        assert_eq!(
            gap("This machine is not signed in to Nexus, so Codex can't start here."),
            None
        );
        assert_eq!(gap("Codex could not start: the folder is gone."), None);
    }

    #[test]
    fn the_missing_agent_is_named_and_the_launch_gap_reads_it() {
        for agent in [SessionAgent::Claude, SessionAgent::Codex] {
            let said = not_installed(agent);
            assert!(said.starts_with(nexus_workbench::driver::label(agent)), "{said}");
            // The sentence is read and copied by the person: the form for their own terminal. On Windows that
            // is not the `cmd.exe` form the Workbench runs (`nexus-agents`' tests cover both Windows strings).
            assert!(said.contains(copy_command(agent, true).unwrap()), "{said}");
            assert_eq!(gap(&said), Some(Gap::Missing { here: true }));
        }
    }

    #[test]
    fn claude_and_codex_sign_in_here_and_the_others_in_the_terminal() {
        assert!(matches!(
            sign_in_fix(SessionAgent::Codex),
            Some(Fix::SignIn(SignIn::Agent(SessionAgent::Codex)))
        ));
        assert!(matches!(
            sign_in_fix(SessionAgent::Claude),
            Some(Fix::SignIn(SignIn::Agent(SessionAgent::Claude)))
        ));
        let Some(Fix::RunInTerminal(step)) = sign_in_fix(SessionAgent::Antigravity) else {
            panic!("agy signs in in the terminal");
        };
        assert_eq!(step.command, "agy");
        assert_eq!(step.name.as_deref(), Some("Sign in to Antigravity"));
        // Nexus's own agent signs in with Nexus.
        assert!(sign_in_fix(SessionAgent::Nexus).is_none());
    }

    #[test]
    fn install_runs_the_vendor_command_in_a_named_tab() {
        let command = install_command(SessionAgent::Codex, true).expect("Codex installs with its vendor's command");
        let Fix::RunInTerminal(step) = install_fix(SessionAgent::Codex, command) else {
            panic!("install runs in the terminal");
        };
        assert_eq!(step.command, command);
        assert_eq!(step.name.as_deref(), Some("Install Codex"));
        assert_eq!(step.cwd, None);
        assert!(install_command(SessionAgent::Nexus, true).is_none());
    }

    /// Why an install step names the agent it installs (`TerminalStep::installs`): with a download that fails, the
    /// installer's own command still ends 0, since the pipe ends with the status of the shell that reads it.
    #[cfg(unix)]
    #[test]
    fn a_failed_download_through_the_installer_pipe_still_exits_0() {
        use std::os::unix::fs::PermissionsExt;
        let bin = std::env::temp_dir().join(format!("nexus-install-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&bin).unwrap();
        let curl = bin.join("curl");
        std::fs::write(&curl, "#!/bin/sh\necho 'curl: (7) Failed to connect' >&2\nexit 7\n").unwrap();
        std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();

        let command = install_command(SessionAgent::Claude, true).expect("Claude installs with its vendor's command");
        let run = nexus_workbench::process::command("/bin/sh")
            .args(["-c", command])
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        std::fs::remove_dir_all(&bin).ok();
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("curl: (7)"),
            "the planted curl ran"
        );
        assert!(
            run.status.success(),
            "a pipe hides the failed download: {:?}",
            run.status
        );
    }

    #[test]
    fn every_agent_has_its_own_anchor() {
        let anchors: std::collections::HashSet<_> = SessionAgent::ALL.into_iter().map(anchor).collect();
        assert_eq!(anchors.len(), SessionAgent::ALL.len());
        assert!(matches!(
            open_agent(SessionAgent::Codex),
            Fix::Open {
                page: PageId::Agents,
                focus: Some("agent-codex"),
                ..
            }
        ));
    }
}

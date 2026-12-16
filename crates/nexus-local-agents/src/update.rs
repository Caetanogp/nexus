use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use nexus_agents::Agent;

use crate::install_method::{BrewKind, InstallMethod, Installation, PackageManager, PacmanSource};

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;

const CODEX_INSTALLER: &str = "https://chatgpt.com/codex/install.sh";
const CODEX_NPM_PACKAGE: &str = "@openai/codex@latest";
const CLAUDE_NPM_PACKAGE: &str = "@anthropic-ai/claude-code@latest";
const NATIVE_ARGUMENT: &str = "update";
const OPENCODE_ARGUMENT: &str = "upgrade";
const NPM_ARGUMENTS: [&str; 3] = ["i", "-g", "--prefix"];
const NPM_PROGRAM: &str = if cfg!(windows) { "npm.cmd" } else { "npm" };
const UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePlan {
    Run(UpdateCommand),
    Show { text: String, command: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCommand {
    agent: Agent,
    installation: Installation,
    action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Native(&'static str),
    Npm(PathBuf),
    CodexInstaller(PathBuf),
}

pub fn plan_for_installation(agent: Agent, installation: &Installation, version: Option<&str>) -> UpdatePlan {
    plan(agent, installation, version, installation.writable())
}

fn plan(agent: Agent, installation: &Installation, version: Option<&str>, writable: bool) -> UpdatePlan {
    use InstallMethod as Method;

    let name = agent.entry().identity.name;
    let show = |text: &str, command: Option<String>| UpdatePlan::Show {
        text: text.to_owned(),
        command,
    };
    let terminal = |command: String| show(&format!("Update {name} in your terminal."), Some(command));
    let managed = |manager: &str| show(&format!("Update {name} with {manager}."), None);
    let opencode_method = |method: &str| {
        terminal(format!(
            "{} --method {method}",
            native_command(&installation.launcher, OPENCODE_ARGUMENT)
        ))
    };
    let opencode_package = version.and_then(|version| match version.split('.').next()? {
        "1" => Some("opencode-ai"),
        "2" => Some("@opencode/cli"),
        _ => None,
    });
    let managed_node = |manager: &str, command: &str| match agent {
        Agent::Claude => terminal(format!("{command} {CLAUDE_NPM_PACKAGE}")),
        Agent::Codex => terminal(format!("{command} {CODEX_NPM_PACKAGE}")),
        Agent::Antigravity | Agent::Grok | Agent::Opencode => managed(manager),
    };
    let run = |action| {
        UpdatePlan::Run(UpdateCommand {
            agent,
            installation: installation.clone(),
            action,
        })
    };
    let native = |expected, argument| {
        if agent != expected {
            show(&format!("Update {name} with its installer."), None)
        } else if writable {
            run(Action::Native(argument))
        } else {
            terminal(native_command(&installation.launcher, argument))
        }
    };
    match &installation.method {
        Method::SystemPackage(owner) => {
            let (source, command) = match owner.manager {
                PackageManager::Pacman(PacmanSource::Foreign) => {
                    let examples: Vec<_> = [("paru", "paru -Syu"), ("yay", "yay -Syu")]
                        .into_iter()
                        .filter_map(|(tool, command)| find_tool(&installation.context.path, tool).map(|_| command))
                        .collect();
                    let mut text = format!(
                        "{name} uses the foreign pacman package {}. Update it with the AUR helper or makepkg you used to install it.",
                        owner.package
                    );
                    if !examples.is_empty() {
                        text.push_str(" Commands for installed helpers are shown below as examples.");
                    }
                    return show(&text, (!examples.is_empty()).then(|| examples.join("\n")));
                }
                PackageManager::Pacman(PacmanSource::Unknown) => {
                    return show(
                        &format!(
                            "{name} uses the pacman package {}. Check its source before updating it.",
                            owner.package
                        ),
                        None,
                    );
                }
                PackageManager::Pacman(PacmanSource::Repository) => ("the Arch package", "sudo pacman -Syu"),
                PackageManager::Apt => ("the APT package", "sudo apt update && sudo apt upgrade"),
                PackageManager::Dnf => ("the RPM package", "sudo dnf upgrade --refresh"),
                PackageManager::Apk => ("the Alpine package", "sudo apk update && sudo apk upgrade"),
            };
            let version = version.map_or(String::new(), |v| format!(" {v}"));
            show(
                &format!(
                    "{name}{version} comes from {source} {}. Update it in your terminal.",
                    owner.package
                ),
                Some(command.into()),
            )
        }
        Method::Homebrew(kind) => match agent {
            Agent::Claude => terminal("brew upgrade claude-code".into()),
            Agent::Codex => terminal(
                match kind {
                    BrewKind::Formula => "brew upgrade codex",
                    BrewKind::Cask => "brew upgrade --cask codex",
                }
                .into(),
            ),
            Agent::Opencode => {
                let cask = if *kind == BrewKind::Cask { " --cask" } else { "" };
                let package = opencode_brew_package(&installation.binary);
                terminal(format!("brew upgrade{cask} {package}"))
            }
            Agent::Antigravity | Agent::Grok => managed("Homebrew"),
        },
        Method::Npm { prefix } => match agent {
            Agent::Claude if writable => run(Action::Native(NATIVE_ARGUMENT)),
            Agent::Codex if writable => run(Action::Npm(prefix.clone())),
            Agent::Claude => show(
                "The npm installation folder is read-only. Update Claude Code from a terminal with write access.",
                Some(native_command(&installation.launcher, NATIVE_ARGUMENT)),
            ),
            Agent::Codex => show(
                "The npm installation folder is read-only. Update Codex from a terminal with write access.",
                Some(format!(
                    "npm {} {} {CODEX_NPM_PACKAGE}",
                    NPM_ARGUMENTS.join(" "),
                    shell_path(prefix)
                )),
            ),
            Agent::Opencode => opencode_package.map_or_else(
                || managed("npm"),
                |package| terminal(format!("npm update -g --prefix {} {package}", shell_path(prefix))),
            ),
            Agent::Antigravity | Agent::Grok => managed("npm"),
        },
        Method::ClaudeInstaller => native(Agent::Claude, NATIVE_ARGUMENT),
        Method::GrokInstaller => native(Agent::Grok, NATIVE_ARGUMENT),
        Method::AntigravityInstaller => native(Agent::Antigravity, NATIVE_ARGUMENT),
        Method::OpencodeInstaller => native(Agent::Opencode, OPENCODE_ARGUMENT),
        Method::CodexInstaller { root } => match agent {
            Agent::Codex if cfg!(unix) && writable => run(Action::CodexInstaller(root.clone())),
            Agent::Codex
                if cfg!(unix)
                    && installation.launcher != installation.binary
                    && installation.launcher.file_name() == Some(std::ffi::OsStr::new("codex")) =>
            {
                terminal(codex_installer_command(installation, root))
            }
            Agent::Codex => show("Update Codex with its installer.", None),
            Agent::Claude | Agent::Antigravity | Agent::Grok | Agent::Opencode => {
                show(&format!("Update {name} with its installer."), None)
            }
        },
        Method::Nix => managed("Nix"),
        Method::Volta if agent == Agent::Opencode => opencode_package.map_or_else(
            || managed("Volta"),
            |package| terminal(format!("volta install {package}@latest")),
        ),
        Method::Volta => managed_node("Volta", "volta install"),
        Method::Bun if agent == Agent::Opencode => opencode_method("bun"),
        Method::Bun => managed_node("Bun", "bun add -g"),
        Method::Pnpm if agent == Agent::Opencode => opencode_method("pnpm"),
        Method::Pnpm => managed_node("pnpm", "pnpm add -g"),
        Method::Cargo => managed("Cargo"),
        Method::Mise if agent == Agent::Opencode => terminal("mise upgrade opencode".into()),
        Method::Mise => managed("mise"),
        Method::WinGet => match agent {
            Agent::Claude => terminal("winget upgrade --id Anthropic.ClaudeCode --exact".into()),
            Agent::Codex => terminal("winget upgrade --id OpenAI.Codex --exact".into()),
            Agent::Antigravity | Agent::Grok | Agent::Opencode => managed("WinGet"),
        },
        Method::Unknown => show(&format!("Update {name} the same way you installed it."), None),
    }
}

fn opencode_brew_package(binary: &Path) -> &'static str {
    for path in binary.ancestors() {
        if path.file_name() == Some("opencode-v2".as_ref())
            && matches!(
                path.parent()
                    .and_then(Path::file_name)
                    .and_then(std::ffi::OsStr::to_str),
                Some("Cellar" | "Caskroom")
            )
        {
            return "opencode-v2";
        }
    }
    "opencode"
}

fn codex_installer_command(installation: &Installation, root: &Path) -> String {
    let bin = installation.launcher.parent().map_or(String::new(), shell_path);
    let home = root.parent().and_then(Path::parent).map_or(String::new(), shell_path);
    format!("curl -fsSL {CODEX_INSTALLER} | CODEX_INSTALL_DIR={bin} CODEX_HOME={home} sh")
}

fn native_command(path: &Path, argument: &str) -> String {
    let invoke = if cfg!(windows) { "& " } else { "" };
    format!("{invoke}{} {argument}", shell_path(path))
}

fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        format!("'{}'", path.replace('\'', "''"))
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

impl UpdateCommand {
    pub async fn execute(&self, mut path: Vec<PathBuf>) -> Result<(), String> {
        let planned = self.installation.clone();
        let agent = self.agent;
        let current =
            tokio::task::spawn_blocking(move || Installation::detect(agent, &planned.launcher, planned.context))
                .await
                .map_err(|_| "The installation could not be checked. Press Update again.".to_owned())?;
        self.check_installation(&current)?;
        if !matches!(self.action, Action::CodexInstaller(_))
            && let Some(dir) = self.installation.launcher.parent()
        {
            path.insert(0, dir.to_path_buf());
        }
        match tokio::time::timeout(UPDATE_TIMEOUT, self.execute_with_path(&path)).await {
            Ok(result) => result,
            Err(_) => Err("The update did not finish in ten minutes.".into()),
        }
    }

    fn check_installation(&self, current: &Installation) -> Result<(), String> {
        if current.method != self.installation.method || current.binary != self.installation.binary {
            return Err(self.changed_message());
        }
        Ok(())
    }

    fn changed_message(&self) -> String {
        format!(
            "{} changed since this page opened. Use the update options on this row.",
            self.agent.entry().identity.name
        )
    }

    async fn execute_with_path(&self, dirs: &[PathBuf]) -> Result<(), String> {
        let install = &self.installation;
        if install.launcher.canonicalize().ok().as_ref() != Some(&install.binary) {
            return Err(self.changed_message());
        }
        if !install.writable() {
            return Err("The installation folder is read-only. Update the agent in your terminal.".into());
        }
        let path = std::env::join_paths(dirs.iter().filter(|dir| dir.is_absolute()))
            .map_err(|error| format!("The update could not read PATH ({error})."))?;
        let output = match self.commands(&path, |name| find_tool(dirs, name))? {
            Commands::Single(mut command) => command.output().await,
            Commands::Installer { download, shell, root } => {
                run_codex_installer(install, &root, download, *shell).await
            }
        }
        .map_err(|error| format!("The update could not run ({error})."))?;
        output_result(output)
    }

    fn commands(&self, path: &std::ffi::OsStr, tool: impl Fn(&str) -> Option<PathBuf>) -> Result<Commands, String> {
        Ok(match &self.action {
            Action::Native(argument) => {
                let mut command = updater(&self.installation.launcher, path)?;
                command.arg(argument);
                Commands::Single(command)
            }
            Action::Npm(prefix) => {
                let npm = tool(NPM_PROGRAM).ok_or_else(|| {
                    "npm was not found. Update Codex in a terminal where npm is available.".to_owned()
                })?;
                let mut command = updater(&npm, path)?;
                command.args(NPM_ARGUMENTS).arg(prefix).arg(CODEX_NPM_PACKAGE);
                Commands::Single(command)
            }
            Action::CodexInstaller(root) => {
                let required =
                    |name| tool(name).ok_or_else(|| format!("The update could not run. {name} was not found on PATH."));
                let mut download = updater(&required("curl")?, path)?;
                download.args(["-fsSL", CODEX_INSTALLER]);
                let shell = updater(&required("sh")?, path)?;
                Commands::Installer {
                    download,
                    shell: Box::new(shell),
                    root: root.clone(),
                }
            }
        })
    }
}

enum Commands {
    Single(tokio::process::Command),
    Installer {
        download: tokio::process::Command,
        shell: Box<tokio::process::Command>,
        root: PathBuf,
    },
}

fn find_tool(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| crate::is_executable(file))
}

fn is_elevator(program: &Path) -> bool {
    program.file_stem().is_some_and(|name| {
        ["sudo", "doas", "pkexec"]
            .iter()
            .any(|elevator| name.eq_ignore_ascii_case(elevator))
    })
}

fn updater(program: &Path, path: &std::ffi::OsStr) -> Result<tokio::process::Command, String> {
    if is_elevator(program) {
        return Err("Update the agent in your terminal.".into());
    }
    let raw = crate::command(program);
    #[cfg(windows)]
    let raw = {
        use std::os::windows::process::CommandExt;
        let mut raw = raw;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        raw.creation_flags(CREATE_NO_WINDOW);
        raw
    };
    let mut command = tokio::process::Command::from(raw);
    command.env("PATH", path).stdin(Stdio::null()).kill_on_drop(true);
    Ok(command)
}

async fn run_codex_installer(
    install: &Installation,
    root: &Path,
    mut download: tokio::process::Command,
    mut shell: tokio::process::Command,
) -> std::io::Result<Output> {
    let download = download.output().await?;
    if !download.status.success() {
        return Ok(download);
    }
    let mut script = tempfile::tempfile()?;
    script.write_all(&download.stdout)?;
    script.rewind()?;
    shell
        .stdin(Stdio::from(script))
        .env_remove("CODEX_RELEASE")
        .env_remove("CODEX_INSTALL_DEFER_SELECTION")
        .env("CODEX_NON_INTERACTIVE", "true")
        .env("CODEX_INSTALL_DAEMON_ONLY", "0");
    if let Some(bin_dir) = install.launcher.parent() {
        shell.env("CODEX_INSTALL_DIR", bin_dir);
    }
    if let Some(home) = root.parent().and_then(Path::parent) {
        shell.env("CODEX_HOME", home);
    }
    shell.output().await
}

fn output_result(output: Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let status = output.status;
    let detail = error_detail(&stderr)
        .or_else(|| error_detail(&stdout))
        .map_or_else(|| format!("The update failed ({status})."), str::to_owned);
    Err(detail)
}

fn error_detail(output: &str) -> Option<&str> {
    let mut lines = output.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut last = None;
    for line in &mut lines {
        if line.contains("A complete log of this run can be found in") {
            // npm may print the location on the next line.
            break;
        }
        if line.contains("EACCES") || line.contains(" - GET ") || line.contains("404 Not Found") {
            return Some(line);
        }
        last = Some(line);
    }
    last
}

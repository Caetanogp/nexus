//! `nexus opencode` through an OpenCode server the run owns. OpenCode's TUI is a client of a server: by default the
//! person's background service, which never sees this run's environment. So a TUI run starts its own
//! `opencode serve` on a free loopback port, with a password the CLI chooses, and opens the TUI with `--server`. The
//! CLI then reads the conversation through the same server's API (`session_log/opencode.rs`), and a phone directs the
//! run through it (`control.rs`).
//!
//! When session sync is off, or the server does not start, the TUI runs with `--standalone`: a private server inside
//! the TUI, which takes this run's environment too. Then the phone cannot read the run, and one line says why.

pub mod api;
pub mod control;
#[cfg(test)]
pub(crate) mod fake;
mod form;

use std::collections::HashMap;
use std::io::BufRead as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub use api::Api;

use crate::agents::Conversation;

/// How long the server may take to listen.
const LISTEN: Duration = Duration::from_secs(15);
/// The variable OpenCode's server and its clients read the server's password from.
const PASSWORD_ENV: &str = "OPENCODE_SERVER_PASSWORD";

/// OpenCode's subcommands. Any other first word is the folder the TUI opens.
const SUBCOMMANDS: &[&str] = &[
    "upgrade",
    "update",
    "uninstall",
    "acp",
    "api",
    "debug",
    "auth",
    "mcp",
    "plugin",
    "models",
    "stats",
    "mini",
    "run",
    "session",
    "service",
    "reload",
    "pair",
    "serve",
    "help",
];

/// OpenCode's options that take a value, so their value is not read as a subcommand.
const WITH_VALUE: &[&str] = &[
    "--server",
    "--session",
    "-s",
    "--prompt",
    "--log-level",
    "--completions",
];

/// Whether `args` open OpenCode's TUI on a server the run may choose: no subcommand, no `--help` or `--version`, and
/// no `--server` or `--standalone` of the person's own.
pub fn starts_tui(args: &[String]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let flag = arg.split('=').next().unwrap_or(arg);
        if matches!(
            flag,
            "--server" | "--standalone" | "--help" | "-h" | "--version" | "-v" | "--wizard" | "--completions"
        ) {
            return false;
        }
        if WITH_VALUE.contains(&arg.as_str()) {
            args.next();
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return !SUBCOMMANDS.contains(&arg.as_str());
    }
    true
}

/// Which OpenCode session a TUI run is. `--session <id>` names it. `--continue` leaves it to OpenCode, so the run
/// asks the server for it ([`Api::latest_session`]). Otherwise the CLI picks a new id, which OpenCode creates.
pub fn conversation(args: &[String]) -> Conversation {
    if !starts_tui(args) {
        return Conversation::Unknown;
    }
    let mut args_iter = args.iter();
    while let Some(arg) = args_iter.next() {
        let named = match arg.as_str() {
            "--session" | "-s" => args_iter.next().map(String::as_str),
            "--continue" | "-c" => return Conversation::Unknown,
            _ => arg.strip_prefix("--session="),
        };
        if let Some(id) = named {
            return if api::is_id(id, "ses") {
                Conversation::Known(id.to_string())
            } else {
                Conversation::Unknown
            };
        }
    }
    Conversation::New(format!("ses_{}", uuid::Uuid::new_v4().simple()))
}

/// Whether a TUI run continues OpenCode's latest session (`--continue`).
pub fn continues(args: &[String]) -> bool {
    starts_tui(args) && args.iter().any(|arg| arg == "--continue" || arg == "-c")
}

/// The TUI's arguments as a client of the run's server at `url`, or of its own private server.
pub fn tui_args(url: Option<&str>, args: &[String]) -> Vec<String> {
    let mut out = match url {
        Some(url) => vec!["--server".to_string(), url.to_string()],
        None => vec!["--standalone".to_string()],
    };
    out.extend(args.iter().cloned());
    out
}

/// `--continue` replaced by the session it continues, so the run knows it before OpenCode starts.
pub fn continue_session(args: &[String], id: &str) -> Vec<String> {
    args.iter()
        .flat_map(|arg| match arg.as_str() {
            "--continue" | "-c" => vec!["--session".to_string(), id.to_string()],
            _ => vec![arg.clone()],
        })
        .collect()
}

/// The run's server, when this run reads its session: a TUI run with session sync on. When the server cannot run,
/// `say` gets one line, and the TUI runs on its own private server.
pub fn for_run(
    ctx: &crate::Context,
    bin: &Path,
    args: &[String],
    env: &HashMap<String, String>,
    cwd: &Path,
    say: impl Fn(&str),
) -> Option<Server> {
    if !ctx.interactive || !crate::session_log::enabled(ctx) || !starts_tui(args) {
        return None;
    }
    match Server::start(bin, env, cwd) {
        Ok(server) => Some(server),
        Err(why) => {
            say(&format!("Session sync: off for this run ({why})."));
            None
        }
    }
}

/// The run's `opencode serve`. Dropping it stops the server.
pub struct Server {
    child: Child,
    api: Api,
    url: String,
    password: String,
}

impl Server {
    /// Starts `opencode serve` on a free loopback port with a new password, and waits until it says where it listens.
    pub fn start(bin: &Path, env: &HashMap<String, String>, cwd: &Path) -> Result<Server, String> {
        let password = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let mut child = Command::new(bin)
            .args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
            .env_clear()
            .envs(env)
            .env(PASSWORD_ENV, &password)
            .env("PWD", cwd)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "OpenCode's server did not start".to_string())?;
        let stdout = child.stdout.take().ok_or("OpenCode's server did not start")?;
        let (found, listening) = std::sync::mpsc::channel();
        // Reads the server's output until it ends, so the server never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut found = Some(found);
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(url) = listening_url(&line)
                    && let Some(found) = found.take()
                {
                    let _ = found.send(url);
                }
            }
        });
        let started = Instant::now();
        let url = loop {
            match listening.recv_timeout(Duration::from_millis(100)) {
                Ok(url) => break url,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    stop(&mut child);
                    return Err("OpenCode's server stopped as it started".into());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if !matches!(child.try_wait(), Ok(None)) {
                return Err("OpenCode's server stopped as it started".into());
            }
            if started.elapsed() >= LISTEN {
                stop(&mut child);
                return Err("OpenCode's server did not listen in time".into());
            }
        };
        let api = Api::new(&url, &password)?;
        Ok(Server {
            child,
            api,
            url,
            password,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn api(&self) -> Api {
        self.api.clone()
    }

    /// The TUI's environment: the run's, with the server's password.
    pub fn client_env(&self, env: &HashMap<String, String>) -> HashMap<String, String> {
        let mut env = env.clone();
        env.insert(PASSWORD_ENV.into(), self.password.clone());
        env
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        stop(&mut self.child);
    }
}

/// Asks the server to stop, so it writes the rest of the conversation, and kills it after two seconds.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = nix::unistd::Pid::from_raw(child.id() as i32);
        let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM);
        let asked = Instant::now();
        while matches!(child.try_wait(), Ok(None)) && asked.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The loopback address in `opencode serve`'s "server listening on http://127.0.0.1:PORT".
fn listening_url(line: &str) -> Option<String> {
    let start = line.find("http://127.0.0.1:")?;
    let url: String = line[start..].chars().take_while(|c| !c.is_whitespace()).collect();
    let port = url.strip_prefix("http://127.0.0.1:")?.trim_end_matches('/');
    (!port.is_empty() && port.chars().all(|c| c.is_ascii_digit())).then_some(url)
}

#[cfg(test)]
#[path = "opencode_remote_tests.rs"]
mod tests;

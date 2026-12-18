//! `nexus grok` with Phone control on. Grok's TUI hosts its sessions in a leader process that other Grok clients join
//! through a Unix socket. So the run starts the TUI with `--leader` on a socket of its own, in the CLI's runtime folder,
//! and the CLI joins it as an ACP client (`grok --leader-socket <socket> agent --leader stdio`). A phone directs the run
//! through that client (`control.rs`). The session log reads Grok's own transcript (`session_log/grok.rs`).
//!
//! When Phone control is off, the run is headless, or the session log is off, the TUI runs with `--no-leader` as before.

pub mod control;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the run waits for the leader to stop when it ends.
const STOP: Duration = Duration::from_secs(3);
/// The flag `nexus grok` gives Grok when no leader is wanted.
const NO_LEADER: &str = "--no-leader";

/// Whether Grok's `args`, as `nexus grok` builds them, open the TUI without a leader: not a single prompt (`--single`).
pub fn starts_tui(args: &[String]) -> bool {
    let options = args.iter().take_while(|arg| *arg != "--");
    let mut leaderless = false;
    for arg in options {
        match arg.as_str() {
            "--single" => return false,
            NO_LEADER => leaderless = true,
            _ => {}
        }
    }
    leaderless
}

/// The TUI's arguments: the run's, with the leader on `socket` in place of `--no-leader`.
pub fn tui_args(socket: &Path, args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 2);
    let mut replaced = false;
    for arg in args {
        if !replaced && arg == NO_LEADER {
            replaced = true;
            out.extend([
                "--leader".to_string(),
                "--leader-socket".to_string(),
                socket.display().to_string(),
            ]);
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// The run's leader, when Phone control is on and this run can use it: a TUI run with session sync on.
pub fn for_run(
    ctx: &crate::Context,
    core: &crate::client::Client,
    gateway: &str,
    bin: &Path,
    args: &[String],
    env: &HashMap<String, String>,
    cwd: &Path,
) -> Option<Leader> {
    if !ctx.interactive
        || !crate::session_log::enabled(ctx)
        || !starts_tui(args)
        || !crate::phone_control::on(core, ctx, gateway)
    {
        return None;
    }
    let dir = crate::session_log::dir(ctx).join("run");
    crate::codex_remote::private_dir(&dir).ok()?;
    Some(Leader {
        client: Client {
            bin: bin.to_path_buf(),
            socket: dir.join(format!("grok-{}.sock", uuid::Uuid::new_v4().simple())),
            env: env.clone(),
            cwd: cwd.to_path_buf(),
        },
    })
}

/// How the CLI joins the run's leader as an ACP client.
#[derive(Clone)]
pub struct Client {
    bin: PathBuf,
    socket: PathBuf,
    env: HashMap<String, String>,
    cwd: PathBuf,
}

impl Client {
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Starts `grok agent --leader stdio` on the leader's socket. Dropping the pipe stops it.
    pub fn connect(&self) -> std::io::Result<control::Pipe> {
        let mut child = tokio::process::Command::new(&self.bin)
            .arg("--leader-socket")
            .arg(&self.socket)
            .args(["agent", "--leader", "stdio"])
            .env_clear()
            .envs(&self.env)
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let missing = || std::io::Error::other("Grok's client has no pipes");
        let write = child.stdin.take().ok_or_else(missing)?;
        let read = child.stdout.take().ok_or_else(missing)?;
        Ok(control::Pipe {
            read: Box::new(tokio::io::BufReader::new(read)),
            write: Box::new(write),
            child: Some(child),
        })
    }
}

/// The run's leader socket. Dropping it stops the leader, if the TUI left it running, and removes the socket.
pub struct Leader {
    client: Client,
}

impl Leader {
    pub fn socket(&self) -> &Path {
        &self.client.socket
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }
}

impl Drop for Leader {
    fn drop(&mut self) {
        let client = &self.client;
        let stopping = Command::new(&client.bin)
            .args(["leader", "--leader-socket"])
            .arg(&client.socket)
            .arg("kill")
            .env_clear()
            .envs(&client.env)
            .current_dir(&client.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = stopping {
            let asked = Instant::now();
            while matches!(child.try_wait(), Ok(None)) && asked.elapsed() < STOP {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&client.socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn only_a_tui_run_without_a_leader_takes_the_runs_leader() {
        let tui = args(&[
            "--session-id",
            "s",
            "--no-leader",
            "--permission-mode",
            "default",
            "--",
            "--single",
        ]);
        assert!(starts_tui(&tui), "a prompt after `--` is text");
        assert!(!starts_tui(&args(&["--no-leader", "--single", "--", "hi"])));
        assert!(!starts_tui(&args(&["--permission-mode", "default"])));
        assert_eq!(
            tui_args(Path::new("/run/grok.sock"), &tui),
            args(&[
                "--session-id",
                "s",
                "--leader",
                "--leader-socket",
                "/run/grok.sock",
                "--permission-mode",
                "default",
                "--",
                "--single"
            ])
        );
    }
}

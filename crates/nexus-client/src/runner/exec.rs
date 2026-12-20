//! One dispatch-script run: the process, its output, its time limit.
//!
//! The script is the file itself (its shebang picks the interpreter), run with no arguments and nothing on stdin, in
//! its own process group, so a timeout reaches the cloud CLI it started too. Its stdout and stderr are read line by line.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use std::os::unix::process::ExitStatusExt;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::env::{KILL_GRACE, job_env, time_limit};
use super::output::{Collector, MAX_LINE_BYTES};
use super::protocol::{EXIT_TRY_LATER, Job, JobResult, LOG_TAIL_BYTES, Stream};

/// Exit code when the script cannot be started at all (the shell's "not executable").
const EXIT_NOT_EXECUTABLE: i32 = 126;
/// Exit code when the script file is not there.
const EXIT_NOT_FOUND: i32 = 127;

/// How long a drain waits for output after the script exits: a daemon the script started may hold the pipes open.
const DRAIN: Duration = Duration::from_secs(2);

/// The time a job gets. `Default`: 5 minutes, 10 for a sleep that saves a snapshot, and 10 seconds of grace.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Replaces the job's limit (a test's short one).
    pub timeout: Option<Duration>,
    /// Between SIGTERM and SIGKILL.
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            timeout: None,
            grace: KILL_GRACE,
        }
    }
}

/// How a script ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub exit_code: i32,
    pub timed_out: bool,
    pub result: Option<JobResult>,
    pub log: String,
    pub log_truncated: bool,
}

type Raw = (Stream, Vec<u8>, bool);

/// Reads `reader` a line at a time, each at most [`MAX_LINE_BYTES`] (a longer one is cut, and says so).
async fn pump(reader: impl AsyncRead + Unpin, stream: Stream, out: mpsc::UnboundedSender<Raw>) {
    let mut reader = BufReader::new(reader);
    let mut line: Vec<u8> = Vec::new();
    let mut cut = false;
    let add = |line: &mut Vec<u8>, cut: &mut bool, bytes: &[u8]| {
        let room = MAX_LINE_BYTES - line.len();
        if bytes.len() > room {
            line.extend_from_slice(&bytes[..room]);
            *cut = true;
        } else {
            line.extend_from_slice(bytes);
        }
    };
    loop {
        let chunk = match reader.fill_buf().await {
            Ok(chunk) if !chunk.is_empty() => chunk,
            _ => break,
        };
        let len = chunk.len();
        if let Some(end) = chunk.iter().position(|byte| *byte == b'\n') {
            add(&mut line, &mut cut, &chunk[..end]);
            reader.consume(end + 1);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if out.send((stream, std::mem::take(&mut line), cut)).is_err() {
                return;
            }
            cut = false;
        } else {
            add(&mut line, &mut cut, chunk);
            reader.consume(len);
        }
    }
    if !line.is_empty() {
        let _ = out.send((stream, line, cut));
    }
}

fn signal_group(pid: Option<u32>, signal: Signal) {
    if let Some(pid) = pid.and_then(|pid| i32::try_from(pid).ok()) {
        // The group may be gone already: nothing to do then.
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}

fn spawn(script: &Path, env: Vec<(String, String)>) -> std::io::Result<tokio::process::Child> {
    let mut attempts = 0;
    loop {
        let mut command = Command::new(script);
        command
            .env_clear()
            .envs(env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        match command.spawn() {
            // A script written a moment ago can still be open for writing in a forked sibling: try again.
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 5 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// Runs `script` for `job` and waits for the end. `on_line(stream, line, send)` gets each output line with `secret`
/// removed; `send` is false once 64 KB of this job's lines have gone out (the tail in the result has the rest).
///
/// A job that runs past its limit gets SIGTERM, then SIGKILL after `limits.grace`, and ends as exit 75.
pub async fn run_job(
    script: &Path,
    job: &Job,
    secret: &str,
    limits: Limits,
    mut on_line: impl FnMut(Stream, &str, bool),
) -> Finished {
    let limit = limits.timeout.unwrap_or_else(|| time_limit(job));
    let env = job_env(job, std::env::vars());
    let mut collector = Collector::new(secret);
    let mut streamed = 0usize;
    let mut emit = |collector: &mut Collector, stream: Stream, raw: &[u8], cut: bool| {
        let line = collector.line(raw, cut);
        on_line(stream, &line, streamed < LOG_TAIL_BYTES);
        streamed += line.len() + 1;
    };

    let mut child = match spawn(script, env) {
        Ok(child) => child,
        Err(error) => {
            let code = if error.kind() == std::io::ErrorKind::NotFound {
                EXIT_NOT_FOUND
            } else {
                EXIT_NOT_EXECUTABLE
            };
            let message = format!(
                "nexus runner: could not run {}: {error}. Check that the file exists and is executable.",
                script.display()
            );
            emit(&mut collector, Stream::Stderr, message.as_bytes(), false);
            let (log, log_truncated, result) = collector.finish();
            return Finished {
                exit_code: code,
                timed_out: false,
                result,
                log,
                log_truncated,
            };
        }
    };
    let pid = child.id();
    let (tx, mut rx) = mpsc::unbounded_channel::<Raw>();
    let mut pumps = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        pumps.push(nexus_task::spawn(pump(stdout, Stream::Stdout, tx.clone())));
    }
    if let Some(stderr) = child.stderr.take() {
        pumps.push(nexus_task::spawn(pump(stderr, Stream::Stderr, tx.clone())));
    }
    drop(tx);

    let timer = tokio::time::sleep(limit);
    tokio::pin!(timer);
    let (mut termed, mut killed, mut open) = (false, false, true);
    let status = loop {
        tokio::select! {
            raw = rx.recv(), if open => match raw {
                Some((stream, bytes, cut)) => emit(&mut collector, stream, &bytes, cut),
                None => open = false,
            },
            status = child.wait() => break status,
            _ = &mut timer, if !killed => {
                if termed {
                    signal_group(pid, Signal::SIGKILL);
                    killed = true;
                } else {
                    termed = true;
                    signal_group(pid, Signal::SIGTERM);
                    timer.as_mut().reset(Instant::now() + limits.grace);
                }
            }
        }
    };
    if termed {
        // Whatever the script started and left in its group goes with it.
        signal_group(pid, Signal::SIGKILL);
    }
    let until = Instant::now() + DRAIN;
    while let Ok(Some((stream, bytes, cut))) = tokio::time::timeout_at(until, rx.recv()).await {
        emit(&mut collector, stream, &bytes, cut);
    }
    for pump in pumps {
        pump.abort();
    }

    let exit_code = if termed {
        let note = format!(
            "nexus runner: the job ran past its {} second limit and was stopped",
            limit.as_secs()
        );
        emit(&mut collector, Stream::Stderr, note.as_bytes(), false);
        EXIT_TRY_LATER
    } else {
        match status {
            Ok(status) => status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal))
                .unwrap_or(1),
            Err(_) => 1,
        }
    };
    let (log, log_truncated, result) = collector.finish();
    Finished {
        exit_code,
        timed_out: termed,
        result,
        log,
        log_truncated,
    }
}

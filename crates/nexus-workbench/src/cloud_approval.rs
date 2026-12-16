//! A Claude account's cloud approval: the year-long sign-in that `claude setup-token` makes for machines other than
//! this computer. A cloud machine can't share this computer's Claude login: both would renew it, and each renewal
//! replaces the other's. So each account gets a sign-in of its own for the cloud machines.
//!
//! Nexus runs `claude setup-token` itself, so the person does not open a terminal or paste anything. It needs a
//! terminal: with none it never starts its sign-in. So it runs in a pseudo-terminal, wide enough that the token is
//! never wrapped. It opens the browser itself and serves a callback on localhost, so the person only approves there.
//! It then prints the token, which [`scan`] finds. The token goes to the caller once and is never logged.
//!
//! Checked on 2026-12-16 against Claude Code 2.1.347, with a temporary `CLAUDE_CONFIG_DIR` and a fake browser: with
//! stdin closed and no terminal it hangs; in a pseudo-terminal it prints "Opening browser to sign in…", opens
//! `claude.com/cai/oauth/authorize` with a `localhost` callback, and offers the same page as a link for a browser that
//! did not open. Its screen draws spaces as cursor moves, so text read from it loses its spaces.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use nexus_credentials::plan_sign_in::looks_like_setup_token;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

/// How long the approval may wait for the person.
pub const DEADLINE: Duration = Duration::from_secs(10 * 60);

/// The pseudo-terminal's width: wide enough that no line, the token included, wraps.
const COLUMNS: u16 = 1000;

/// The token's prefix.
const PREFIX: &str = "sk-ant-oat";

/// The hosts the approval's page may be on, and their subdomains.
const HOSTS: [&str; 2] = ["claude.com", "claude.ai"];

/// What the approval said or did.
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// The page to approve on, for a browser that did not open.
    Link(String),
    /// Approved: the token. It is the only copy; the caller saves it.
    Approved(String),
    /// It ended without a token.
    Ended(End),
}

impl std::fmt::Debug for Event {
    /// Never prints a token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Event::Link(link) => f.debug_tuple("Link").field(link).finish(),
            Event::Approved(_) => f.write_str("Approved(…)"),
            Event::Ended(end) => f.debug_tuple("Ended").field(end).finish(),
        }
    }
}

/// How an approval ended without a token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// Claude ended without printing one: the person declined, or the page failed.
    Failed,
    /// [`DEADLINE`] passed.
    TimedOut,
    /// [`Approval::cancel`], or the caller dropped it.
    Cancelled,
    /// Claude Code could not start.
    NotStarted(String),
}

/// What to run.
#[derive(Clone, Debug)]
pub struct Request {
    /// Claude Code.
    pub program: PathBuf,
    /// Arguments before `setup-token`: a wrapper's (a test runs its fake through `/bin/sh`). Empty for Claude Code.
    pub program_args: Vec<String>,
    /// The whole environment. The caller leaves out what bills elsewhere.
    pub env: HashMap<String, String>,
    pub cwd: PathBuf,
    pub deadline: Duration,
}

/// A running approval. Dropping it cancels it.
pub struct Approval {
    cancelled: Arc<AtomicBool>,
}

impl Approval {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

impl Drop for Approval {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts `claude setup-token` on a thread of its own. Its events arrive on the receiver; the last is
/// [`Event::Approved`] or [`Event::Ended`].
pub fn start(request: Request) -> (Approval, UnboundedReceiver<Event>) {
    let (events, received) = unbounded();
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    let spawned = std::thread::Builder::new().name("cloud-approval".into()).spawn({
        let events = events.clone();
        move || run(request, &flag, &events)
    });
    if let Err(error) = spawned {
        let _ = events.unbounded_send(Event::Ended(End::NotStarted(error.to_string())));
    }
    (Approval { cancelled }, received)
}

fn run(request: Request, cancelled: &AtomicBool, events: &UnboundedSender<Event>) {
    let end = match approve(&request, cancelled, events) {
        Ok(Some(token)) => Event::Approved(token),
        Ok(None) if cancelled.load(Ordering::SeqCst) => Event::Ended(End::Cancelled),
        Ok(None) => Event::Ended(End::Failed),
        Err(end) => Event::Ended(end),
    };
    // A receiver gone means nobody waits: the token is dropped here.
    let _ = events.unbounded_send(end);
}

/// Runs the approval until it prints a token (`Some`), ends without one (`None`), or stops early (`Err`).
fn approve(request: &Request, cancelled: &AtomicBool, events: &UnboundedSender<Event>) -> Result<Option<String>, End> {
    let not_started = |error: &dyn std::fmt::Display| End::NotStarted(error.to_string());
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 50,
            cols: COLUMNS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| not_started(&error))?;
    let mut command = CommandBuilder::new(&request.program);
    command.args(&request.program_args);
    command.arg("setup-token");
    command.env_clear();
    for (key, value) in &request.env {
        command.env(key, value);
    }
    command.env("TERM", "xterm-256color");
    command.cwd(&request.cwd);
    let mut child = pair.slave.spawn_command(command).map_err(|error| not_started(&error))?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|error| not_started(&error))?;
    // The reader blocks; it runs on its own thread and hands each read over.
    let (chunks, read) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 || chunks.send(buffer[..count].to_vec()).is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let mut seen = Vec::new();
    let mut link_sent = false;
    let outcome = loop {
        if cancelled.load(Ordering::SeqCst) {
            break Ok(None);
        }
        if started.elapsed() >= request.deadline {
            break Err(End::TimedOut);
        }
        match read.recv_timeout(Duration::from_millis(200)) {
            Ok(chunk) => {
                seen.extend_from_slice(&chunk);
                let found = scan(&String::from_utf8_lossy(&seen));
                if let Some(token) = found.token {
                    break Ok(Some(token));
                }
                if !link_sent && let Some(link) = found.link {
                    link_sent = true;
                    let _ = events.unbounded_send(Event::Link(link));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    // Ended: read what is left, then look once more.
                    while let Ok(chunk) = read.recv_timeout(Duration::from_millis(300)) {
                        seen.extend_from_slice(&chunk);
                    }
                    break Ok(scan(&String::from_utf8_lossy(&seen)).token);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let _ = child.wait();
                break Ok(scan(&String::from_utf8_lossy(&seen)).token);
            }
        }
    };
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.kill();
        let _ = child.wait();
    }
    // The screen held the token: it goes with this buffer.
    seen.fill(0);
    outcome
}

/// What the approval's screen shows so far.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The page to approve on, when it is https on Claude's host.
    pub link: Option<String>,
    /// The token, once it shows.
    pub token: Option<String>,
}

/// Reads the screen: escapes become spaces, so no word glues onto the token. The token is the run of token characters
/// after [`PREFIX`] that [`looks_like_setup_token`] accepts.
pub fn scan(screen: &str) -> Found {
    let text = without_escapes(screen);
    let words = || text.split(|c: char| c.is_whitespace());
    let token = words()
        .filter_map(|word| word.find(PREFIX).map(|at| &word[at..]))
        .map(|word| {
            let end = word
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(word.len());
            &word[..end]
        })
        .find(|token| looks_like_setup_token(token))
        .map(str::to_string);
    let link = words().find(|word| vetted(word)).map(str::to_string);
    Found { link, token }
}

/// Whether `link` is an https page on Claude's sign-in hosts.
fn vetted(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
        && rest.contains("oauth")
}

/// `text` with each terminal escape (CSI, OSC, and the two-byte ones) replaced by a space, and control characters by
/// a space too.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                match chars.next() {
                    // CSI: parameters, then one final byte in @..~.
                    Some('[') => {
                        for c in chars.by_ref() {
                            if ('@'..='~').contains(&c) {
                                break;
                            }
                        }
                    }
                    // OSC: up to BEL or ESC \.
                    Some(']') => {
                        while let Some(c) = chars.next() {
                            if c == '\u{7}' {
                                break;
                            }
                            if c == '\u{1b}' {
                                chars.next_if_eq(&'\\');
                                break;
                            }
                        }
                    }
                    _ => {}
                }
                out.push(' ');
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
#[path = "cloud_approval_tests.rs"]
mod tests;

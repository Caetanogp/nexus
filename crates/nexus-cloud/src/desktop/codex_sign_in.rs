//! Codex's own sign-in on a cloud machine, for a session on the person's ChatGPT plan. This computer's `auth.json`
//! never goes there: its refresh token rotates, so a copy would sign this computer out. Instead the machine runs
//! `codex login --device-auth` over SSH, as GitHub's device sign-in does ([`Cloud::github_login`]), and the code goes to
//! the app's screens on [`EVENT`]. A machine that already has Codex's sign-in (one that woke from sleep) answers at
//! once and shows no code. nexus-host waits for the same file before it starts Codex there.

use super::*;

/// The app's event for the sign-in: `{machine, state: code, code, link, expiresAt}`, then `{machine, state: done}` or
/// `{machine, state: failed, error}`.
pub const EVENT: &str = "cloud:codex";

/// The page OpenAI's device sign-in names, when Codex printed none.
const DEFAULT_LINK: &str = "https://auth.openai.com/codex/device";

/// How long a code lasts when Codex does not say.
const CODE_MINUTES: u64 = 15;

/// What says the machine already has Codex's sign-in, and what says it has no Codex.
const SIGNED_IN: &str = "nexus-codex=signed-in";
const MISSING: &str = "nexus-codex=missing";

/// Codex's device sign-in on the machine, unless it has a sign-in already (`$CODEX_HOME`, else `~/.codex`, as
/// nexus-host looks). The login shell's `PATH` finds a Codex installed for the person, as the host's agents find it.
const CODEX_SIGN_IN: &str = r#"h="${CODEX_HOME:-$HOME/.codex}"
if [ -s "$h/auth.json" ]; then echo "nexus-codex=signed-in"; exit 0; fi
command -v codex >/dev/null 2>&1 || PATH="$("${SHELL:-sh}" -lc 'printf %s "$PATH"' 2>/dev/null):$PATH"
command -v codex >/dev/null 2>&1 || { echo "nexus-codex=missing"; exit 3; }
exec codex login --device-auth 2>&1
"#;

/// What a line of the sign-in says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Said {
    /// The machine has Codex's sign-in already.
    SignedIn,
    /// The machine has no Codex.
    Missing,
    /// The code to enter, the page to enter it on, and how many minutes it lasts.
    Code { code: String, link: String, minutes: u64 },
    /// Any other line: the last one explains a failure.
    Line(String),
}

/// Reads the sign-in's output a line at a time (`codex login --device-auth`, recorded with Codex 0.169).
#[derive(Debug, Default)]
pub(super) struct Reader {
    /// After "Enter this one-time code (expires in N minutes)": the next line is the code.
    code_for: Option<u64>,
    link: Option<String>,
}

impl Reader {
    pub(super) fn feed(&mut self, raw: &str) -> Option<Said> {
        let line = plain(raw);
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        match line {
            SIGNED_IN => return Some(Said::SignedIn),
            MISSING => return Some(Said::Missing),
            _ => {}
        }
        if let Some(minutes) = self.code_for
            && code_like(line)
        {
            self.code_for = None;
            return Some(Said::Code {
                code: line.to_string(),
                link: self.link.clone().unwrap_or_else(|| DEFAULT_LINK.into()),
                minutes,
            });
        }
        let lower = line.to_lowercase();
        if lower.contains("one-time code") {
            self.code_for = Some(expiry_minutes(&lower).unwrap_or(CODE_MINUTES));
            return None;
        }
        if let Some(link) = line.split_whitespace().find_map(openai_link) {
            self.link = Some(link);
            return None;
        }
        Some(Said::Line(line.to_string()))
    }
}

/// `text` without terminal colors and control characters.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: parameters up to one final byte from '@' to '~'.
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// A device code as Codex prints it: `NJSZ-6I2YS`.
fn code_like(text: &str) -> bool {
    (6..=24).contains(&text.len())
        && text.contains('-')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && text.chars().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

/// The minutes in "expires in 15 minutes".
fn expiry_minutes(lower: &str) -> Option<u64> {
    let after = &lower[lower.find("expires in ")? + "expires in ".len()..];
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// `word` when it is an https page of OpenAI's: only such a page is ever opened.
fn openai_link(word: &str) -> Option<String> {
    let word = word.trim_end_matches(['.', ',', ')']);
    let rest = word.strip_prefix("https://")?;
    let host = rest.split(['/', '?']).next()?;
    (host == "openai.com" || host.ends_with(".openai.com")).then(|| word.to_string())
}

/// Follows the sign-in's lines until it ends: emits the code once it shows, and answers how it ended. Stops it when
/// `ended` says the session was ended, and after `limit`.
pub(super) async fn follow(
    mut child: tokio::process::Child,
    machine: &str,
    limit: Duration,
    ended: &(dyn Fn() -> bool + Send + Sync),
    emit: &(dyn Fn(Value) + Send + Sync),
) -> Result<(), String> {
    let mut reader = Reader::default();
    let mut last = String::new();
    let mut signed_in = false;
    if let Some(stdout) = child.stdout.take() {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let started = Instant::now();
        loop {
            if ended() {
                let _ = child.kill().await;
                return Err("The session was ended.".into());
            }
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                let _ = child.kill().await;
                return Err(fail(
                    emit,
                    machine,
                    "The ChatGPT code expired. Start the session again.",
                ));
            }
            // Short reads, so an end of the session is seen within a second.
            let line = match tokio::time::timeout(left.min(Duration::from_secs(1)), lines.next_line()).await {
                Err(_) => continue,
                Ok(Ok(Some(line))) => line,
                Ok(_) => break,
            };
            match reader.feed(&line) {
                Some(Said::SignedIn) => signed_in = true,
                Some(Said::Missing) => {
                    return Err(fail(emit, machine, "Codex is not installed on this cloud machine."));
                }
                Some(Said::Code { code, link, minutes }) => {
                    let expires_at = now_ms() + (minutes * 60_000) as i64;
                    emit(json!({
                        "machine": machine, "state": "code", "code": code, "link": link, "expiresAt": expires_at,
                    }));
                }
                Some(Said::Line(text)) => last = text,
                None => {}
            }
        }
    }
    let ok = child.wait().await.is_ok_and(|status| status.success());
    if !ok {
        let error = if last.is_empty() {
            "The ChatGPT sign-in did not finish.".to_string()
        } else {
            format!("The ChatGPT sign-in did not finish: {last}")
        };
        return Err(fail(emit, machine, &error));
    }
    emit(json!({ "machine": machine, "state": "done", "already": signed_in }));
    Ok(())
}

/// Says the sign-in failed, and answers why.
fn fail(emit: &(dyn Fn(Value) + Send + Sync), machine: &str, error: &str) -> String {
    emit(json!({ "machine": machine, "state": "failed", "error": error }));
    error.to_string()
}

impl Cloud {
    /// Signs Codex in on machine `id` for a session on the ChatGPT plan, and waits until it is signed in: the code
    /// arrives on [`EVENT`] meanwhile. Answers at once when the machine has the sign-in. Fails when the person did not
    /// enter the code within `DEVICE_SIGN_IN_WAIT`, when `ended` says the session was ended, or when the sign-in
    /// changed. The machine wakes first.
    pub async fn codex_sign_in(&self, id: &str, ended: &(dyn Fn() -> bool + Send + Sync)) -> Result<(), String> {
        let owner = self.inner.owner()?;
        let target = self.awake_as(owner, id).await?;
        let mut command = target.command(CODEX_SIGN_IN, &[])?;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let child = command
            .spawn()
            .map_err(|e| format!("Could not run ssh: {e}. Is OpenSSH installed?"))?;
        let inner = self.inner.clone();
        let env = inner.env.clone();
        // Nothing reaches the screens once the person left the sign-in.
        let emit = move |payload: Value| {
            if inner.owns(owner) {
                env.emit(EVENT, payload);
            }
        };
        let limit = nexus_workbench::cloud_agent::DEVICE_SIGN_IN_WAIT;
        follow(child, id, limit, ended, &emit).await?;
        self.inner.still(owner)
    }
}

#[cfg(test)]
#[path = "codex_sign_in_tests.rs"]
mod tests;

//! A project's secrets on a cloud machine. The host asks Nexus for them just in time, with the machine's own key, and
//! puts them only in the environment of the process that needs them: the project's setup script, `.agents/resume`, or
//! an agent. Nothing here writes a value to disk or prints one.
//!
//! - [`Phase::Setup`]: the organization's and the project's secrets, for the setup script. A setup's result is shared
//!   by everyone in the project, so it never gets a person's own.
//! - [`Phase::Run`]: the person's own too, for `.agents/resume` and the agents.
//!
//! A name a process already has wins: a secret never replaces the host's own variables. Some names are never taken
//! ([`reserved`]): the ones that steer the shell, the loader, git, the agents' sign-ins and Nexus itself.

use futures::future::BoxFuture;

/// What a process needs the secrets for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The project's setup script: the organization's and the project's secrets.
    Setup,
    /// `.agents/resume` and the agents: the person's own secrets too.
    Run,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Setup => "setup",
            Phase::Run => "run",
        }
    }
}

/// Gives the secrets for a phase. The host asks Nexus each time, so a changed secret applies to the next process.
/// Ok and empty when the machine has no project.
pub trait Source: Send + Sync {
    fn env(&self, phase: Phase) -> BoxFuture<'static, Result<Secrets, String>>;
}

/// Names and values, in Nexus's order. Its `Debug` shows only how many.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets(Vec<(String, String)>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secrets({} values)", self.0.len())
    }
}

impl Secrets {
    /// The pairs a process may take: each name usable ([`usable`]) and given once, the first winning.
    pub fn new(pairs: impl IntoIterator<Item = (String, String)>) -> Secrets {
        let mut kept: Vec<(String, String)> = Vec::new();
        for (name, value) in pairs {
            if usable(&name) && !kept.iter().any(|(seen, _)| *seen == name) {
                kept.push((name, value));
            }
        }
        Secrets(kept)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn pairs(&self) -> &[(String, String)] {
        &self.0
    }

    /// The pairs whose names `present` does not have yet: what a process with that environment takes.
    pub fn absent_from(&self, present: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        self.0.iter().filter(|(name, _)| !present(name)).cloned().collect()
    }

    /// `text` with each value of 4 bytes or more replaced by `[secret]`, the longest first, so one that holds another
    /// goes whole. A shorter value is left: it would hide ordinary words, and it guards little.
    pub fn redact(&self, text: &str) -> String {
        let mut values: Vec<&str> = self
            .0
            .iter()
            .map(|(_, value)| value.as_str())
            .filter(|value| value.len() >= 4)
            .collect();
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        let mut out = text.to_string();
        for value in values {
            if out.contains(value) {
                out = out.replace(value, "[secret]");
            }
        }
        out
    }

    /// What [`EXPORT`] reads on its input: a line `NAME=<base64 of the value>` each, then an empty line. Base64 keeps a
    /// value's newlines and any byte out of the line format.
    pub fn export_input(&self) -> Vec<u8> {
        use base64::Engine as _;
        let mut input = Vec::new();
        for (name, value) in &self.0 {
            input.extend_from_slice(name.as_bytes());
            input.push(b'=');
            input.extend_from_slice(base64::engine::general_purpose::STANDARD.encode(value).as_bytes());
            input.push(b'\n');
        }
        input.push(b'\n');
        input
    }
}

/// A POSIX `sh -c` script that exports the secrets [`Secrets::export_input`] wrote on its input, then runs `$0` with
/// nothing on its input. The values so travel in a pipe, never on a command line, where any user could read them.
/// `x` after each decoded value keeps its trailing newlines from the command substitution. A line it cannot decode
/// ends it with 125 before anything runs.
pub const EXPORT: &str = r#"while IFS= read -r line && [ -n "$line" ]; do
  name=${line%%=*}
  value=$(printf '%s' "${line#*=}" | base64 -d && printf x) || exit 125
  export "$name=${value%x}"
done
unset line name value
exec "$0" </dev/null
"#;

/// Names a secret never takes. They steer the shell (`BASH_ENV`, `PROMPT_COMMAND`), the loader (`LD_PRELOAD`), git,
/// the agents' sign-ins and routes, Nexus's own settings, or say who and where the process is.
pub fn reserved(name: &str) -> bool {
    const EXACT: [&str; 12] = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "BASH_ENV",
        "ENV",
        "IFS",
        "PS4",
        "PROMPT_COMMAND",
        "LANG",
        "PWD",
    ];
    const PREFIXES: [&str; 8] = [
        "NEXUS_",
        "ANTHROPIC_",
        "OPENAI_",
        "CLAUDE_",
        "CODEX_",
        "LD_",
        "DYLD_",
        "GIT_",
    ];
    EXACT.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// An environment variable's name a process may take: letters, digits and `_`, not first a digit, at most 256 bytes,
/// and not [`reserved`].
pub fn usable(name: &str) -> bool {
    let shaped = !name.is_empty()
        && name.len() <= 256
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    shaped && !reserved(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(pairs: &[(&str, &str)]) -> Secrets {
        Secrets::new(pairs.iter().map(|(n, v)| (n.to_string(), v.to_string())))
    }

    #[test]
    fn only_usable_names_are_kept_once() {
        let kept = secrets(&[
            ("NPM_TOKEN", "a"),
            ("PATH", "/evil"),
            ("LD_PRELOAD", "/evil.so"),
            ("NEXUS_API_KEY", "x"),
            ("ANTHROPIC_BASE_URL", "x"),
            ("GIT_SSH_COMMAND", "x"),
            ("BASH_ENV", "x"),
            ("1ABC", "x"),
            ("A-B", "x"),
            ("", "x"),
            ("NPM_TOKEN", "b"),
            ("_private", "c"),
        ]);
        let names: Vec<&str> = kept.pairs().iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["NPM_TOKEN", "_private"]);
        assert_eq!(kept.pairs()[0].1, "a", "the first of a name wins");
    }

    #[test]
    fn a_name_the_process_has_wins() {
        let kept = secrets(&[("NPM_TOKEN", "a"), ("GH_TOKEN", "b")]);
        let added = kept.absent_from(|name| name == "GH_TOKEN");
        assert_eq!(added, [("NPM_TOKEN".to_string(), "a".to_string())]);
    }

    #[test]
    fn redaction_takes_each_value_and_the_longest_first() {
        let kept = secrets(&[("A", "abcd"), ("B", "abcdef-long"), ("C", "abc")]);
        assert_eq!(kept.redact("x abcdef-long y abcd z abc"), "x [secret] y [secret] z abc");
        assert_eq!(Secrets::default().redact("nothing"), "nothing");
    }

    #[test]
    fn its_debug_shows_no_name_or_value() {
        let text = format!("{:?}", secrets(&[("NPM_TOKEN", "npm-value")]));
        assert_eq!(text, "Secrets(1 values)");
    }

    #[test]
    fn the_input_is_one_line_a_value_then_an_empty_line() {
        let input = secrets(&[("A", "x\ny"), ("B", "")]).export_input();
        assert_eq!(String::from_utf8_lossy(&input), "A=eAp5\nB=\n\n");
    }

    /// The wrapper as the setup runs it: the values arrive whole (newlines, quotes, `$`, trailing newlines), nothing
    /// shows on the command line, and the program gets no input.
    #[cfg(unix)]
    #[test]
    fn the_wrapper_exports_each_value_whole() {
        use std::io::Write as _;
        let odd = "line one\n'quoted' \"too\" $HOME `id`\n\n";
        let kept = secrets(&[("ODD", odd), ("EMPTY", ""), ("PLAIN", "plain-value")]);
        let dir = std::env::temp_dir().join(format!("wb-project-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let script = dir.join("show");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '%s|' \"$ODD\" \"${EMPTY-unset}\" \"$PLAIN\"\ncat; echo end\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let made = crate::process::command("chmod")
            .arg("755")
            .arg(&script)
            .status()
            .is_ok_and(|status| status.success());
        assert!(made);
        let mut child = crate::process::command("sh")
            .args(["-c", EXPORT])
            .arg(&script)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"));
        let mut input = kept.export_input();
        input.extend_from_slice(b"left on the input\n");
        child
            .stdin
            .take()
            .unwrap_or_else(|| panic!("stdin"))
            .write_all(&input)
            .unwrap_or_else(|e| panic!("{e}"));
        let out = child.wait_with_output().unwrap_or_else(|e| panic!("{e}"));
        assert!(out.status.success());
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(said, format!("{odd}||plain-value|end\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_line_it_cannot_decode_runs_nothing() {
        use std::io::Write as _;
        let mut child = crate::process::command("sh")
            .args(["-c", EXPORT, "true"])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"));
        child
            .stdin
            .take()
            .unwrap_or_else(|| panic!("stdin"))
            .write_all(b"A=!!!not base64\n\n")
            .unwrap_or_else(|e| panic!("{e}"));
        let status = child.wait().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(status.code(), Some(125));
    }
}

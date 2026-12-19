//! What a failed terminal step says (`Run::Failed`): the cause in plain words and one next step, when the step's last
//! line names a cause we know. Any other last line shows as it is.

/// The program a shell says it could not find: zsh "command not found: npm", bash "npm: command not found", sh
/// "npm: not found", and `cmd.exe` "'npm' is not recognized as an internal or external command".
fn missing_program(line: &str) -> Option<&str> {
    let line = line.trim();
    if let Some(rest) = line.split("command not found: ").nth(1) {
        return rest.split_whitespace().next();
    }
    let name = line
        .strip_suffix(": command not found")
        .or_else(|| line.strip_suffix(": not found"))
        .and_then(|before| before.rsplit([' ', ':']).next());
    name.or_else(|| {
        let (quoted, _) = line.strip_prefix('\'')?.split_once("' is not recognized")?;
        Some(quoted)
    })
    .filter(|name| !name.is_empty())
}

/// The failed step's text: the cause and the next step if `last` shows one, else `last`, else the exit code.
pub fn explain(last: Option<&str>, code: Option<u32>) -> String {
    let line = last.unwrap_or_default();
    let lower = line.to_lowercase();
    if let Some(program) = missing_program(line) {
        return match program.trim_end_matches(".cmd") {
            "npm" | "npx" | "node" => "This install needs Node.js, and this computer has none. Install Node.js from \
                                       nodejs.org, then press Try again."
                .into(),
            "curl" => "This install needs curl, and this computer has none. Install curl, then press Try again.".into(),
            other => {
                format!("This install needs {other}, and this computer has none. Install it, then press Try again.")
            }
        };
    }
    if lower.contains("eacces") && (lower.contains("npm") || lower.contains("node_modules")) {
        return "npm is not allowed to write to its install folder. Install Node.js with a version manager such as \
                nvm, then press Try again."
            .into();
    }
    if lower.contains("eacces") || lower.contains("permission denied") {
        return "The install was not allowed to write to a folder. Make that folder writable for you, then press \
                Try again."
            .into();
    }
    let no_network = [
        "could not resolve host",
        "curl: (6)",
        "curl: (7)",
        "curl: (28)",
        "timed out",
    ];
    if no_network.iter().any(|cause| lower.contains(cause)) {
        return "The download did not start. Check your internet connection, then press Try again.".into();
    }
    match (last, code) {
        (Some(last), _) => last.into(),
        (None, Some(code)) => format!("It exited with code {code}."),
        (None, None) => "It didn't finish.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_npm_says_node_is_needed_in_every_shell() {
        for line in [
            "zsh: command not found: npm",
            "bash: line 1: npm: command not found",
            "sh: 1: npm: not found",
            "'npm' is not recognized as an internal or external command,",
        ] {
            let text = explain(Some(line), Some(127));
            assert!(
                text.contains("needs Node.js") && text.ends_with("press Try again."),
                "{line}: {text}"
            );
        }
    }

    #[test]
    fn other_causes_name_themselves_and_one_next_step() {
        assert!(explain(Some("npm error code EACCES"), Some(243)).contains("version manager"));
        assert!(explain(Some("bash: curl: command not found"), Some(127)).contains("needs curl"));
        assert!(explain(Some("zsh: command not found: git"), Some(127)).contains("needs git"));
        assert!(
            explain(Some("curl: (6) Could not resolve host: chatgpt.com"), Some(6)).contains("internet connection")
        );
        assert!(explain(Some("mkdir: /usr/local/bin: Permission denied"), Some(1)).contains("writable"));
    }

    #[test]
    fn an_unknown_failure_keeps_its_last_line_or_its_code() {
        assert_eq!(
            explain(Some("error: authentication failed"), Some(1)),
            "error: authentication failed"
        );
        assert_eq!(explain(None, Some(3)), "It exited with code 3.");
        assert_eq!(explain(None, None), "It didn't finish.");
    }
}

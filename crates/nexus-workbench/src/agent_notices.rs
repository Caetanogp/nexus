//! Plain words for the transcript when the running agent crashes or refuses a setting. Exit codes and the agent's
//! protocol errors go to the details or the log: the person can act on neither.

use crate::Change;

/// What the session says when the running agent refused a setting change: which setting stays as it was. The session
/// shows the value in force again, so the picker agrees with the sentence.
pub(crate) fn refused_change(agent: &str, change: Option<&Change>) -> String {
    let setting = match change {
        Some(Change::Mode(_)) => "permission mode",
        Some(Change::Model(_)) => "model",
        Some(Change::Effort(_)) => "effort",
        Some(Change::Fast(_)) => "fast mode setting",
        None => return format!("{agent} did not take that change and keeps its current settings."),
    };
    format!("{agent} did not take the new {setting} and keeps its current one.")
}

/// The details of an agent that crashed: its exit code (and signal), then the last lines it printed.
pub(crate) fn exit_detail(exit_code: i32, signal: Option<&str>, tail: Option<String>) -> String {
    let exit = match signal {
        Some(signal) => format!("Exit code {exit_code} ({signal})."),
        None => format!("Exit code {exit_code}."),
    };
    match tail {
        Some(tail) => format!("{exit}\n\n{tail}"),
        None => exit,
    }
}

#[cfg(test)]
mod tests {
    use super::{exit_detail, refused_change};
    use crate::Change;

    #[test]
    fn a_refused_change_names_the_setting_and_no_protocol_error() {
        let model = Change::Model(Some("claude-other".into()));
        assert_eq!(
            refused_change("Claude Code", Some(&model)),
            "Claude Code did not take the new model and keeps its current one."
        );
        assert_eq!(
            refused_change("Codex", Some(&Change::Fast(true))),
            "Codex did not take the new fast mode setting and keeps its current one."
        );
        assert_eq!(
            refused_change("Codex", None),
            "Codex did not take that change and keeps its current settings."
        );
    }

    #[test]
    fn the_exit_code_goes_to_the_details_before_the_output() {
        assert_eq!(exit_detail(3, None, None), "Exit code 3.");
        assert_eq!(
            exit_detail(137, Some("SIGKILL"), Some("out of memory".into())),
            "Exit code 137 (SIGKILL).\n\nout of memory"
        );
    }
}

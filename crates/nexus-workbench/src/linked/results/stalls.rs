//! Stalled subsessions. A child whose turn ends while a watched command holds it waits for the command's notice. When
//! no notice comes (the wake-up limit, a notice no turn read, the command declined), the hold goes and the child does
//! nothing more by itself. Its parent then gets that turn as a `stalled` result that says why, not as `completed`.

use crate::Workbench;
use crate::terminal::{Info, watch::NoNotice};

use super::{End, View};

/// The turn a watched command held, and the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldEnd {
    /// The held turn's end.
    seq: i64,
    command: String,
    /// The command's name, or its id.
    label: String,
}

impl Workbench {
    /// Notes that turn `seq` of session `id` ended while watched command `command` held it.
    pub(super) fn note_held_end(&self, id: &str, seq: i64, command: &str, label: &str) {
        // The command's name alone: it may not await approval by the time the parent reads it.
        let label = label.strip_suffix(AWAITING).unwrap_or(label);
        let held = HeldEnd {
            seq,
            command: command.into(),
            label: label.into(),
        };
        self.links().held_ends.insert(id.into(), held);
    }

    /// Why the child stalled on its last turn `end`, for its parent; None when it did not. It stalled when a watched
    /// command held that turn, nothing holds it now, no later turn ran, and Nexus knows the notice did not reach it.
    pub(super) fn stall_of(&self, view: &View, end: &End) -> Option<String> {
        if !view.finished || !view.live || view.record.halt.is_some() {
            return None;
        }
        let id = &view.record.summary.id;
        let held = self
            .links()
            .held_ends
            .get(id)
            .filter(|held| held.seq == end.seq)
            .cloned()?;
        let scope = self.config().scope.clone();
        let info = self.inner.terminals.command_info(&scope, id, &held.command);
        let why = self
            .inner
            .terminals
            .no_notice(id, &held.command, self.watch_notice_limit());
        let how = info.as_ref().map_or("is gone", command_end);
        // A watched command that exited with no known miss sent its notice: a turn is starting.
        let stopped_unseen = info
            .as_ref()
            .is_some_and(|info| matches!(info.status.as_str(), "declined" | "cancelled"));
        if why.is_none() && !stopped_unseen {
            return None;
        }
        let how = match info.as_ref().and_then(|info| info.exit_code) {
            Some(code) if how == EXITED => format!("exited with code {code}"),
            _ => how.to_string(),
        };
        let why = why.map_or("No notice reached it.", NoNotice::why);
        Some(stall_text(&held.label, &held.command, &how, why))
    }
}

const EXITED: &str = "exited";

/// What [`crate::terminal::Terminals::pending_watch_command`] adds to the name of a command the person has not answered.
const AWAITING: &str = " (awaiting approval)";

/// How a watched command ended, as a verb phrase.
fn command_end(info: &Info) -> &'static str {
    match info.status.as_str() {
        "running" | "starting" => "is still running",
        "awaitingUser" => "is still awaiting approval",
        "interrupted" => "was stopped",
        "declined" => "was declined",
        "cancelled" => "was cancelled",
        _ if info.exit_code.is_some() => EXITED,
        _ => "ended",
    }
}

/// The lines a parent reads before the child's last message.
pub(crate) fn stall_text(label: &str, command: &str, how: &str, why: &str) -> String {
    let name = if label == command {
        command.to_string()
    } else {
        format!("\"{label}\" ({command})")
    };
    format!(
        "This session stopped while it waited for a watched command, and nothing woke it again. The watched command \
         {name} {how}. {why} Message it to go on, or stop it."
    )
}

#[cfg(test)]
mod tests {
    use super::stall_text;

    #[test]
    fn the_stall_text_names_the_command_how_it_ended_and_why() {
        let text = stall_text("cargo test", "t_1", "exited with code 0", "No notice reached it.");
        assert_eq!(
            text,
            "This session stopped while it waited for a watched command, and nothing woke it again. The watched \
             command \"cargo test\" (t_1) exited with code 0. No notice reached it. Message it to go on, or stop it."
        );
        assert!(stall_text("t_1", "t_1", "is still running", "x").contains("command t_1 is still running."));
    }
}

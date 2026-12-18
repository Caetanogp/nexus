//! The kinds of rows logged before notices had one, read from their words. The words are those rows' words, written
//! out here and never shared with the code that writes notices now: rewording a notice cannot change how an old row
//! reads. Nothing else reads a notice's words.

use super::{Cut, NoticeKind, Resumed, WatchEnd, WatchNotice};

/// The kind that a notice logged with no kind had, by its words. None for words that only said something.
pub(crate) fn kind(text: &str) -> Option<NoticeKind> {
    let kind = match text {
        "Nexus closed while this session was working." => NoticeKind::Cut { by: Cut::Closed },
        "Stopped when Nexus quit." => NoticeKind::Cut { by: Cut::Quit },
        "Stopped when this machine shut down." => NoticeKind::Cut { by: Cut::MachineStop },
        "Nexus restarted; resuming your turn." => NoticeKind::Resumed {
            after: Resumed::Restart,
        },
        "The machine restarted; resuming your turn." => NoticeKind::Resumed {
            after: Resumed::MachineRestart,
        },
        "Agent restarted. Your next message resumes the conversation in a new process, which reads MCP servers, \
         skills and settings again." => NoticeKind::AgentRestarted,
        "What the agent left running in the background stopped with it." => NoticeKind::BackgroundEnded,
        "Nexus interrupted the automatic turn because the crew spend cap was reached." => NoticeKind::SpendStop,
        "Claude Code compacted the conversation to fit its context window."
        | "Codex compacted the conversation to fit its context window." => NoticeKind::Compacted,
        _ if text.starts_with("Moved to a new worktree") => NoticeKind::Moved,
        // "Claude Code stopped unexpectedly. Resuming your turn.", and earlier with its exit code: "stopped
        // unexpectedly (exit 3). Resuming your turn."
        _ if text.contains(" stopped unexpectedly") && text.ends_with("Resuming your turn.") => {
            NoticeKind::Resumed { after: Resumed::Crash }
        }
        _ => return watch(text).map(NoticeKind::Watch),
    };
    Some(kind)
}

/// Whether a `User` row that follows a resume's notice is the resume's own message. Before Nexus resumed a turn in its
/// own name, a resume logged its Continue as a `User` row, and that row is not the person's.
pub(crate) fn resume_message(text: &str) -> bool {
    text == "Continue where you left off."
}

/// A watched command's end, from the words of its notice: "The watched command "name" (id) exited with code 0." and
/// then what the agent was told, or that it was not.
fn watch(text: &str) -> Option<WatchNotice> {
    const READ_IT: &str = " Read its output with terminal_read.";
    const NOT_TOLD: &str =
        " The agent was not told: the session was halted or its agent was not running. Send a message to tell it.";
    const NOT_READ: &str =
        " The agent was not told: its turns ended before it read the notice. Send a message to tell it.";
    let rest = text.trim().strip_prefix("The watched command ")?;
    let (rest, delivered) = match rest.strip_suffix(READ_IT) {
        Some(rest) => (rest, true),
        None => (
            rest.strip_suffix(NOT_TOLD).or_else(|| rest.strip_suffix(NOT_READ))?,
            false,
        ),
    };
    let rest = rest.strip_suffix('.')?;
    // A name never held a double quote, so the first one after it closes it.
    let (name, id, how) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let (name, after) = quoted.split_once("\" (")?;
            let (id, how) = after.split_once(") ")?;
            (name, id, how)
        }
        None => {
            let (id, how) = rest.split_once(' ')?;
            ("", id, how)
        }
    };
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    let end = match how {
        "was stopped" => WatchEnd::Stopped,
        "ended without an exit code" => WatchEnd::NoCode,
        how => WatchEnd::Exited(how.strip_prefix("exited with code ")?.parse().ok()?),
    };
    Some(WatchNotice {
        id: id.to_string(),
        name: name.to_string(),
        end,
        delivered,
    })
}

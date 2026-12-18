//! The kinds of rows logged before notices had one, read from their words. The words are those rows' words, written
//! out here and never shared with the code that writes notices now: rewording a notice cannot change how an old row
//! reads. Nothing else reads a notice's words.

use super::{
    Cut, LeftoverCommand, LeftoverNotice, NoticeKind, Resumed, SilentNotice, TrustAgent, TrustNotice, TrustWhy,
    WatchEnd, WatchNotice,
};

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
        _ => {
            return watch(text)
                .map(NoticeKind::Watch)
                .or_else(|| silent(text).map(NoticeKind::Silent))
                .or_else(|| left_running(text).map(NoticeKind::LeftRunning))
                .or_else(|| bypass(text))
                .or_else(|| trust(text).map(NoticeKind::Trust))
                .or_else(|| account(text));
        }
    };
    Some(kind)
}

/// A command run outside the shared terminal: "Terminal bypass (code): reason ...".
fn bypass(text: &str) -> Option<NoticeKind> {
    let (code, _) = text.strip_prefix("Terminal bypass (")?.split_once(')')?;
    Some(NoticeKind::Bypass { code: code.into() })
}

/// A move to another plan account: the person's pick, "Moved to ana@x.dev's Claude plan.", or one Nexus made and said
/// why, "Running on ana@x.dev's Claude plan: work@x.dev has used 92% of its session or weekly limit.".
fn account(text: &str) -> Option<NoticeKind> {
    if let Some(rest) = text.strip_prefix("Moved to ").and_then(|rest| rest.strip_suffix(" plan.")) {
        let (name, _) = rest.rsplit_once("'s ")?;
        let email = Some(name).filter(|name| name.contains('@')).map(String::from);
        return Some(NoticeKind::AccountPicked { email });
    }
    text.strip_prefix("Running on ")
        .is_some_and(|rest| rest.contains(" plan: "))
        .then_some(NoticeKind::AccountMoved)
}

/// A launch that kept a project's own settings off, by how its notice started.
fn trust(text: &str) -> Option<TrustNotice> {
    const STARTS: [(&str, TrustAgent, Option<TrustWhy>); 6] = [
        ("This project's own Claude settings are off", TrustAgent::Claude, None),
        ("This project's own OpenCode config is off", TrustAgent::Opencode, None),
        (
            "This pull request's own Claude settings are off",
            TrustAgent::Claude,
            Some(TrustWhy::Review),
        ),
        (
            "This pull request's own OpenCode config is off",
            TrustAgent::Opencode,
            Some(TrustWhy::Review),
        ),
        (
            "This worktree's Claude settings differ from the project's",
            TrustAgent::Claude,
            Some(TrustWhy::Changed),
        ),
        (
            "This worktree's OpenCode config differs from the project's",
            TrustAgent::Opencode,
            Some(TrustWhy::Changed),
        ),
    ];
    STARTS.into_iter().find_map(|(start, agent, why)| {
        let rest = text.strip_prefix(start)?;
        let why = match why {
            Some(why) => why,
            // "(3 skills, ...). Claude uses only your own settings here. ..."
            None => {
                let (found, _) = rest.strip_prefix(" (")?.split_once("). ")?;
                TrustWhy::Unanswered { found: found.into() }
            }
        };
        Some(TrustNotice { agent, why })
    })
}

/// A silent watched command: "The watched command "name" (id) has printed nothing for 15 min; it may be hung. ...",
/// and for the row of one the agent was not told, " The agent was not told: ..." after it.
fn silent(text: &str) -> Option<SilentNotice> {
    const SILENT_FOR: &str = " has printed nothing for ";
    const MAY_BE_HUNG: &str = " min; it may be hung. Check it with terminal_read, or stop it with terminal_stop.";
    const NOT_TOLD: &str = " The agent was not told: ";
    let (name, id, after) = named_command(text.trim().strip_prefix("The watched command ")?)?;
    let (minutes, end) = after.strip_prefix(SILENT_FOR)?.split_once(MAY_BE_HUNG)?;
    if !end.is_empty() && !end.starts_with(NOT_TOLD) {
        return None;
    }
    Some(SilentNotice {
        id: id.to_string(),
        name: name.to_string(),
        minutes: minutes.parse().ok()?,
        delivered: end.is_empty(),
    })
}

/// Commands left running: "This command you started is still running after your turn ended: "name" (id). Stop it if
/// you no longer need it with terminal_stop. ...", with sub-agents and a count of more.
fn left_running(text: &str) -> Option<LeftoverNotice> {
    const STILL_RUNNING: &str = " still running after your turn ended: ";
    const STOP_OR_TELL: &str = " with terminal_stop. Keep one running only when the person needs it, such as a server \
                                they asked for, and tell them.";
    let (who, rest) = text.trim().split_once(STILL_RUNNING)?;
    if !matches!(
        who,
        "This command you started is" | "These commands you started are" | "This command is" | "These commands are"
    ) {
        return None;
    }
    let (mut rest, _) = rest.strip_suffix(STOP_OR_TELL)?.rsplit_once(". Stop ")?;
    let mut notice = LeftoverNotice {
        commands: Vec::new(),
        more: 0,
    };
    loop {
        if let Some(more) = rest.strip_suffix(" more").and_then(|count| count.parse().ok()) {
            notice.more = more;
            break;
        }
        let (name, id, after) = named_command(rest)?;
        let (subagent, after) = if let Some(quoted) = after.strip_prefix(", started by sub-agent \"") {
            let (title, after) = quoted.split_once('"')?;
            (Some(title.to_string()), after)
        } else if let Some(after) = after.strip_prefix(", started by a sub-agent") {
            (Some(String::new()), after)
        } else {
            (None, after)
        };
        notice.commands.push(LeftoverCommand {
            id: id.to_string(),
            name: name.to_string(),
            subagent,
        });
        if after.is_empty() {
            break;
        }
        rest = after.strip_prefix(", ")?;
    }
    (!notice.commands.is_empty()).then_some(notice)
}

/// A command as those notices named one, `"name" (id)` or its bare id: its name, its id, and the text after it. A name
/// never held a double quote, so the first one after it closes it.
fn named_command(text: &str) -> Option<(&str, &str, &str)> {
    let (name, id, after) = match text.strip_prefix('"') {
        Some(quoted) => {
            let (name, rest) = quoted.split_once("\" (")?;
            let (id, after) = rest.split_once(')')?;
            (name, id, after)
        }
        None => {
            let end = text.find([',', ' ']).unwrap_or(text.len());
            ("", &text[..end], &text[end..])
        }
    };
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some((name, id, after))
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

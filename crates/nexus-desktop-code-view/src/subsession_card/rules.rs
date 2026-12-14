//! What a subsession's card says and offers, as plain rules: its state from the child's session and the results that
//! came back, the line under its head, the branch and its changes, the summary, and which actions show. The card
//! (`subsession_card.rs`) only draws what these say. The tests are in `rules_tests.rs`.

use nexus_workbench::linked::results::ResultStatus;

use nexus_desktop_sessions::code::{Mark, Status};

/// Where a subsession stands, as its card says it: Running → Needs you → Completed, Failed or Stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardState {
    Running,
    Needs,
    Completed,
    Failed,
    Stopped,
}

impl CardState {
    /// It still works or waits on the person: the card offers Open, Message and Stop, or the answer.
    pub fn is_live(self) -> bool {
        matches!(self, CardState::Running | CardState::Needs)
    }

    /// The canon's state mark (`crew_line::mark_view`).
    pub fn mark(self) -> Mark {
        match self {
            CardState::Running => Mark::Running,
            CardState::Needs => Mark::Needs,
            CardState::Completed => Mark::Done,
            CardState::Failed => Mark::Failed,
            CardState::Stopped => Mark::Stopped,
        }
    }

    /// The word before the card's time; none while it runs (the mark turns).
    pub fn word(self) -> Option<&'static str> {
        match self {
            CardState::Running => None,
            CardState::Needs => Some("Needs you"),
            CardState::Completed => Some("Completed"),
            CardState::Failed => Some("Failed"),
            CardState::Stopped => Some("Stopped"),
        }
    }
}

/// The card's state. `status`: the child's session as the sidebar reads it (None: not known here, such as a cloud
/// child not read yet). `asks`: its live log holds an open approval. `result`: how the latest result it sent ended.
/// A live child wins over an older result, so a child messaged again runs again on the same card.
pub fn card_state(status: Option<Status>, asks: bool, result: Option<ResultStatus>) -> CardState {
    if asks || status == Some(Status::NeedsYou) {
        return CardState::Needs;
    }
    if matches!(
        status,
        Some(Status::Running | Status::Background | Status::BackgroundUnread)
    ) {
        return CardState::Running;
    }
    match (result, status) {
        (Some(ResultStatus::Completed), _) => CardState::Completed,
        (Some(ResultStatus::Failed), _) => CardState::Failed,
        (Some(ResultStatus::Stopped), _) => CardState::Stopped,
        // It stopped short of its work, and does nothing more until someone messages it.
        (Some(ResultStatus::Stalled), _) => CardState::Needs,
        // A report sent while a watched command or a sub-agent still holds it: more is to come.
        (Some(ResultStatus::Waiting), _) => CardState::Running,
        (None, Some(Status::Failed)) => CardState::Failed,
        // Its turn ended and its result is on its way to the parent.
        (None, Some(_)) => CardState::Completed,
        // Not read yet: it was just started.
        (None, None) => CardState::Running,
    }
}

/// The line under a live card's head: what the child does now ("Running cargo test -p checkout"), what it asks, or
/// that it starts. None on a finished card, whose summary says how it went.
pub fn step_line(state: CardState, doing: Option<&str>, asks: Option<&str>) -> Option<String> {
    match state {
        CardState::Needs => Some(asks.unwrap_or("Waiting on you, in its session").to_string()),
        CardState::Running => Some(match doing.map(str::trim).filter(|line| !line.is_empty()) {
            // The fold's "Run <command>" reads as what is happening now.
            Some(line) => match line.strip_prefix("Run ") {
                Some(command) => format!("Running {command}"),
                None => line.to_string(),
            },
            None => "Starting…".to_string(),
        }),
        _ => None,
    }
}

/// The card's time: how long it has run so far, or how long it ran. `created`, `updated` and `now` in ms.
pub fn time_label(state: CardState, created: i64, updated: i64, now: i64) -> Option<String> {
    if created <= 0 {
        return None;
    }
    let end = if state.is_live() { now } else { updated.max(created) };
    Some(nexus_desktop_sessions::code::span_label(end - created))
}

/// `origin/main` as the card names it: `main`.
fn short_base(base: &str) -> &str {
    base.strip_prefix("origin/").unwrap_or(base)
}

/// The branch the child works on; a finished card says where it goes: "nexus/rounding-fix-c3d4 → main".
pub fn branch_line(branch: Option<&str>, base: Option<&str>, finished: bool) -> Option<String> {
    let branch = branch.filter(|branch| !branch.is_empty())?;
    match base.filter(|base| finished && !base.is_empty()) {
        Some(base) => Some(format!("{branch} → {}", short_base(base))),
        None => Some(branch.to_string()),
    }
}

/// What its branch changed, in all: lines added, lines taken out and files ("· 3 files"); None before it changed any.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changes {
    pub added: u32,
    pub removed: u32,
    pub files: u32,
}

impl Changes {
    /// "· 3 files", "· 1 file".
    pub fn files_label(self) -> String {
        format!("· {} {}", self.files, if self.files == 1 { "file" } else { "files" })
    }
}

/// The changes to show: none when nothing changed.
pub fn shown_changes(changes: Option<Changes>) -> Option<Changes> {
    changes.filter(|changes| changes.files > 0 || changes.added > 0 || changes.removed > 0)
}

/// The most of a finished child's report its card shows: about two lines of the column.
pub const SUMMARY_CHARS: usize = 220;

/// A finished child's report as its card shows it: one paragraph, without its Tests line (the card shows that on its
/// own), cut at [`SUMMARY_CHARS`] with an ellipsis.
pub fn summary(text: &str, tests: Option<&str>) -> Option<String> {
    let tests = tests.map(str::trim);
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            let line = line.trim();
            Some(line) != tests && !line.starts_with("Tests:")
        })
        .collect();
    let joined = kept.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.is_empty() {
        return None;
    }
    Some(if joined.chars().count() > SUMMARY_CHARS {
        let cut: String = joined.chars().take(SUMMARY_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        joined
    })
}

/// What a card's button does. Every one goes through `Workspace::subsession_card_action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubsessionCardAction {
    /// Open the child (beside the parent once #778 lands).
    Open,
    /// Write to the child in its own composer.
    Message,
    /// Stop this child, and the sessions it started.
    Stop,
    /// Answer its open approval: allow it.
    Allow,
    /// Answer its open approval: allow it, and the like for the rest of its session (the rule the agent offers).
    AllowSession,
    /// Answer its open approval: deny it.
    Deny,
    /// Merge its branch into the parent's branch (workstream E).
    Merge,
    /// Its branch's diff against its base (workstream E).
    ReviewDiff,
    /// Commit, push its branch and open its pull request, or open the one it has.
    OpenPr,
    /// Stop it if it runs, then archive it, with Undo; its branch stays (workstream E).
    Discard,
}

impl SubsessionCardAction {
    /// Its words; the answers are the approval card's own (`permission_queue.rs`, canon `canon_transcript.py`).
    pub fn label(self) -> &'static str {
        use nexus_desktop_models::permission_rules::{ALLOW, ALLOW_SESSION, DENY};
        match self {
            SubsessionCardAction::Open => "Open",
            SubsessionCardAction::Message => "Message",
            SubsessionCardAction::Stop => "Stop",
            SubsessionCardAction::Allow => ALLOW,
            SubsessionCardAction::AllowSession => ALLOW_SESSION,
            SubsessionCardAction::Deny => DENY,
            SubsessionCardAction::Merge => "Merge into this branch",
            SubsessionCardAction::ReviewDiff => "Review diff",
            SubsessionCardAction::OpenPr => "Open PR",
            SubsessionCardAction::Discard => "Discard",
        }
    }

    /// The approval card's answers, drawn as its buttons.
    pub fn answers(self) -> bool {
        matches!(
            self,
            SubsessionCardAction::Allow | SubsessionCardAction::AllowSession | SubsessionCardAction::Deny
        )
    }
}

/// What the card can do for its child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reach {
    /// The child runs on a computer this app controls (here, or a server): Stop and the answers reach it.
    pub controlled: bool,
    /// Its open approval can be answered in the card: a tool's request, not a question or a plan.
    pub inline_answer: bool,
    /// Its agent offers a rule for the rest of the session (`permission_queue::session_suggestion`): "Allow for this
    /// session" shows, as on the approval card.
    pub for_session: bool,
    /// It has a branch of its own in a worktree, not a review's checkout.
    pub branch: bool,
}

/// The card's buttons, in the order they show. Live: Open, Message, Stop; needing the person: the approval card's
/// Allow, Allow for this session (when the agent offers a session rule), Deny, then Open (a question or a plan is
/// answered in its session); finished: Merge into this branch, Review diff, Open PR, Discard.
/// `changed`: its branch changed something (`shown_changes`); Merge and Review diff have nothing to offer before.
pub fn actions(state: CardState, reach: Reach, changed: bool) -> Vec<SubsessionCardAction> {
    use SubsessionCardAction::*;
    match state {
        CardState::Running => {
            let mut shown = vec![Open, Message];
            if reach.controlled {
                shown.push(Stop);
            }
            shown
        }
        CardState::Needs if reach.controlled && reach.inline_answer => {
            if reach.for_session {
                vec![Allow, AllowSession, Deny, Open]
            } else {
                vec![Allow, Deny, Open]
            }
        }
        CardState::Needs => vec![Open],
        CardState::Completed | CardState::Failed | CardState::Stopped => {
            let mut shown = Vec::new();
            // Its branch is in a worktree this app reaches: the merge and the archive run where it is.
            let reached = reach.branch && reach.controlled;
            if reached && changed {
                shown.extend([Merge, ReviewDiff]);
            }
            if reach.branch {
                shown.push(OpenPr);
            }
            if reached {
                shown.push(Discard);
            }
            shown
        }
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;

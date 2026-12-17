//! What a cloud session's sidebar row shows. It is the row of a session on this computer (`session_menu.rs`), before and
//! after its machine is read; only the machine's part differs, and these rules say it. A message on its way shows as
//! work from the moment it is taken, whatever the machine's saved state still says. The marks are the ones every
//! session row uses (`sidebar::status_mark`).

use crate::cloud::CloudState;
use crate::cloud::words::{self, StartLine};
use crate::code::{CodeSession, Status};
use crate::machine_view::Tone;
use crate::machines::CloudView;
use nexus_remote::machine::Status as Link;

/// What the person sent to the session and is still on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Delivery {
    None,
    /// A message: until the session's own state follows it.
    Sending,
    /// The session itself: until it is listed. It can take minutes.
    Starting,
    /// It started before Nexus closed, and its machine is not reached again yet.
    Reconnecting,
    /// The session did not start, and why.
    StartFailed(String),
}

/// What the machine adds to the row while nothing is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MachineMark {
    Asleep,
    Offline,
}

/// A cloud session's row: its mark, its machine's, and the hover card's words. `label`: None when the session's own
/// state says it all, as on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowState {
    pub mark: Status,
    pub machine: Option<MachineMark>,
    pub label: Option<String>,
    pub detail: Option<String>,
}

/// The line under "Starting the session": it is the long step, and the app knows no more about it.
const SESSION_TAKES: &str = "This can take a few minutes.";

/// A start that goes on after a restart: the line over its composer, in two.
fn reconnecting(
    machine: Option<&CloudView>,
    now: i64,
    working: impl Fn(String, Option<String>) -> RowState,
) -> RowState {
    let (StartLine::Busy(text) | StartLine::Failed(text)) = words::start_line(machine, None, true, now);
    match text.split_once(" · ") {
        Some((label, detail)) => working(label.into(), Some(detail.into())),
        None => working(text, None),
    }
}

/// What the row of `machine`'s session shows; no machine yet while Gateway makes it. `own`: the session's own mark.
/// The first match wins: the person is needed, a failure, what they sent, the machine on its way, its sleep, its lost
/// connection.
pub(super) fn row_state(machine: Option<&CloudView>, delivery: &Delivery, own: Status, now: i64) -> RowState {
    let working = |label: String, detail: Option<String>| RowState {
        mark: Status::Running,
        machine: None,
        label: Some(label),
        detail,
    };
    let failed = |detail: Option<String>| RowState {
        mark: Status::Failed,
        machine: None,
        label: Some("Failed".into()),
        detail,
    };
    let Some(machine) = machine else {
        return match delivery {
            Delivery::StartFailed(error) => failed(Some(error.clone())),
            Delivery::None => RowState {
                mark: own,
                machine: None,
                label: None,
                detail: None,
            },
            Delivery::Sending => working("Sending".into(), None),
            Delivery::Starting => {
                let (StartLine::Busy(text) | StartLine::Failed(text)) = words::start_line(None, None, false, now);
                working(text, None)
            }
            Delivery::Reconnecting => reconnecting(None, now, working),
        };
    };
    let view = words::cloud_view(&machine.info, &machine.status, now);
    let connected = matches!(machine.status, Link::Connected { .. });
    // The last step of a machine that answers is history.
    let line = words::machine_line(machine, now).filter(|_| !connected);
    let rest = if words::is_asleep(&machine.info) {
        Some(MachineMark::Asleep)
    } else if matches!(view.tone, Tone::Warn | Tone::Off) {
        Some(MachineMark::Offline)
    } else {
        None
    };
    if own == Status::NeedsYou {
        return RowState {
            mark: own,
            machine: rest,
            label: None,
            detail: None,
        };
    }
    match (delivery, &line) {
        (Delivery::StartFailed(error), _) | (_, Some(StartLine::Failed(error))) => return failed(Some(error.clone())),
        _ if machine.info.state == CloudState::Failed => return failed(view.detail),
        // A deleted machine never connects: what is on its way to it has failed. Quiet "Deleted" when nothing is.
        _ if machine.info.state == CloudState::Gone && *delivery != Delivery::None => return failed(view.detail),
        _ => {}
    }
    let coming = match line {
        Some(StartLine::Busy(text)) => Some(text),
        _ => None,
    };
    match delivery {
        Delivery::Sending => {
            let step = coming.or_else(|| match rest {
                Some(MachineMark::Asleep) => Some("Waking the machine".into()),
                _ if connected => None,
                _ => Some("Connecting".into()),
            });
            return working(
                match step {
                    Some(step) => format!("Sending · {step}"),
                    None => "Sending".into(),
                },
                None,
            );
        }
        Delivery::Starting => {
            let (StartLine::Busy(text) | StartLine::Failed(text)) = words::start_line(Some(machine), None, false, now);
            return working(text, connected.then(|| SESSION_TAKES.into()));
        }
        Delivery::Reconnecting => return reconnecting(Some(machine), now, working),
        Delivery::None | Delivery::StartFailed(_) => {}
    }
    if let Some(text) = coming {
        return working(text, None);
    }
    if matches!(
        machine.info.state,
        CloudState::Queued | CloudState::Creating | CloudState::Starting
    ) {
        return working(view.label.to_string(), view.detail);
    }
    let quiet = view.tone == Tone::Ok || own != Status::Idle && rest.is_none();
    RowState {
        mark: own,
        machine: rest,
        label: (!quiet).then(|| view.label.to_string()),
        detail: view.detail.filter(|_| !quiet),
    }
}

/// Whether `session`, listed from a machine, is the session Gateway made that machine for: the one whose row stood
/// here before the machine was read. By `thread`, the id it has there, when it is known; else the machine's one
/// session with no parent (`listed`: all of the machine's).
pub(super) fn is_machines_own<'a>(
    thread: Option<&str>,
    session: &CodeSession,
    listed: impl IntoIterator<Item = &'a CodeSession>,
) -> bool {
    match thread {
        Some(thread) => thread == session.id,
        None => session.parent.is_none() && listed.into_iter().filter(|one| one.parent.is_none()).count() == 1,
    }
}

/// How a group draws its cloud sessions that are not listed yet.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Waiting {
    /// The ones with a row, by their place in the list given.
    pub rows: Vec<usize>,
    /// One grey row while the group knows no name at all.
    pub skeleton: bool,
    /// The ones with no name that could not be read: one line with Retry for all.
    pub failed: Vec<usize>,
}

/// A named session always has its row. A grey row never stands beside a known row or in its place: it shows only in
/// a group with none (`group_known`: the group lists a session already).
pub(super) fn waiting<'a>(machines: impl IntoIterator<Item = &'a CloudView>, group_known: bool) -> Waiting {
    let mut out = Waiting::default();
    let mut unnamed = Vec::new();
    for (ix, machine) in machines.into_iter().enumerate() {
        let named = machine.info.title.as_deref().is_some_and(|title| !title.is_empty());
        let coming = matches!(
            machine.info.state,
            CloudState::Queued | CloudState::Creating | CloudState::Starting
        );
        match &machine.status {
            _ if named || words::is_asleep(&machine.info) => out.rows.push(ix),
            Link::Connected { .. } => out.rows.push(ix),
            // Its host updates, then the link connects on its own: it is still loading, not lost.
            Link::Connecting { .. } | Link::Updating => unnamed.push(ix),
            // The link tries again on its own, or the machine is not up yet to connect to: still loading.
            Link::Unreachable { retry_in_secs, .. } if *retry_in_secs > 0 => unnamed.push(ix),
            Link::Closed if coming => unnamed.push(ix),
            _ => out.failed.push(ix),
        }
    }
    if group_known || !out.rows.is_empty() {
        out.rows.extend(unnamed);
        out.rows.sort_unstable();
    } else {
        out.skeleton = !unnamed.is_empty();
    }
    out
}

/// Where a session not listed yet goes in its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    /// The person just made it or wrote to it: on top, where the list puts it once it is read.
    Top,
    /// By Gateway's list, the newest first: this far down it.
    Ranked(usize),
    /// Gateway's list does not say.
    End,
}

/// `listed` with each of `unread` in its place, so its row does not move when its machine is read. `rank`: how far down
/// Gateway's list a listed session is.
pub(super) fn place_unread<'a>(
    mut listed: Vec<&'a CodeSession>,
    unread: impl IntoIterator<Item = (&'a CodeSession, Spot)>,
    rank: impl Fn(&CodeSession) -> Option<usize>,
) -> Vec<&'a CodeSession> {
    let mut top = 0;
    for (session, spot) in unread {
        let at = match spot {
            Spot::Top => {
                top += 1;
                top - 1
            }
            Spot::Ranked(own) => listed
                .iter()
                .position(|one| rank(one).is_some_and(|rank| rank > own))
                .unwrap_or(listed.len()),
            Spot::End => listed.len(),
        };
        listed.insert(at, session);
    }
    listed
}

#[cfg(test)]
#[path = "cloud_row_state_tests.rs"]
mod tests;

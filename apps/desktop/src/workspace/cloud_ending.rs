//! Cloud machines on their way out with their sessions: deleted or archived (`cloud_view.rs`, `bulk_delete.rs`).
//!
//! The answer can take a minute: a sleeping machine wakes first, so its commits can be checked. So the rows leave on the
//! click (`row_exit.rs`), and a notice says what happens until the answer comes. A machine that stays brings its rows
//! back.
//!
//! The wake also reads the machine, and its row then goes by another id (`t_…` for `cs_…`). [`Ending::follow`] keeps
//! the new row folded, on the same clock.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::Context;

use super::Workspace;
use super::row_exit::{self, Leave};
use crate::cloud::words::End;

/// A machine's end, as asked.
struct Asked {
    leave: Leave,
    since: Instant,
    /// The "Deleting …" notice, taken away when the machine stays.
    notice: Option<u64>,
}

/// The machines that are ending, by id.
#[derive(Default)]
pub(super) struct Ending(HashMap<String, Asked>);

impl Ending {
    /// Whether `machine` is ending: a second ask has nothing to add, and its state needs nobody.
    pub(super) fn holds(&self, machine: &str) -> bool {
        self.0.contains_key(machine)
    }

    /// How long a call waits for the rows to fold, so a fast answer never cuts the motion.
    pub(super) fn wait(cx: &Context<Workspace>) -> Duration {
        row_exit::leave_length(cx.reduce_motion())
    }

    /// `machine` ends: its rows start to leave. `title` names it in the notice; None when one notice answers for a
    /// batch.
    pub(super) fn start(
        workspace: &mut Workspace,
        machine: &str,
        end: End,
        title: Option<&str>,
        cx: &mut Context<Workspace>,
    ) {
        let notice = title.map(|title| {
            workspace
                .notices
                .update(cx, |notices, cx| notices.show(ending_text(title, end), None, cx))
        });
        let leave = match end {
            End::Delete => Leave::Delete,
            End::Archive => Leave::Archive,
        };
        let asked = Asked {
            leave,
            since: Instant::now(),
            notice,
        };
        workspace.cloud_ui.ending.0.insert(machine.to_string(), asked);
        Self::follow(workspace, cx);
    }

    /// The machines or the session list changed: every row of an ending machine is leaving, under any id it has now.
    pub(super) fn follow(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
        let rows: Vec<(String, Leave, Instant)> = workspace
            .cloud_ui
            .ending
            .0
            .iter()
            .flat_map(|(machine, asked)| {
                workspace
                    .machine_rows(machine)
                    .into_iter()
                    .map(|row| (row, asked.leave, asked.since))
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        workspace.sidebar.edit(cx, |sidebar, cx| {
            for (row, leave, since) in &rows {
                sidebar.row_exits.start(row, *leave, *since);
            }
            cx.notify();
        });
    }

    /// `machine` is gone. Its rows stay folded until the list drops them.
    pub(super) fn gone(workspace: &mut Workspace, machine: &str) {
        workspace.cloud_ui.ending.0.remove(machine);
    }

    /// `machine` stays: its rows come back, and its notice goes.
    pub(super) fn stayed(workspace: &mut Workspace, machine: &str, cx: &mut Context<Workspace>) {
        let Some(asked) = workspace.cloud_ui.ending.0.remove(machine) else {
            return;
        };
        if let Some(id) = asked.notice {
            workspace
                .notices
                .update(cx, |notices, cx| notices.dismiss(Some(id), cx));
        }
        let rows = workspace.machine_rows(machine);
        let (now, reduced) = (Instant::now(), cx.reduce_motion());
        workspace.sidebar.edit(cx, |sidebar, cx| {
            for row in &rows {
                sidebar.row_exits.bring_back(row, now, reduced);
            }
            cx.notify();
        });
    }
}

/// What the notice says until the answer comes.
fn ending_text(title: &str, end: End) -> String {
    match end {
        End::Archive => format!("Archiving \u{201c}{title}\u{201d}\u{2026}"),
        End::Delete => format!("Deleting \u{201c}{title}\u{201d}\u{2026}"),
    }
}

/// What the notice says when session `title` could not end.
pub(super) fn failed_text(title: &str, end: End, error: &str) -> String {
    match end {
        End::Archive => format!("Couldn\u{2019}t archive \u{201c}{title}\u{201d}: {error}"),
        End::Delete => row_exit::delete_failed_text(title, error),
    }
}

#[cfg(test)]
#[path = "cloud_ending_tests.rs"]
mod tests;

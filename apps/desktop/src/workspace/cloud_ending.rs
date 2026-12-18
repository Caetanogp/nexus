//! Cloud machines on their way out with their sessions: deleted or archived (`cloud_view.rs`, `bulk_delete.rs`).
//!
//! The answer can take a minute: a sleeping machine wakes first, so its commits can be checked. So the rows leave on the
//! click and an open one gives way to New session, as for a session on this computer (`row_exit.rs`). Only a machine that
//! stays says something: its rows come back.
//!
//! The wake also reads the machine, and its row then goes by another id (`t_…` for `cs_…`). [`Ending::follow`] keeps
//! the new row folded, on the same clock.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::{Context, Window};

use super::row_exit::{self, Leave};
use super::{View, Workspace};
use crate::cloud::words::End;

/// A machine's end, as asked.
struct Asked {
    leave: Leave,
    since: Instant,
    /// Every id its rows had: the machine can leave the list before the answer arrives.
    rows: HashSet<String>,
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

    /// `machine` ends: its rows start to leave.
    pub(super) fn start(
        workspace: &mut Workspace,
        machine: &str,
        end: End,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let leave = match end {
            End::Delete => Leave::Delete,
            End::Archive => Leave::Archive,
        };
        let asked = Asked {
            leave,
            since: Instant::now(),
            rows: HashSet::new(),
        };
        workspace.cloud_ui.ending.0.insert(machine.to_string(), asked);
        Self::follow(workspace, cx);
        let open = match &workspace.view {
            View::Code(view) => workspace.machine_rows(machine).contains(&view.id),
            _ => false,
        };
        if open {
            workspace.open_new_code(window, cx);
        }
    }

    /// The machines or the session list changed: every row of an ending machine is leaving, under any id it has now.
    pub(super) fn follow(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
        let mut named = Vec::new();
        let mut rows: Vec<(String, Leave, Instant)> = Vec::new();
        for (machine, asked) in &workspace.cloud_ui.ending.0 {
            for row in workspace.machine_rows(machine) {
                named.push((machine.clone(), row.clone()));
                rows.push((row, asked.leave, asked.since));
            }
        }
        if rows.is_empty() {
            return;
        }
        for (machine, row) in named {
            if let Some(asked) = workspace.cloud_ui.ending.0.get_mut(&machine) {
                asked.rows.insert(row);
            }
        }
        workspace.sidebar.edit(cx, |sidebar, cx| {
            for (row, leave, since) in &rows {
                sidebar.row_exits.start(row, *leave, *since);
            }
            cx.notify();
        });
    }

    /// `machine` is gone with `session`, and with every local record of its sessions: their rows, start, messages on
    /// their way and drafts. The lists drop them now, and a read that began before the end brings none back.
    pub(super) fn gone(
        workspace: &mut Workspace,
        machine: &str,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let mut ids: HashSet<String> = workspace.machine_rows(machine).into_iter().collect();
        if let Some(asked) = workspace.cloud_ui.ending.0.remove(machine) {
            ids.extend(asked.rows);
        }
        ids.insert(session.to_string());
        for id in &ids {
            workspace.cloud_session_gone(id, window, cx);
        }
        workspace.cloud_ui.forget(machine, &ids);
        workspace.forget_drafts(&ids, cx);
        let gone = crate::session_model::Event::Gone {
            machine: machine.to_string(),
            sessions: ids.clone(),
        };
        workspace.cloud_event(gone, cx);
        workspace.code_state.gateway_tree.ended(ids);
        workspace.code_state.gateway_tree.nest(&mut workspace.projects);
    }

    /// `machine` stays: its rows come back.
    pub(super) fn stayed(workspace: &mut Workspace, machine: &str, cx: &mut Context<Workspace>) {
        if workspace.cloud_ui.ending.0.remove(machine).is_none() {
            return;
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

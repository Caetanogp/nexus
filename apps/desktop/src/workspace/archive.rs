//! Archiving and settling Code sessions. Archive has a way back, as the Nexus app's (`archive.ts`): the notice at the
//! foot of the window says what was archived and offers Undo for `notice::UNDO`, which restores them. Every place
//! that archives comes here: the row's and the top bar's menu and the palette (through `change_session`), the
//! multi-select bar and a drop on "Archived". The row's menu and the multi-select bar settle here too.
//!
//! The row leaves its place first (`row_exit.rs`), and the call goes once it has folded. A row whose call fails comes
//! back.
//!
//! A cloud session archives by deleting its machine, so it has no Undo; it goes through `end_cloud`, which
//! asks first when the machine holds commits on no remote.

use futures::channel::oneshot;
use futures::future::join_all;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::notice::{self, archived_text, restore_failed_text};
use nexus_workbench::api::UpdateArgs;
use nexus_workbench::app_actions::Notice as AppActionNotice;
use nexus_workbench::crew_chips::{Crews, Session};
use serde_json::{Value, json};

use super::Workspace;
use super::notice_host::NoticeDo;
use super::overlay::OverlaySlot;
use super::row_exit::{self, Leave};
use super::runs::Runs;
use crate::cloud::words::End;

type Answer = oneshot::Receiver<Result<Value, String>>;

/// What `after` hands back: the ids and titles that changed, and the first failure.
type Then = Box<dyn FnOnce(&mut Workspace, Vec<String>, Vec<String>, Option<String>, &mut Context<Workspace>)>;

/// A session whose row leaves before its `wb_thread_update` call goes.
struct Leaving {
    id: String,
    title: String,
    runs: Runs,
    args: UpdateArgs,
}

/// "Archive with subsessions"'s tooltip.
pub(super) const ARCHIVE_TREE_TIP: &str = "Stop what still runs, then archive this session and every subsession under \
     it. Undo brings back the ones on this computer and on servers. Cloud sessions are deleted with their machines.";

impl Workspace {
    /// The sessions below `id` that are not archived, as this window knows them.
    pub(super) fn open_subsessions(&self, id: &str) -> Vec<String> {
        let sessions: Vec<&crate::code::CodeSession> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .chain(&self.code_list.archived)
            .collect();
        let crews = Crews::new(sessions.iter().map(|session| Session {
            id: &session.id,
            parent: session.parent.as_deref(),
            title: &session.title,
            facts: &session.crew,
        }));
        crews
            .below(id)
            .into_iter()
            .filter(|below| sessions.iter().any(|session| session.id == *below && !session.archived))
            .map(str::to_string)
            .collect()
    }

    /// "Archive with subsessions": what still runs in the tree stops first (the person's Stop on the session, which
    /// reaches every session below it, `linked/halts.rs`), then the session and every subsession under it archive
    /// together, with one Undo.
    pub(super) fn archive_with_subsessions(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_session_menu();
        let below = self.open_subsessions(&id);
        let busy = |id: &str| {
            self.session_by_id(id).is_some_and(|session| {
                session.crew.in_background || session.crew.status.is_some_and(|status| status.busy())
            })
        };
        if (busy(&id) || below.iter().any(|below| busy(below)))
            && let Some(runs) = self.runs(&id)
        {
            runs.stop(id.clone());
        }
        let mut ids = vec![id];
        ids.extend(below);
        self.archive_sessions(ids, window, cx);
    }

    /// Archive sessions `ids`: a cloud one with its machine, the others with Undo.
    pub(super) fn archive_sessions(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let mut here = Vec::new();
        for id in ids {
            match self.cloud_machine_for(&id) {
                Some(machine) => self.end_cloud(&id, &machine, End::Archive, false, window, cx),
                None => here.push(id),
            }
        }
        self.archive_with_undo(here, cx);
    }

    /// Archive the sessions among `ids` not archived yet, then offer Undo for the ones that were (`archiveSessions`).
    /// The first failure shows over the composer; the others still archive.
    pub(super) fn archive_with_undo(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let leaving = self.leaving(ids, |session| !session.archived, |id| archived(id, true), cx);
        self.leave_then_update(
            Leave::Archive,
            leaving,
            cx,
            Box::new(|this, done, titles, failed, cx| {
                if !done.is_empty() {
                    this.show_notice(
                        archived_text(&titles),
                        Some(("Undo", NoticeDo::Restore(done))),
                        notice::UNDO,
                        cx,
                    );
                }
                this.note_failure(failed, cx);
            }),
        );
    }

    /// An agent changed the app through an app action: the notice `archive_with_undo` shows, naming the agent's
    /// session, with Undo when the change has one. It stays as long as any notice: the person did not ask for it.
    pub(super) fn show_app_action(&mut self, notice: AppActionNotice, cx: &mut Context<Self>) {
        let action = notice.undo.map(|token| {
            (
                "Undo",
                NoticeDo::UndoAppAction {
                    thread_id: notice.thread_id,
                    token,
                },
            )
        });
        self.show_notice(notice.text, action, notice::NOTICE, cx);
    }

    /// The person's Undo on an agent's app action: the store that ran it replays its undo. A failure shows in the
    /// notice, since the button that asked is gone.
    pub(super) fn undo_app_action(&mut self, thread_id: &str, token: String, cx: &mut Context<Self>) {
        let Some(runs) = self.runs(thread_id) else {
            self.show_notice(undo_failed_text(GONE), None, notice::NOTICE, cx);
            return;
        };
        let answer = runs.call("wb_app_action_undo", json!({ "token": token }));
        cx.spawn(async move |this, cx| {
            let failed = match answer.await {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => Some(error),
                Err(_) => Some("The command's answer was lost.".to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(error) = failed {
                    this.show_notice(undo_failed_text(&error), None, notice::NOTICE, cx);
                }
                this.refresh_code(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Settle the sessions among `ids` not settled or archived yet, as a merge settles them: each goes to the
    /// "Settled" group. The first failure shows over the composer.
    pub(super) fn settle_sessions(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let leaving = self.leaving(
            ids,
            |session| !session.settled && !session.archived,
            |id| UpdateArgs {
                thread_id: id.to_string(),
                settled: Some(true),
                ..UpdateArgs::default()
            },
            cx,
        );
        self.leave_then_update(
            Leave::Settle,
            leaving,
            cx,
            Box::new(|this, _, _, failed, cx| this.note_failure(failed, cx)),
        );
    }

    /// Undo: back from the archive. A failure shows in the notice, since the button that asked is gone.
    pub(super) fn restore_sessions(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        // A row still folded in its old place shows again at once.
        self.sidebar.edit(cx, |sidebar, cx| {
            for id in &ids {
                sidebar.row_exits.clear(id);
            }
            cx.notify();
        });
        let asked: Vec<_> = ids
            .into_iter()
            .filter_map(|id| {
                let answer = self.runs(&id)?.call("wb_thread_update", json!(archived(&id, false)));
                Some(((id, String::new()), answer))
            })
            .collect();
        self.after(
            asked,
            cx,
            Box::new(|this, _, _, failed, cx| {
                if let Some(error) = failed {
                    this.show_notice(restore_failed_text(&error), None, notice::NOTICE, cx);
                }
            }),
        );
    }

    /// The sessions among `ids` that `wanted` keeps, each with its call's `args`. A read-only one is refused.
    fn leaving(
        &mut self,
        ids: Vec<String>,
        wanted: impl Fn(&crate::code::CodeSession) -> bool,
        args: impl Fn(&str) -> UpdateArgs,
        cx: &mut Context<Self>,
    ) -> Vec<Leaving> {
        let mut leaving = Vec::new();
        for id in ids {
            let Some(session) = self.session_by_id(&id).filter(|session| wanted(session)) else {
                continue;
            };
            let title = session.title.clone();
            let Some(runs) = self.runs(&id) else {
                self.refuse_read_only(cx);
                continue;
            };
            let args = args(&id);
            leaving.push(Leaving { id, title, runs, args });
        }
        cx.notify();
        leaving
    }

    /// Each row in `leaving` leaves its place, then its call goes once the row has folded, so the list's refresh
    /// finds the slot closed already. A row whose call fails comes back.
    fn leave_then_update(&mut self, leave: Leave, leaving: Vec<Leaving>, cx: &mut Context<Self>, then: Then) {
        if leaving.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        self.sidebar.edit(cx, |sidebar, cx| {
            for row in &leaving {
                sidebar.row_exits.start(&row.id, leave, now);
            }
            cx.notify();
        });
        let wait = row_exit::leave_length(cx.reduce_motion());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let sent = this.update(cx, |this, cx| {
                let ids: Vec<String> = leaving.iter().map(|row| row.id.clone()).collect();
                let asked = leaving
                    .into_iter()
                    .map(|row| {
                        let answer = row.runs.call("wb_thread_update", json!(row.args));
                        ((row.id, row.title), answer)
                    })
                    .collect();
                this.after(
                    asked,
                    cx,
                    Box::new(move |this, done, titles, failed, cx| {
                        let reduced = cx.reduce_motion();
                        let now = std::time::Instant::now();
                        this.sidebar.edit(cx, |sidebar, cx| {
                            for id in ids.iter().filter(|id| !done.contains(id)) {
                                sidebar.row_exits.bring_back(id, now, reduced);
                            }
                            cx.notify();
                        });
                        then(this, done, titles, failed, cx);
                    }),
                );
            });
            if let Err(error) = sent {
                eprintln!("nexus-desktop-gpui: the sessions' change had no window: {error}");
            }
        })
        .detach();
    }

    /// The first failure, over the composer.
    fn note_failure(&mut self, failed: Option<String>, cx: &mut Context<Self>) {
        if let Some(error) = failed {
            self.composer.edit(cx, |composer, _| composer.note = Some(error.into()));
        }
    }

    /// Once every call in `asked` answers: the ids and titles that changed, and the first failure. The sessions are
    /// read again either way.
    fn after(&mut self, asked: Vec<((String, String), Answer)>, cx: &mut Context<Self>, then: Then) {
        if asked.is_empty() {
            return;
        }
        let (sessions, answers): (Vec<_>, Vec<_>) = asked.into_iter().unzip();
        cx.spawn(async move |this, cx| {
            let answers = join_all(answers).await;
            let _ = this.update(cx, |this, cx| {
                let (mut done, mut titles, mut failed) = (Vec::new(), Vec::new(), None);
                for ((id, title), answer) in sessions.into_iter().zip(answers) {
                    match answer {
                        Ok(Ok(_)) => {
                            done.push(id);
                            titles.push(title);
                        }
                        Ok(Err(error)) => {
                            failed.get_or_insert(error);
                        }
                        Err(_) => {
                            failed.get_or_insert("The command's answer was lost.".to_string());
                        }
                    }
                }
                then(this, done, titles, failed, cx);
                this.refresh_code(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

/// Why an agent's change can't be undone from this window: its session is not one it reaches.
const GONE: &str = "The session that made the change is gone.";

/// What the notice says when Undo could not put an agent's change back.
fn undo_failed_text(error: &str) -> String {
    format!("Couldn\u{2019}t undo: {error}")
}

/// `wb_thread_update`'s arguments that archive session `id`, or bring it back.
fn archived(id: &str, archived: bool) -> UpdateArgs {
    UpdateArgs {
        thread_id: id.to_string(),
        archived: Some(archived),
        ..UpdateArgs::default()
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;

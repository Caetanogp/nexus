//! The page's project memory: each synced project's notes, and the edits that wait for the person. The app syncs them
//! (`nexus_desktop_services::project_memory`); the page reads the caches and settles the review here. It shows while
//! `NEXUS_UI_PROJECT_MEMORY` is on, whether or not local memory is on.

use std::io;
use std::path::PathBuf;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::project::{Access, Kept, Op, OpKind, OpState, ProjectCache, ProjectNote, Seen, SyncState};

use super::SharedMemory;
use crate::palette::Palette;
use crate::ui;

/// One synced project, as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectNotes {
    pub name: String,
    pub cache: PathBuf,
    pub notes: Vec<NoteRow>,
    pub review: Vec<ReviewRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NoteRow {
    pub note_id: String,
    pub title: String,
    pub preview: String,
    /// "Not sent yet" or "Waits for you"; None once synced.
    pub state: Option<&'static str>,
    /// What the row shows, so a delete is checked against the note the person saw.
    pub seen: Seen,
    /// The person may delete it: they can write to the project, and the note doesn't wait in review.
    pub delete: bool,
}

/// An edit Gateway didn't take, and what the person can do with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReviewRow {
    pub op_id: String,
    pub title: String,
    pub why: &'static str,
    /// The note's revision as the page showed it, for Keep mine.
    pub shown: Option<i64>,
    /// The draft's text, and Gateway's version of the note beside it, as one read gave them.
    pub draft: Option<String>,
    pub current: Option<String>,
    pub keep: bool,
    pub save_as_new: bool,
}

/// What the person chose for an edit in review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Settle {
    KeepMine,
    SaveAsNew,
    Discard,
}

/// Reads every synced project's notes and review, off the UI thread. None while the flag is off.
pub(super) fn read() -> Vec<ProjectNotes> {
    if !crate::services::config::project_memory_enabled() {
        return Vec::new();
    }
    nexus_workbench::project_memory_launch::ready()
        .into_iter()
        .filter_map(|(name, cache)| match load(name, cache) {
            Ok(project) => project,
            Err(error) => {
                log::warn!("project memory: a cache did not read: {}", error.kind());
                None
            }
        })
        .collect()
}

/// The synced projects a finished read shows. A read that started before a project's memory changed state is stale:
/// the page keeps what it shows, and the watcher reads again. Either way only projects still `ready` stay, so a slow
/// read can't bring back revoked notes.
pub(super) fn settled(
    read: Vec<ProjectNotes>,
    started: u64,
    shown: Vec<ProjectNotes>,
    now: u64,
    ready: &[(String, PathBuf)],
) -> Vec<ProjectNotes> {
    still_ready(if started == now { read } else { shown }, ready)
}

/// The projects whose memory is still ready here (`project_memory_launch::ready`): a project whose access went, or
/// that left, drops at once, without reading any cache.
pub(super) fn still_ready(projects: Vec<ProjectNotes>, ready: &[(String, PathBuf)]) -> Vec<ProjectNotes> {
    projects
        .into_iter()
        .filter(|project| ready.iter().any(|(_, cache)| *cache == project.cache))
        .collect()
}

/// One project's page, read in one transaction. None without read access: nothing shows, drafts included, and the
/// drafts stay in the outbox.
pub(super) fn load(name: String, cache: PathBuf) -> io::Result<Option<ProjectNotes>> {
    let Some(opened) = ProjectCache::open_existing(&cache)? else {
        return Ok(None);
    };
    let Some(page) = opened.review_page()? else {
        return Ok(None);
    };
    let write = page.access == Access::Write;
    let notes = page
        .notes
        .into_iter()
        .map(|view| NoteRow {
            note_id: view.note.id.clone(),
            title: view.note.title.clone(),
            preview: nexus_agent_memory::preview(&view.note.body),
            state: match view.state {
                SyncState::Synced => None,
                SyncState::Pending => Some("Not sent yet"),
                SyncState::Review => Some("Waits for you"),
            },
            delete: write && view.state != SyncState::Review,
            seen: view.seen,
        })
        .collect();
    let review = page
        .review
        .iter()
        .map(|reviewed| review_row(&reviewed.op, reviewed.current.as_ref(), write))
        .collect();
    Ok(Some(ProjectNotes {
        name,
        cache,
        notes,
        review,
    }))
}

/// How an edit in review reads, and which choices it has. `current` is Gateway's version of the note, None when it is
/// gone. Without write access only Discard is offered: Gateway would refuse the rest.
pub(super) fn review_row(op: &Op, current: Option<&ProjectNote>, write: bool) -> ReviewRow {
    let shown = current.map(|note| note.revision);
    let deleted = matches!(op.state, OpState::Conflict { deleted: true, .. });
    let why = match (&op.state, op.kind) {
        (OpState::Conflict { deleted: true, .. }, _) => "Deleted elsewhere since this edit.",
        (OpState::Conflict { .. }, OpKind::Delete) => "Changed elsewhere since you deleted it.",
        (OpState::Conflict { .. }, _) => "Changed elsewhere since this edit.",
        (OpState::Expired, _) => "Not sent within 29 days.",
        (OpState::Refused(_), _) => "The project didn't take this change.",
        (OpState::Pending, _) => "Waiting to be sent.",
    };
    let has_text = op.draft.is_some();
    ReviewRow {
        op_id: op.op_id.clone(),
        title: op
            .draft
            .as_ref()
            .map(|draft| draft.title.clone())
            .unwrap_or_else(|| "Delete a note".into()),
        why,
        shown,
        draft: op.draft.as_ref().map(|draft| draft.body.clone()),
        current: current.map(|note| note.body.clone()),
        // A delete of a note that is gone has nothing to keep; a draft whose note is gone saves as a new note.
        keep: write && shown.is_some() && !deleted,
        save_as_new: write && has_text && (shown.is_none() || deleted),
    }
}

/// Settle `op_id` in `cache` as the person chose; answers what the page says.
pub(super) fn settle(cache: &std::path::Path, op_id: &str, shown: Option<i64>, choice: Settle) -> io::Result<String> {
    let Some(mut opened) = ProjectCache::open_existing(cache)? else {
        return Ok("This project's memory is gone from this computer.".into());
    };
    Ok(match choice {
        Settle::KeepMine => match opened.keep_mine(op_id, shown)? {
            Kept::Queued(_) => "Your edit is queued again.".into(),
            Kept::Gone => "Nothing left to send.".into(),
            Kept::Purged => "The project's notes were deleted, so there is nothing left to delete.".into(),
            Kept::NoteGone => "The note is gone. Save yours as a new note, or discard it.".into(),
        },
        Settle::SaveAsNew => match opened.save_as_new(op_id)? {
            Some(_) => "Saved as a new note. It will be sent shortly.".into(),
            None => "Nothing left to save.".into(),
        },
        Settle::Discard => {
            opened.discard(op_id)?;
            "Your edit is discarded.".into()
        }
    })
}

/// Delete note `note_id` of `cache` as the page showed it (`seen`). The note hides at once and goes to Gateway with the
/// next sync; that is the whole answer, so a delete that works says nothing. If Gateway refuses it, or the note changed
/// elsewhere, it shows again and waits in review with the reason. A deleted note is never brought back, so the page
/// asks first. Answers a line only when nothing could happen.
pub(super) fn delete(cache: &std::path::Path, note_id: &str, seen: &Seen) -> io::Result<Option<String>> {
    let Some(mut opened) = ProjectCache::open_existing(cache)? else {
        return Ok(Some("This project's memory is gone from this computer.".into()));
    };
    opened.delete_confirmed(note_id, seen)?;
    Ok(None)
}

/// The note Delete opened on, as (cache, note ID, version shown).
pub(super) type Target = (std::path::PathBuf, String, Seen);

/// Takes the confirm when `clicked`, the target of the confirm button that was drawn, is still the one being confirmed.
/// A click on a confirm drawn before another row's Delete took over finds another target, and does nothing.
pub(super) fn take_confirmed(confirming: &mut Option<Target>, clicked: &Target) -> Option<Target> {
    if confirming.as_ref() == Some(clicked) {
        confirming.take()
    } else {
        None
    }
}

/// Keeps the confirm only while a row still shows its note at that version, with Delete: a note that left the page,
/// changed, or lost Delete takes its confirm with it, and the confirm doesn't come back when the row does.
pub(super) fn confirm_still_shown(confirming: Option<Target>, projects: &[ProjectNotes]) -> Option<Target> {
    confirming.filter(|(cache, note_id, seen)| {
        projects
            .iter()
            .filter(|project| &project.cache == cache)
            .any(|project| {
                project
                    .notes
                    .iter()
                    .any(|note| note.delete && &note.note_id == note_id && &note.seen == seen)
            })
    })
}

impl SharedMemory {
    /// Show `projects`, and drop a confirm whose note they no longer show.
    pub(super) fn show_project_memory(&mut self, projects: Vec<ProjectNotes>) {
        self.confirming_note = confirm_still_shown(self.confirming_note.take(), &projects);
        self.snapshot.project_memory = projects;
    }

    /// Delete `clicked`, the note its confirm showed, as the page showed it when Delete opened. While another action
    /// runs, the click does nothing and the confirm stays, so the person can press it once that action ends.
    pub(super) fn delete_note(&mut self, clicked: &Target, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((cache, note_id, seen)) = take_confirmed(&mut self.confirming_note, clicked) else {
            log::info!("memory page: a confirm drawn for another note was clicked; nothing deleted");
            return;
        };
        self.operate(move |_, _| delete(&cache, &note_id, &seen), cx);
    }

    /// A note row's Delete, and its confirm in place.
    fn note_actions(
        &self,
        cache: &std::path::Path,
        note: &NoteRow,
        key: &str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let actions = h_flex().gap_2();
        if !note.delete {
            return actions;
        }
        // The version Delete opened on: the confirm shows while the row still shows it, and deletes that one.
        let target: Target = (cache.to_path_buf(), note.note_id.clone(), note.seen.clone());
        let button = |label: &'static str, name: &str, primary: bool| {
            let selector = format!("{key}-{name}");
            let id = SharedString::from(selector.clone());
            let button = if primary {
                ui::button(id, label, palette)
            } else {
                ui::ghost_button(id, label, palette)
            };
            button.debug_selector(move || selector.clone())
        };
        if self.confirming_note.as_ref() != Some(&target) {
            return actions.child(
                button("Delete", "delete", false).on_click(cx.listener(move |this, _, _, cx| {
                    this.confirming_note = Some(target.clone());
                    cx.notify();
                })),
            );
        }
        actions
            .child(
                button("Cancel", "cancel", false).on_click(cx.listener(|this, _, _, cx| {
                    this.confirming_note = None;
                    cx.notify();
                })),
            )
            .child(
                button("Delete for everyone", "confirm", true)
                    .when(self.busy, |button| button.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_note(&target, cx))),
            )
    }

    /// Read the synced projects again each time one's memory changes state, so an open page drops a project's notes
    /// once its read access goes.
    pub(super) fn watch_project_memory(cx: &mut Context<Self>) -> Task<()> {
        let seen = nexus_workbench::project_memory_launch::changes();
        cx.spawn(async move |this, cx| {
            let mut seen = seen;
            loop {
                let wait = crate::services::wakeups::pace(std::time::Duration::from_secs(2), cx);
                cx.background_executor().timer(wait).await;
                let now = nexus_workbench::project_memory_launch::changes();
                if now == seen {
                    continue;
                }
                // A project that is no longer ready leaves the page now, before any read: syncs elsewhere that keep
                // moving the counter can't keep it on screen.
                if this.update(cx, |this, cx| this.drop_unready(cx)).is_err() {
                    return;
                }
                let read = cx.background_executor().spawn(async { read() }).await;
                let latest = nexus_workbench::project_memory_launch::changes();
                seen = now;
                let ready = nexus_workbench::project_memory_launch::ready();
                if this
                    .update(cx, |this, cx| {
                        let shown = std::mem::take(&mut this.snapshot.project_memory);
                        this.show_project_memory(settled(read, now, shown, latest, &ready));
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
    }

    fn drop_unready(&mut self, cx: &mut Context<Self>) {
        let ready = nexus_workbench::project_memory_launch::ready();
        let shown = std::mem::take(&mut self.snapshot.project_memory);
        let before = shown.len();
        self.show_project_memory(still_ready(shown, &ready));
        if self.snapshot.project_memory.len() != before {
            cx.notify();
        }
    }

    fn settle_review(&mut self, cache: PathBuf, row: &ReviewRow, choice: Settle, cx: &mut Context<Self>) {
        let (op_id, shown) = (row.op_id.clone(), row.shown);
        self.operate(move |_, _| settle(&cache, &op_id, shown, choice).map(Some), cx);
    }

    /// Each synced project's notes, with its edits in review first.
    pub(super) fn project_memory(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.snapshot.project_memory.is_empty() {
            // D155: paused by a sign-out's unfinished cleanup, no project shows; the section says why.
            return nexus_workbench::project_memory_launch::paused().then(|| {
                v_flex()
                    .gap_3()
                    .child(ui::group_head("Project memory", palette))
                    .child(ui::footnote(nexus_agent_memory::tools::PAUSED, palette))
            });
        }
        let mut page = v_flex().gap_3();
        for (index, project) in self.snapshot.project_memory.iter().enumerate() {
            let review = project.review.iter().enumerate().map(|(row_index, row)| {
                let choice = |label: &'static str, key: &str, choice: Settle, cx: &mut Context<Self>| {
                    let (cache, row) = (project.cache.clone(), row.clone());
                    let selector = format!("project-memory-{index}-{row_index}-{key}");
                    ui::ghost_button(SharedString::from(selector.clone()), label, palette)
                        .debug_selector(move || selector.clone())
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.settle_review(cache.clone(), &row, choice, cx)),
                        )
                };
                let actions = h_flex()
                    .gap_2()
                    .when(row.keep, |actions| {
                        actions.child(choice("Keep mine", "keep", Settle::KeepMine, cx))
                    })
                    .when(row.save_as_new, |actions| {
                        actions.child(choice("Save as new", "new", Settle::SaveAsNew, cx))
                    })
                    .child(choice("Discard", "discard", Settle::Discard, cx));
                let texts = [("Your edit", &row.draft), ("The note now", &row.current)]
                    .into_iter()
                    .filter_map(|(label, text)| {
                        text.as_ref()
                            .map(|text| ui::footnote(format!("{label}: {text}"), palette))
                    });
                Some(
                    v_flex()
                        .child(ui::setting_row(row.title.clone(), row.why, actions, palette))
                        .children(texts)
                        .into_any_element(),
                )
            });
            let review = review.collect::<Vec<_>>();
            let notes = project.notes.iter().enumerate().map(|(note_index, note)| {
                let detail = match note.state {
                    Some(state) => format!("{state} · {}", note.preview),
                    None => note.preview.clone(),
                };
                let key = format!("project-memory-{index}-note-{note_index}");
                let actions = self.note_actions(&project.cache, note, &key, palette, cx);
                Some(ui::setting_row(note.title.clone(), detail, actions, palette).into_any_element())
            });
            let notes = notes.collect::<Vec<_>>();
            page = page.child(ui::group_head(format!("{} · project memory", project.name), palette));
            if !project.review.is_empty() {
                page = page
                    .child(ui::footnote("These edits wait for you.", palette))
                    .child(ui::group(review, palette));
            }
            page = if project.notes.is_empty() {
                page.child(ui::footnote("No notes yet.", palette))
            } else {
                page.child(ui::group(notes, palette))
            };
        }
        Some(page)
    }
}

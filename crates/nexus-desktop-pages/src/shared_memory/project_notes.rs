//! The page's project memory: each synced project's notes, and the edits that wait for the person. The app syncs them
//! (`nexus_desktop_services::project_memory`); the page reads the caches and settles the review here. It shows while
//! `NEXUS_UI_PROJECT_MEMORY` is on, whether or not local memory is on.

use std::io;
use std::path::PathBuf;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::project::{Access, Kept, Op, OpKind, OpState, ProjectCache, ProjectNote, SyncState};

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
    pub title: String,
    pub preview: String,
    /// "Not sent yet" or "Waits for you"; None once synced.
    pub state: Option<&'static str>,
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
            title: view.note.title.clone(),
            preview: nexus_agent_memory::preview(&view.note.body),
            state: match view.state {
                SyncState::Synced => None,
                SyncState::Pending => Some("Not sent yet"),
                SyncState::Review => Some("Waits for you"),
            },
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

impl SharedMemory {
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
                        this.snapshot.project_memory = settled(read, now, shown, latest, &ready);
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
        self.snapshot.project_memory = still_ready(shown, &ready);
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
            return None;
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
            let notes = project.notes.iter().map(|note| {
                let detail = match note.state {
                    Some(state) => format!("{state} · {}", note.preview),
                    None => note.preview.clone(),
                };
                Some(ui::setting_row(note.title.clone(), detail, div(), palette).into_any_element())
            });
            page = page.child(ui::group_head(format!("{} · project memory", project.name), palette));
            if !project.review.is_empty() {
                page = page
                    .child(ui::footnote("These edits wait for you.", palette))
                    .child(ui::group(review.collect::<Vec<_>>(), palette));
            }
            page = if project.notes.is_empty() {
                page.child(ui::footnote("No notes yet.", palette))
            } else {
                page.child(ui::group(notes.collect::<Vec<_>>(), palette))
            };
        }
        Some(page)
    }
}

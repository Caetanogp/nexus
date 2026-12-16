//! The "/" menu's state between frames: the highlighted row, the Esc that closed it, its scroll, the "@" menu that
//! shares its popup, and the commands a session that has not started borrows. The app's `workspace/slash.rs` reads
//! the composer and runs the picks.

use std::cell::RefCell;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::*;
use nexus_desktop_models::code_sessions::CodeProject;
use nexus_desktop_models::slash::{SlashAt, SlashCommand, slash_at};
use nexus_workbench::event::SessionAgent;

use crate::mention::MentionState;
use crate::menu::{MenuRow, menu_row_child};

pub mod recent;
use recent::RecentKey;

/// The menu's state between frames.
#[derive(Default)]
pub struct SlashState {
    /// The highlighted row, for `query`: another query starts again at the top.
    active: usize,
    query: String,
    /// The composer's text when Esc closed the menu: it stays closed until the text changes (then this clears, so
    /// typing the same text again opens it).
    dismissed: RefCell<Option<String>>,
    scroll: ScrollHandle,
    /// The "@" and "#" menu (`mention.rs`), which shares this one's popup.
    pub mention: MentionState,
    /// The agent's commands a session that has not started borrows (`recent_sources`).
    pub recent: Recent,
}

/// The commands borrowed for one project and agent, read again at each new "/" typed (`slash_recent.rs`).
#[derive(Default)]
pub struct Recent {
    pub key: Option<RecentKey>,
    pub commands: Option<Vec<String>>,
    /// The composer had a "/" at its last edit: the next "/" after it loses them reads again.
    pub typed: bool,
    /// Keeps the read alive: dropping it cancels the read.
    pub _read: Option<Task<()>>,
}

/// The sessions whose reported commands a new session in `project` with `agent` borrows, the best first: the
/// project's, then any other project's on this computer (Claude Code's user skills and plugins are the same in each),
/// the latest first. A server's project borrows none: its skills are the server's.
// A plain two-key sort, as the app had it; `sort_by_key` would need `Reverse` and read worse.
#[allow(clippy::unnecessary_sort_by)]
pub fn recent_sources(projects: &[CodeProject], project: Option<&str>, agent: SessionAgent) -> Vec<String> {
    if projects
        .iter()
        .any(|p| Some(p.id.as_str()) == project && p.machine.is_some())
    {
        return Vec::new();
    }
    let mut sessions: Vec<(bool, i64, &str)> = projects
        .iter()
        .filter(|p| p.machine.is_none())
        .flat_map(|p| p.sessions.iter().map(move |s| (Some(p.id.as_str()) == project, s)))
        .filter(|(_, s)| s.agent == agent && s.machine.is_none())
        .map(|(own, s)| (own, s.updated_at, s.id.as_str()))
        .collect();
    sessions.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    sessions.into_iter().map(|(_, _, id)| id.to_string()).collect()
}

impl SlashState {
    /// The "/" word at `caret` in `text`, unless a selection covers it or Esc closed the menu for this text. Any other
    /// text clears the Esc, so typing the same text again opens the menu.
    pub fn word(&self, text: &str, caret: usize, selected: bool) -> Option<SlashAt> {
        if selected {
            return None;
        }
        let mut dismissed = self.dismissed.borrow_mut();
        match dismissed.as_deref() {
            Some(closed) if closed == text => return None,
            Some(_) => *dismissed = None,
            None => {}
        }
        drop(dismissed);
        slash_at(text, caret)
    }

    /// Editing starts a fresh search. Keep the first hit visible even after scrolling through a longer list.
    pub fn edited(&mut self) {
        self.query.clear();
        self.active = 0;
        self.scroll.scroll_to_item(0);
    }

    /// The highlighted row for `query`: another query starts again at the top.
    pub fn active_for(&self, query: &str, rows: usize) -> usize {
        if self.query == query {
            self.active.min(rows.saturating_sub(1))
        } else {
            0
        }
    }

    /// Up or Down: the next row, wrapping, scrolled into view.
    pub fn step(&mut self, query: String, rows: &[SlashCommand], down: bool) {
        let active = self.active_for(&query, rows.len());
        self.active = if down {
            (active + 1) % rows.len()
        } else {
            (active + rows.len() - 1) % rows.len()
        };
        self.query = query;
        let child = menu_row_child(rows.iter().map(|row| row.action.is_some()), self.active);
        self.scroll.scroll_to_item(child);
    }

    /// Esc: the menu stays closed while the text is `text`.
    pub fn dismiss(&self, text: String) {
        *self.dismissed.borrow_mut() = Some(text);
    }

    /// A pick filled the word: the next menu starts at the top.
    pub fn picked(&mut self) {
        self.active = 0;
    }

    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }
}

/// The slash menu's rows as the popup draws them: "Commands" then "Skills", each "/name" and its hint (or why it can't
/// run, dimmed).
pub fn menu_rows(rows: &[SlashCommand]) -> Vec<MenuRow> {
    rows.iter()
        .map(|row| {
            let command = row.action.is_some();
            MenuRow {
                group: if command { "Commands" } else { "Skills" },
                icon: if command {
                    Lucide::SquareTerminal
                } else {
                    Lucide::Sparkles
                }
                .into(),
                name: format!("/{}", row.name).into(),
                hint: row.reason.map_or(row.hint.clone(), str::to_string).into(),
                dim: row.reason.is_some(),
                ..Default::default()
            }
        })
        .collect()
}

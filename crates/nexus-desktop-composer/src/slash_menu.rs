//! The "/" menu's state between frames: the highlighted row, the Esc that closed it, its scroll, the "@" menu that
//! shares its popup, the current harness inventory, and the rows it showed last. The app's `workspace/slash.rs` reads
//! the composer and runs the picks.
//!
//! Rows land while the menu is open, as each source answers (`discovery`). The highlight follows its row's name, rows
//! already shown keep their order, and late rows join at the end of their group, so nothing the person is looking at
//! jumps. A press right after the rows moved is ignored ([`SlashState::settled`]), so it never lands on a row that
//! slid under the pointer.

use std::cell::RefCell;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::*;
use nexus_desktop_models::slash::{SlashAt, SlashCommand, mcp_prompt, slash_at};
use nexus_workbench::code_skills::Source;

use crate::mention::MentionState;
use crate::menu::{MenuFoot, MenuRow, RowKind, menu_row_child};

pub mod discovery;

use discovery::SourceState;

/// What the open menu showed last, for one query.
#[derive(Default)]
struct Shown {
    query: Option<String>,
    names: Vec<String>,
    /// When rows last landed or left under the same query.
    moved: Option<Instant>,
    /// Rows that landed under the same query, and when: each fades in for its arrival's length.
    landed: Vec<(String, Instant)>,
    chrome: Chrome,
}

/// What the open menu draws besides its rows. Either one coming or going moves the rows, like a row landing does.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Chrome {
    /// The foot line (what still loads, or what failed).
    pub foot: bool,
    /// The still placeholder rows of a first read.
    pub placeholders: bool,
}

/// The menu's state between frames.
#[derive(Default)]
pub struct SlashState {
    /// The highlighted row's name, for `query`: another query starts again at the top.
    active: Option<String>,
    query: String,
    /// The composer's text when Esc closed the menu: it stays closed until the text changes (then this clears, so
    /// typing the same text again opens it).
    dismissed: RefCell<Option<String>>,
    shown: RefCell<Shown>,
    scroll: ScrollHandle,
    /// The "@" and "#" menu (`mention.rs`), which shares this one's popup.
    pub mention: MentionState,
    pub discovery: discovery::Discovery,
}

/// A row's group, in the menu's order: Nexus's commands, then the agent's, then its MCP servers' prompts.
fn rank(row: &SlashCommand) -> u8 {
    if row.action.is_some() {
        0
    } else if mcp_prompt(&row.name).is_some() {
        2
    } else {
        1
    }
}

/// The MCP group's header. Prompts read from an earlier session say so: they may have changed since.
fn mcp_group(saved: bool) -> &'static str {
    if saved { "MCP · from your last session" } else { "MCP" }
}

/// The open menu's rows, given the names it `shown` last for the same query: groups keep their order, rows already
/// shown keep theirs and come first in their group, and rows that landed since follow in their own order, marked
/// arrived. With nothing shown yet (`None`), rows only group, and none is marked.
pub fn settle(shown: Option<&[String]>, rows: Vec<SlashCommand>) -> Vec<(SlashCommand, bool)> {
    let place = |row: &SlashCommand| {
        shown
            .and_then(|names| names.iter().position(|name| *name == row.name))
            .unwrap_or(usize::MAX)
    };
    let mut rows: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let arrived = shown.is_some() && place(&row) == usize::MAX;
            (row, arrived)
        })
        .collect();
    rows.sort_by_key(|(row, _)| (rank(row), place(row)));
    rows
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

    /// `rows` for `query` in the order the open menu keeps ([`settle`]).
    pub fn order(&self, query: &str, rows: Vec<SlashCommand>) -> Vec<(SlashCommand, bool)> {
        let shown = self.shown.borrow();
        let same = shown.query.as_deref() == Some(query);
        let names = same.then_some(shown.names.as_slice());
        let landing = |name: &str| {
            same && shown
                .landed
                .iter()
                .any(|(landed, at)| landed == name && at.elapsed() < nexus_desktop_ui::motion::UI_LONG)
        };
        settle(names, rows)
            .into_iter()
            .map(|(row, arrived)| {
                let arrived = arrived || landing(&row.name);
                (row, arrived)
            })
            .collect()
    }

    /// The menu drew `rows` for `query`, with `chrome`. Rows that landed or left under the same query, or the foot line
    /// or placeholders coming or going, start the press guard: each shifts the rows the pointer is over.
    pub fn remember(&self, query: &str, rows: &[SlashCommand], chrome: Chrome) {
        let mut shown = self.shown.borrow_mut();
        let same = shown.query.as_deref() == Some(query);
        let same_rows = shown.names.iter().eq(rows.iter().map(|row| &row.name));
        if same && same_rows && shown.chrome == chrome {
            return;
        }
        shown.chrome = chrome;
        if same {
            let now = Instant::now();
            shown.moved = Some(now);
            let new: Vec<_> = rows
                .iter()
                .filter(|row| !shown.names.contains(&row.name))
                .map(|row| (row.name.clone(), now))
                .collect();
            shown.landed.extend(new);
        } else {
            shown.landed.clear();
        }
        shown.query = Some(query.to_owned());
        shown.names = rows.iter().map(|row| row.name.clone()).collect();
    }

    /// The menu closed: the next one sorts afresh.
    pub fn forget(&self) {
        *self.shown.borrow_mut() = Shown::default();
    }

    /// No row moved within the last [`HOVER`](nexus_desktop_ui::motion::HOVER): a press picks what is under it.
    pub fn settled(&self) -> bool {
        self.shown
            .borrow()
            .moved
            .is_none_or(|moved| moved.elapsed() >= nexus_desktop_ui::motion::HOVER)
    }

    /// The highlighted row for `query`: the row named as before, or the top for another query or a name now gone.
    pub fn active_for(&self, query: &str, rows: &[SlashCommand]) -> usize {
        if self.query != query {
            return 0;
        }
        self.active
            .as_ref()
            .and_then(|name| rows.iter().position(|row| row.name == *name))
            .unwrap_or(0)
    }

    /// Up or Down: the next row, wrapping, scrolled into view.
    pub fn step(&mut self, query: String, rows: &[SlashCommand], down: bool) {
        let active = self.active_for(&query, rows);
        let next = if down {
            (active + 1) % rows.len()
        } else {
            (active + rows.len() - 1) % rows.len()
        };
        self.active = Some(rows[next].name.clone());
        self.query = query;
        let child = menu_row_child(rows.iter().map(rank), next);
        self.scroll.scroll_to_item(child);
    }

    /// Esc: the menu stays closed while the text is `text`.
    pub fn dismiss(&self, text: String) {
        *self.dismissed.borrow_mut() = Some(text);
    }

    /// A pick filled the word: the next menu starts at the top.
    pub fn picked(&mut self) {
        self.active = None;
    }

    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }
}

/// The slash menu's rows as the popup draws them: "Commands", "Skills", then "MCP", each "/name" and its hint (or why
/// it can't run, dimmed). An MCP prompt shows as "/prompt" with its server as the hint; `mcp_saved` says the prompts
/// come from the project's last session, not this one. A row marked arrived fades in as it lands. A source still on
/// its first read holds two still placeholder rows under its group (`placeholders`).
pub fn menu_rows(rows: &[(SlashCommand, bool)], placeholders: bool, mcp_saved: bool) -> Vec<MenuRow> {
    let mut out: Vec<MenuRow> = rows
        .iter()
        .map(|(row, arrived)| {
            let command = row.action.is_some();
            if let Some((server, prompt)) = mcp_prompt(&row.name).filter(|_| !command) {
                return MenuRow {
                    group: mcp_group(mcp_saved),
                    icon: Lucide::Server.into(),
                    name: format!("/{prompt}").into(),
                    hint: row.reason.unwrap_or(server).to_owned().into(),
                    dim: row.reason.is_some(),
                    arrived: *arrived,
                    ..Default::default()
                };
            }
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
                arrived: *arrived,
                ..Default::default()
            }
        })
        .collect();
    if placeholders && !out.iter().any(|row| row.group == "Skills") {
        let hold = MenuRow {
            group: "Skills",
            kind: RowKind::Placeholder,
            ..Default::default()
        };
        out.extend([hold.clone(), hold]);
    }
    out
}

/// What a source is called in the foot line, for `harness` (its label, such as "Codex").
fn source_name(source: Source, harness: &str, skills: bool) -> String {
    match source {
        Source::Harness if skills => format!("{harness} skills"),
        Source::Harness => format!("{harness} commands"),
        Source::Mcp => "MCP commands".into(),
    }
}

/// The menu's foot line for the sources' `states`: what is still being read, else what failed, else nothing.
/// `skills` says the harness's read lists skills (Codex) rather than commands (Claude Code).
pub fn foot(states: &[(Source, SourceState)], harness: &str, skills: bool) -> Option<MenuFoot> {
    let of = |state| {
        states
            .iter()
            .filter(move |(_, now)| *now == state)
            .map(|(source, _)| *source)
            .collect::<Vec<_>>()
    };
    let (loading, failed) = (of(SourceState::Loading), of(SourceState::Failed));
    if let [first, rest @ ..] = loading.as_slice() {
        let text = match rest {
            [] => format!("Reading {}…", source_name(*first, harness, skills)),
            _ => format!("Reading {} and MCP…", source_name(*first, harness, skills)),
        };
        return Some(MenuFoot {
            text: text.into(),
            loading: true,
        });
    }
    let first = failed.first()?;
    Some(MenuFoot {
        text: format!("Couldn’t read {}", source_name(*first, harness, skills)).into(),
        loading: false,
    })
}

#[cfg(test)]
#[path = "slash_menu_tests.rs"]
mod tests;

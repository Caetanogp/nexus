//! The sidebar's find field state and its rules: which rows a query keeps, when messages are searched, and how a
//! message hit's snippet splits into plain and matched runs. The sidebar opens and closes the field here
//! ([`Sidebar::open_filter_scope`]); the app's `workspace/sidebar_filter.rs` runs the message search and draws the
//! field and the hits.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use nexus_desktop_services::model::SessionSummary;
use nexus_desktop_sessions::code::{CodeProject, CodeSession};
use nexus_desktop_ui::i18n::tr;

use crate::view::{Sidebar, SidebarEvent};

/// Message search starts at this many typed characters (the index matches 3+ letters at a time).
pub const MIN_MESSAGE_QUERY: usize = 3;
/// Typing pauses this long before the messages are searched (`PAUSE_MS`).
pub const PAUSE: Duration = Duration::from_millis(150);
/// Message hits shown per source.
pub const HITS: usize = 8;
/// Gateway search answers carry this bit in their number, so the palette's own answers are told apart.
pub const SEQ_BIT: u64 = 1 << 62;

/// A row of "In messages".
#[derive(Debug, Clone, PartialEq)]
pub struct MessageHit {
    pub id: String,
    pub chat: bool,
    pub title: String,
    /// The line around the match, the match between `\u{2}` and `\u{3}`.
    pub snippet: String,
    /// The Code session's event that matched: the session opens at it. None for a chat.
    pub seq: Option<i64>,
}

/// What the filter row under the cursor opens.
#[derive(Debug, Clone, PartialEq)]
pub enum Open {
    Chat(String),
    Code(String),
    /// A Code session at one of its events: a message hit.
    CodeAt(String, i64),
}

impl MessageHit {
    /// What the hit opens: its chat, or its Code session at the message.
    pub fn open(&self) -> Open {
        match self.seq {
            _ if self.chat => Open::Chat(self.id.clone()),
            Some(seq) => Open::CodeAt(self.id.clone(), seq),
            None => Open::Code(self.id.clone()),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Sidebar,
    Projects,
}

#[derive(Default)]
pub struct SidebarFilter {
    pub open: bool,
    pub scope: Scope,
    pub scroll: ScrollHandle,
    pub saved_scroll: Option<Point<Pixels>>,
    pub project_trigger: Option<FocusHandle>,
    pub input: Option<Entity<InputState>>,
    pub query: String,
    /// The row Down/Up reached, by [`Open`] target and whether it is a message hit.
    pub cursor: Option<(Open, bool)>,
    pub hits: Vec<MessageHit>,
    pub seq: u64,
    pub pause: Option<Task<()>>,
    pub _subscription: Option<Subscription>,
    /// The Code sessions picked for a bulk action (the app's `sidebar_select.rs`).
    pub picked: crate::picked::Picked,
}

impl SidebarFilter {
    /// The words typed, which every row has to match: none shows everything.
    pub fn active(&self) -> bool {
        self.open && !self.query.trim().is_empty()
    }
}

/// The words of a query, folded for comparing.
fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether every word of `query` is inside one of `fields`, in any case ("nexus fix" finds the fix sessions of the
/// nexus project). Nothing typed matches all.
pub fn matches(query: &str, fields: &[&str]) -> bool {
    let fields: Vec<String> = fields.iter().map(|field| field.to_lowercase()).collect();
    words(query)
        .iter()
        .all(|word| fields.iter().any(|field| field.contains(word.as_str())))
}

/// What the field's X (and Esc) does: with words typed it empties the field, with none it closes it.
pub fn dismiss_clears(query: &str) -> bool {
    !query.is_empty()
}

/// Message search runs from this many characters typed.
pub fn searches_messages(query: &str) -> bool {
    query.trim().chars().count() >= MIN_MESSAGE_QUERY
}

/// A snippet as plain and matched runs: the core puts each match between `\u{2}` and `\u{3}`.
pub fn snippet_parts(snippet: &str) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    let (mut hit, mut text) = (false, String::new());
    for ch in snippet.chars() {
        match ch {
            '\u{2}' | '\u{3}' => {
                if !text.is_empty() {
                    parts.push((std::mem::take(&mut text), hit));
                }
                hit = ch == '\u{2}';
            }
            '\n' | '\r' | '\t' => text.push(' '),
            _ => text.push(ch),
        }
    }
    if !text.is_empty() {
        parts.push((text, hit));
    }
    parts
}

/// A Code session's filter fields: its title, its project's name and branch, its own branch.
pub fn session_matches(query: &str, session: &CodeSession, project: &CodeProject) -> bool {
    matches(
        query,
        &[
            &session.title,
            &project.name,
            project.branch.as_deref().unwrap_or(""),
            session.branch.as_deref().unwrap_or(""),
        ],
    )
}

/// The sidebar rows the filter keeps, in the order they are drawn.
pub struct Kept<'a> {
    pub chats: Vec<&'a SessionSummary>,
    /// Matching sessions in the empty workspace (a session with no project): Recent lists them with the chats.
    pub loose: Vec<&'a CodeSession>,
    pub projects: Vec<(&'a CodeProject, Vec<&'a CodeSession>)>,
}

impl Sidebar {
    /// Opens the field with focus in it, in `scope` (its text selected when it was open already).
    pub fn open_filter_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filter.open {
            self.filter.saved_scroll = Some(self.filter.scroll.offset());
        }
        if self.filter.scope != scope {
            self.filter.query.clear();
            self.filter.hits.clear();
            self.filter.cursor = None;
            self.filter.pause = None;
            self.filter.seq += 1;
            if let Some(input) = self.filter.input.clone() {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        self.filter.scope = scope;
        if scope == Scope::Projects && self.filter.project_trigger.is_none() {
            self.filter.project_trigger = Some(cx.focus_handle());
        }
        let input = match self.filter.input.clone() {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Find a session")));
                self.filter._subscription =
                    Some(
                        cx.subscribe_in(&input, window, |this, state, event: &InputEvent, _, cx| {
                            if let InputEvent::Change = event {
                                let query = state.read(cx).value().to_string();
                                if query != this.filter.query {
                                    this.typed(query, cx);
                                }
                            }
                        }),
                    );
                self.filter.input = Some(input.clone());
                input
            }
        };
        self.filter.open = true;
        input.update(cx, |state, cx| {
            state.set_placeholder(
                if scope == Scope::Projects {
                    tr("Search projects…")
                } else {
                    tr("Find a session")
                },
                window,
                cx,
            );
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// Clears the words and closes the field, with the scroll where it was. Whether focus went back to the project
    /// head's trigger: otherwise it is the window's to give to the composer.
    pub fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.filter.open = false;
        self.filter.query.clear();
        self.filter.hits.clear();
        self.filter.cursor = None;
        self.filter.pause = None;
        self.filter.seq += 1;
        if let Some(input) = self.filter.input.clone() {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(offset) = self.filter.saved_scroll.take() {
            self.filter.scroll.set_offset(offset);
        }
        let to_trigger = self.filter.scope == Scope::Projects;
        if to_trigger && let Some(focus) = &self.filter.project_trigger {
            focus.focus(window, cx);
        }
        cx.notify();
        to_trigger
    }

    /// Empties the field, keeping focus in it.
    pub fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.filter.input.clone() {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        self.typed(String::new(), cx);
    }

    /// The words changed: rows narrow at once, and the window searches the messages (`SidebarEvent::FilterTyped`).
    pub fn typed(&mut self, query: String, cx: &mut Context<Self>) {
        self.filter.query = query;
        self.filter.cursor = None;
        self.filter.seq += 1;
        cx.emit(SidebarEvent::FilterTyped);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{dismiss_clears, matches, searches_messages, snippet_parts};

    #[test]
    fn the_x_clears_with_words_and_closes_without() {
        assert!(dismiss_clears("deploy"));
        assert!(dismiss_clears(" "));
        assert!(!dismiss_clears(""));
    }

    #[test]
    fn every_word_has_to_match_somewhere_in_any_case() {
        assert!(matches("", &["anything"]));
        assert!(matches("FIX", &["Fix the login"]));
        assert!(matches("nexus fix", &["Fix the login", "nexus"]));
        assert!(!matches("nexus deploy", &["Fix the login", "nexus"]));
        assert!(matches("  fix   login ", &["Fix the login"]));
    }

    #[test]
    fn messages_are_searched_from_three_characters() {
        assert!(!searches_messages("fi"));
        assert!(!searches_messages("  fi  "));
        assert!(searches_messages(" fix"));
    }

    #[test]
    fn a_snippet_splits_into_plain_and_matched_runs() {
        let parts = snippet_parts("fix the \u{2}login\u{3} bug\nnow");
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], ("fix the ".to_string(), false));
        assert_eq!(parts[1], ("login".to_string(), true));
        assert_eq!(parts[2], (" bug now".to_string(), false));
        assert!(snippet_parts("").is_empty());
    }
}

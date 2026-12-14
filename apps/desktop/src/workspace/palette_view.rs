//! The search palette as its own view (`search.rs` has what its rows are and what choosing one does).
//!
//! It owns what changes with every key: the query, the rows' cursor, the scroll, Gateway's results and the rows built
//! from them. Typing or moving the cursor notifies this entity, not the Workspace, so the window's other panes keep
//! their cached frames. The Workspace gives it a snapshot of what it searches when it opens (`PaletteSource`: sessions,
//! pages, actions, settings), and hears back as typed events (`PaletteEvent`): open a row, dismiss, ask Gateway, load
//! the organizations. Gateway's answers and the organizations come back through `searched` and `set_orgs`.

use crate::workspace::glass::FloatingGround;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::org_menu::OrgMenu;
use super::search::{
    DEBOUNCE, Entry, Go, PER_GROUP, Row, Target, app_keys, assistant_setting_rows, entries, hint, hit_row, key_text,
    keycaps, opens_web, score, scored, settings_rows, shortcut_rows,
};
use super::settings_registry::Visibility;
use super::side_pane::Command;
use crate::gateway::SearchHit;
use crate::motion;

const WIDTH: f32 = 640.;
const TOP: f32 = 96.;

/// The number of the latest search of any palette. One counter for all of them, so Gateway's late answer for a palette
/// that closed is never taken by the next one that opens.
static SEARCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// What the palette searches, as the Workspace had it when the palette opened. Nothing here changes while it is open:
/// the palette is a dialog, and a list that moved under the cursor would be worse than one a few seconds old.
#[derive(Default)]
pub(super) struct PaletteSource {
    /// Chats and Code sessions together, newest first, by their last change (ms).
    pub(super) sessions: Vec<(i64, Row)>,
    /// What the open session's menu offers.
    pub(super) session_rows: Vec<Row>,
    /// The Code actions: Stop, Snooze, Pin project and the slash commands' controls.
    pub(super) code_rows: Vec<Row>,
    /// Gateway mode's New project row; none in Local mode.
    pub(super) new_project_rows: Vec<Row>,
    /// "Run <name>" for the open session's project commands.
    pub(super) command_rows: Vec<Row>,
    /// A New session row for each project.
    pub(super) new_in: Vec<Row>,
    /// The places this account may open.
    pub(super) pages: Vec<Entry>,
    /// Unread notifications.
    pub(super) inbox: usize,
    /// Whether the Assistant is here: Delegate and its settings.
    pub(super) assistant: bool,
    /// Whether "Show when I'm online" may be offered.
    pub(super) online_preference: bool,
    /// Which settings rows show.
    pub(super) visibility: Visibility,
    /// Whether Gateway can be asked (an account is signed in).
    pub(super) searchable: bool,
}

/// What the palette asks of its window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum PaletteEvent {
    /// A row was chosen: close the palette and do what it says.
    Open(Target),
    /// A click outside the dialog. (Esc is the window's: `palette_key`.)
    Dismiss,
    /// Ask Gateway to search for `query`, as number `seq`; the answer goes to `searched`.
    Search { seq: u64, query: String },
    /// The `@` scope opened: read the organizations; the answer goes to `set_orgs`.
    NeedOrgs,
}

impl EventEmitter<PaletteEvent> for SearchPalette {}

/// The search palette: its field, query, rows and Gateway's results.
pub(super) struct SearchPalette {
    input: Entity<InputState>,
    source: PaletteSource,
    query: String,
    cursor: usize,
    scroll: ScrollHandle,
    hits: Vec<SearchHit>,
    /// The latest query's number; Gateway's results for older ones are dropped.
    seq: u64,
    searching: bool,
    failed: bool,
    /// The organizations the `@` scope lists once they are read, and none outside that scope.
    orgs: Option<OrgMenu>,
    /// The rows for the query as typed, built when it or the results change and read by every draw.
    rows: Vec<Row>,
    _debounce: Option<Task<()>>,
    _typing: Subscription,
}

impl SearchPalette {
    /// Opens empty, the field focused.
    pub(super) fn new(source: PaletteSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search or jump to…"));
        let typing = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                let query = state.read(cx).value().to_string();
                if query != this.query {
                    this.typed(query, cx);
                }
            }
        });
        let mut palette = Self {
            input,
            source,
            query: String::new(),
            cursor: 0,
            scroll: ScrollHandle::new(),
            hits: Vec::new(),
            seq: 0,
            searching: false,
            failed: false,
            orgs: None,
            rows: Vec::new(),
            _debounce: None,
            _typing: typing,
        };
        palette.rows = palette.compute_rows();
        palette.input.update(cx, |state, cx| {
            state.focus(window, cx);
        });
        palette
    }

    /// Types `query` into the field, as a link or find's "search all sessions" does.
    pub(super) fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.set_value(query, window, cx));
        self.typed(query.to_string(), cx);
    }

    /// The typed text the Assistant would take: none in a scope (`>`, `/`, `?`, `@`), or without the Assistant here.
    pub(super) fn hand_off_text(&self) -> Option<String> {
        let text = self.query.trim();
        (self.source.assistant && !text.is_empty() && !text.starts_with(['>', '/', '?', '@'])).then(|| text.to_string())
    }

    #[cfg(test)]
    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Whether a search is out, and so whether the spinner turns.
    #[cfg(test)]
    pub(super) fn searching(&self) -> bool {
        self.searching
    }

    /// The query changed: match here at once, ask Gateway once typing pauses.
    pub(super) fn typed(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.cursor = 0;
        self.seq = SEARCH_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let seq = self.seq;
        let query = self.query.trim().to_string();
        // The organizations are read when their scope opens, and dropped when it closes.
        if query.starts_with('@') && self.source.searchable {
            if self.orgs.is_none() {
                self.orgs = Some(OrgMenu::Loading);
                cx.emit(PaletteEvent::NeedOrgs);
            }
        } else {
            self.orgs = None;
        }
        if !self.source.searchable || query.is_empty() || query.starts_with(['>', '/', '?', '@']) {
            self.hits.clear();
            self.searching = false;
            self._debounce = None;
        } else {
            self.searching = true;
            self._debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let _ = this.update(cx, |this, cx| {
                    if this.seq == seq {
                        cx.emit(PaletteEvent::Search { seq, query });
                    }
                });
            }));
        }
        self.refresh(cx);
    }

    /// Gateway's answer to the search numbered `seq`; an older one's is dropped.
    pub(super) fn searched(&mut self, seq: u64, results: Result<Vec<SearchHit>, String>, cx: &mut Context<Self>) {
        if seq != self.seq {
            return;
        }
        self.searching = false;
        match results {
            Ok(hits) => {
                self.hits = hits;
                self.failed = false;
            }
            Err(_) => {
                self.hits.clear();
                self.failed = true;
            }
        }
        self.refresh(cx);
    }

    /// The organizations the `@` scope asked for; dropped when the scope has closed.
    pub(super) fn set_orgs(&mut self, orgs: OrgMenu, cx: &mut Context<Self>) {
        if self.orgs.is_some() {
            self.orgs = Some(orgs);
            self.refresh(cx);
        }
    }

    /// The organization changed under the palette: a search still on its way answers for the old one.
    pub(super) fn org_changed(&mut self, cx: &mut Context<Self>) {
        self.seq = SEARCH_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        self.hits.clear();
        self.searching = false;
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rows = self.compute_rows();
        cx.notify();
    }

    /// Stay open and move to a scope: `?` (shortcuts) or `@` (organizations).
    fn scope(&mut self, sign: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.set_value(sign, window, cx));
        self.typed(sign.to_string(), cx);
    }

    /// Choose a row. The sheets stay in the palette; everything else is the window's.
    fn choose(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match &target {
            Target::Entry(entry) if entry.go == Go::Shortcuts => self.scope("?", window, cx),
            Target::Entry(entry) if entry.go == Go::Orgs => self.scope("@", window, cx),
            Target::Info => {}
            _ => cx.emit(PaletteEvent::Open(target)),
        }
    }

    /// Up, Down, Tab and Enter while the palette is open; whether the key was the palette's.
    pub(super) fn key(&mut self, key: &str, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let count = self.rows.len();
        match key {
            "up" if count > 0 => self.cursor = (self.cursor + count - 1) % count,
            "down" if count > 0 => self.cursor = (self.cursor + 1) % count,
            "tab" if count > 0 => {
                // The first row of the next (or previous) group.
                let rows = &self.rows;
                let starts: Vec<usize> = (0..count)
                    .filter(|&ix| ix == 0 || rows[ix].group != rows[ix - 1].group)
                    .collect();
                let at = starts.iter().rposition(|&start| start <= self.cursor).unwrap_or(0);
                let next = if shift {
                    (at + starts.len() - 1) % starts.len()
                } else {
                    (at + 1) % starts.len()
                };
                self.cursor = starts[next];
            }
            "enter" => {
                if let Some(row) = self.rows.get(self.cursor) {
                    let target = row.target.clone();
                    self.choose(target, window, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The organizations the switcher lists (`org_menu.rs`), once they are loaded.
    fn org_rows(&self) -> Vec<Row> {
        let Some(OrgMenu::Ready(orgs)) = &self.orgs else {
            return Vec::new();
        };
        orgs.iter()
            .map(|org| Row {
                group: "Organizations".into(),
                icon: if org.personal { Lucide::User } else { Lucide::Users },
                title: org.name.clone().into(),
                sub: Some(match (org.personal, org.current) {
                    (_, true) => "Current".into(),
                    (true, false) => "Personal".into(),
                    _ => "Switch to this organization".into(),
                }),
                keys: None,
                target: Target::Org(org.clone()),
            })
            .collect()
    }

    fn hand_off_row(&self) -> Option<Row> {
        let text = self.hand_off_text()?;
        Some(Row {
            group: "Nexus".into(),
            icon: Lucide::ArrowUpRight,
            title: format!("Delegate “{text}”").into(),
            sub: None,
            keys: Some(super::sidebar::ASSISTANT_HINT.into()),
            target: Target::HandOff(text),
        })
    }

    /// The palette's rows, group by group, for the query as typed.
    fn compute_rows(&self) -> Vec<Row> {
        let raw = self.query.trim().to_lowercase();
        // `>` keeps to actions, `/` to pages.
        let (scope, query) = match raw.chars().next() {
            Some('>') => (Some('>'), raw[1..].trim().to_string()),
            Some('/') => (Some('/'), raw[1..].trim().to_string()),
            Some('?') => (Some('?'), raw[1..].trim().to_string()),
            Some('@') => (Some('@'), raw[1..].trim().to_string()),
            _ => (None, raw.clone()),
        };
        // The sheets: every shortcut, or every organization, filtered by what follows the sign.
        if matches!(scope, Some('?' | '@')) {
            let rows = if scope == Some('?') {
                shortcut_rows()
            } else {
                self.org_rows()
            };
            return rows
                .into_iter()
                .filter(|row| query.is_empty() || score(&row.title, &query).is_some())
                .collect();
        }
        let entry_row = |group: &str, entry: &Entry, keys: Option<String>| Row {
            group: group.to_string().into(),
            icon: entry.icon,
            title: entry.title.into(),
            sub: entry.sub.map(Into::into),
            keys: keys.map(Into::into),
            target: Target::Entry(*entry),
        };
        let toggle_keys = if cfg!(target_os = "macos") { "⌘ B" } else { "Ctrl B" };
        let new_keys = crate::key_bindings::keystroke("new-session")
            .map(|keys| crate::shortcut_label::keys(&keys).join(" "))
            .unwrap_or_default();
        let keys_of = |entry: &Entry| match entry.go {
            Go::NewChat if entry.title == "New session" && !new_keys.is_empty() => Some(new_keys.clone()),
            Go::ToggleSidebar => Some(toggle_keys.to_string()),
            // The catalog names the shortcut; the keys are the person's (`key_bindings`).
            Go::App(id) => app_keys(id),
            // With the bottom panel on, ⇧⌃` maximizes it instead.
            Go::Workbench(Command::NewTerminal) if !crate::services::config::bottom_panel_enabled() => {
                Some("Ctrl Shift `".to_string())
            }
            Go::Workbench(Command::Maximize) => Some("Ctrl Shift Enter".to_string()),
            _ => None,
        };
        let workbench = entries("Workbench");
        let actions = entries("Actions");

        let sessions = if scope.is_none() {
            self.source.sessions.clone()
        } else {
            Vec::new()
        };
        let session_rows = self.source.session_rows.clone();
        let code_rows = self.source.code_rows.clone();
        let new_project_rows = self.source.new_project_rows.clone();
        let command_rows = self.source.command_rows.clone();
        let new_in = self.source.new_in.clone();
        let pages = self.source.pages.as_slice();
        let mut rows = Vec::new();
        if query.is_empty() {
            if scope != Some('/') {
                let take = if scope == Some('>') { session_rows.len() } else { 3 };
                rows.extend(session_rows.iter().take(take).cloned());
            }
            if scope == Some('/') {
                rows.extend(pages.iter().map(|entry| entry_row("Go to", entry, None)));
            } else if scope.is_none() {
                for go in ["notifications", "library", "docs"] {
                    if let Some(entry) = pages.iter().find(|entry| entry.go == Go::Page(go)) {
                        let mut row = entry_row("Go to", entry, None);
                        if go == "notifications" && self.source.inbox > 0 {
                            row.sub = Some(format!("{} unread", self.source.inbox).into());
                        }
                        rows.push(row);
                    }
                }
            }
            if scope.is_none() {
                rows.extend(sessions.into_iter().take(2).map(|(_, mut row)| {
                    row.group = "Recent".into();
                    row
                }));
            }
            if scope != Some('/') {
                // New session and Toggle sidebar; the rest (Workbench, Keyboard shortcuts...) are found by typing.
                let take = if scope == Some('>') { actions.len() } else { 2 };
                rows.extend(
                    actions
                        .iter()
                        .take(take)
                        .map(|entry| entry_row("Actions", entry, keys_of(entry))),
                );
                if scope == Some('>') {
                    rows.extend(
                        workbench
                            .iter()
                            .map(|entry| entry_row("Workbench", entry, keys_of(entry))),
                    );
                    rows.extend(command_rows);
                    rows.extend(code_rows);
                }
            }
            return rows;
        }

        // Each group sorted by its own scores; groups ordered by their best one.
        let mut groups: Vec<(f32, Vec<Row>)> = Vec::new();
        let ranked = |entries: &[Entry], group: &str| -> (f32, Vec<Row>) {
            let mut found: Vec<(f32, Row)> = entries
                .iter()
                .filter_map(|entry| {
                    let best = score(entry.title, &query)
                        .into_iter()
                        .chain(score(entry.keywords, &query).map(|value| value * 0.7))
                        .fold(None, |best: Option<f32>, value| {
                            Some(best.map_or(value, |best| best.max(value)))
                        })?;
                    Some((best, entry_row(group, entry, keys_of(entry))))
                })
                .collect();
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            (
                found.first().map_or(0., |(best, _)| *best),
                found.into_iter().take(PER_GROUP).map(|(_, row)| row).collect(),
            )
        };
        if scope != Some('>') {
            groups.push(ranked(pages, "Go to"));
            // The Nexus app ranks its settings rows from 0.8 down: under an exact page or action, above the guesses.
            let settings: Vec<Row> = settings_rows(&query, &self.source.visibility)
                .into_iter()
                .filter(|row| row.title.as_ref() != "Show when I'm online" || self.source.online_preference)
                .collect();
            // The Assistant's settings come first in the group when they match (A24·e: "Nexus › Approvals").
            let (best, assistant) = if self.source.assistant {
                assistant_setting_rows(&query)
            } else {
                (0., Vec::new())
            };
            groups.push((best.max(0.8), assistant.into_iter().chain(settings).collect()));
        }
        if scope != Some('/') {
            let mut found: Vec<(f32, Row)> = session_rows
                .into_iter()
                .filter_map(|row| score(&row.title, &query).map(|value| (value, row)))
                .collect();
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            groups.push((
                found.first().map_or(0., |(best, _)| *best),
                found.into_iter().map(|(_, row)| row).collect(),
            ));
            groups.push(ranked(&actions, "Actions"));
            groups.push(ranked(&workbench, "Workbench"));
            groups.push(scored(command_rows, &query));
            groups.push(scored(code_rows, &query));
            groups.push(scored(new_project_rows, &query));
        }
        if scope.is_none() {
            groups.push(scored(new_in, &query));
        }
        if scope.is_none() {
            let mut found: Vec<(f32, Row)> = sessions
                .into_iter()
                .filter_map(|(_, row)| score(&row.title, &query).map(|value| (value, row)))
                .collect();
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            let local: Vec<SharedString> = found.iter().map(|(_, row)| row.title.clone()).collect();
            let best = found.first().map_or(0., |(best, _)| *best);
            let mut rows: Vec<Row> = found.into_iter().take(PER_GROUP).map(|(_, row)| row).collect();
            // Gateway's results: its sessions join the local ones; the rest keep their own groups, in its order.
            let mut others: Vec<(SharedString, Vec<Row>)> = Vec::new();
            for hit in &self.hits {
                let row = hit_row(hit);
                if hit.entity == "session" {
                    if rows.len() < PER_GROUP && !local.contains(&row.title) {
                        rows.push(row);
                    }
                } else if let Some((_, group)) = others.iter_mut().find(|(label, _)| *label == row.group) {
                    if group.len() < PER_GROUP {
                        group.push(row);
                    }
                } else {
                    others.push((row.group.clone(), vec![row]));
                }
            }
            groups.push((if rows.is_empty() { 0. } else { best.max(0.6) }, rows));
            groups.extend(others.into_iter().map(|(_, rows)| (0.55, rows)));
        }
        groups.retain(|(_, rows)| !rows.is_empty());
        groups.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Delegate comes first, whatever else matches: Enter or Cmd+J sends the text to Nexus.
        let mut rows: Vec<Row> = self.hand_off_row().into_iter().collect();
        rows.extend(groups.into_iter().flat_map(|(_, rows)| rows));
        rows
    }
}

impl Render for SearchPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The workspace sets the window's colours before its children draw (`pages::Theme`).
        let palette = crate::pages::palette(cx);
        let rows = &self.rows;
        let query = self.query.trim().to_string();
        let scope = query.chars().next().filter(|c| matches!(c, '?' | '@'));
        let mut list = v_flex().px(px(8.)).pb(px(8.));
        let mut row_elements = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            if ix == 0 || rows[ix - 1].group != row.group {
                row_elements.push(
                    div()
                        .pt(px(12.))
                        .px(px(10.))
                        .pb(px(4.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(palette.faint)
                        .child(row.group.clone())
                        .into_any_element(),
                );
            }
            // A shortcut row only tells; it is never "the one Enter opens".
            let selected = ix == self.cursor && !matches!(row.target, Target::Info);
            let target = row.target.clone();
            let web = matches!(&row.target, Target::Entry(entry) if opens_web(entry.go));
            let hand_off = matches!(row.target, Target::HandOff(_));
            row_elements.push(
                h_flex()
                    .id(("palette-row", ix))
                    .min_h(px(36.))
                    .px(px(10.))
                    .py(px(6.))
                    .gap(px(12.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .when(!matches!(row.target, Target::Info), |item| item.cursor_pointer())
                    .when(selected, |item| item.bg(palette.menu_hover))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.cursor != ix {
                            this.cursor = ix;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(target.clone(), window, cx)))
                    .child(if hand_off {
                        // Delegate is Nexus's: its mark, as the sidebar's Assistant row.
                        svg()
                            .path(crate::assets::APP_MARK)
                            .size(px(16.))
                            .flex_none()
                            .text_color(if selected { palette.foreground } else { palette.icon })
                            .into_any_element()
                    } else {
                        Icon::new(row.icon)
                            .size(px(16.))
                            .text_color(if selected { palette.foreground } else { palette.icon })
                            .into_any_element()
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .items_baseline()
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(relative(0.7))
                                    .truncate()
                                    .child(row.title.clone()),
                            )
                            .when_some(row.sub.clone(), |text, sub| {
                                text.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(palette.faint)
                                        .child(sub),
                                )
                            }),
                    )
                    // Keys and ages as plain faint text; rows that open the browser end with ↗. Delegate
                    // shows its keys as caps, as its board does (A21·e).
                    .when_some(row.keys.clone(), |item, keys| {
                        if hand_off {
                            item.child(keycaps(&keys, selected, palette))
                        } else {
                            item.child(key_text(keys, palette))
                        }
                    })
                    .when(web, |item| {
                        item.child(Icon::new(Lucide::ArrowUpRight).size(px(14.)).text_color(palette.faint))
                    })
                    .into_any_element(),
            );
        }
        list = list.children(row_elements);
        if rows.is_empty() {
            list = list.child(
                v_flex()
                    .min_h(px(48.))
                    .justify_center()
                    .px(px(12.))
                    .items_center()
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .when(self.searching, |empty| empty.child("Searching…"))
                    .when(
                        scope == Some('@') && matches!(self.orgs.as_ref(), Some(OrgMenu::Loading) | None),
                        |empty| empty.child("Loading your organizations…"),
                    )
                    .when(
                        scope == Some('@') && matches!(self.orgs.as_ref(), Some(OrgMenu::Failed(_))),
                        |empty| empty.child("Couldn't load your organizations."),
                    )
                    .when(
                        !self.searching && scope != Some('@')
                            || scope == Some('@') && matches!(self.orgs.as_ref(), Some(OrgMenu::Ready(_))),
                        |empty| empty.child(format!("Nothing matches \u{201c}{query}\u{201d}.")),
                    ),
            );
        }
        if self.failed {
            list = list.child(
                div()
                    .px(px(10.))
                    .pt(px(8.))
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child("Search is unavailable; showing what's already loaded."),
            );
        }
        let dialog = v_flex()
            .id("palette")
            .occlude()
            .w(px(WIDTH))
            .max_w(relative(0.94))
            .max_h(px(640.))
            .rounded(px(12.))
            .floating_ground(12., palette.menu, true, &palette)
            .border_1()
            .border_color(if palette.dark {
                palette.border
            } else {
                palette.border.opacity(0.8)
            })
            .shadow(palette.pop_shadow(palette.border))
            .overflow_hidden()
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .h(px(52.))
                    .px(px(20.))
                    .gap(px(12.))
                    .child(Icon::new(Lucide::Search).size(px(16.)).text_color(palette.icon))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .child(Input::new(&self.input).appearance(false)),
                    )
                    .when(self.searching, |head| {
                        head.child(
                            Icon::new(Lucide::LoaderCircle)
                                .size(px(16.))
                                .text_color(palette.muted)
                                .with_animation(
                                    "palette-spinner",
                                    Animation::new(Duration::from_millis(800))
                                        .repeat()
                                        .with_max_fps(crate::motion::LOOP_FPS),
                                    |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .id("palette-list")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h(px(0.))
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                // The list runs under the footer; this keeps its last rows from being cut by a hard edge.
                div().flex_none().h(px(16.)).mt(px(-16.)).bg(linear_gradient(
                    180.,
                    linear_color_stop(palette.menu.opacity(0.), 0.),
                    linear_color_stop(palette.menu, 1.),
                )),
            )
            .child(
                // Enter Open, Esc Close, then "? Shortcuts and filters": the sheet lists > / @ and the keys.
                h_flex()
                    .h(px(40.))
                    .flex_none()
                    .px(px(16.))
                    .gap(px(16.))
                    .bg(palette.sidebar)
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .when(scope != Some('?'), |bar| bar.child(hint("Enter", "Open", palette)))
                    .child(hint("Esc", "Close", palette))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("palette-shortcuts")
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|style| style.text_color(palette.foreground))
                            .on_click(cx.listener(|this, _, window, cx| this.scope("?", window, cx)))
                            .child(hint("?", "Shortcuts and filters", palette)),
                    ),
            );
        div()
            .id("palette-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(palette.scrim)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismiss)),
            )
            .child(h_flex().w_full().justify_center().pt(px(TOP)).child(
                // Opens over 160ms from 98% and clear.
                dialog.with_animation(
                    "palette-in",
                    Animation::new(motion::UI).with_easing(motion::ease_out),
                    |dialog, delta| dialog.opacity(delta).mt(px(-6. * (1. - delta))),
                ),
            ))
            .with_animation(
                "palette-scrim-in",
                Animation::new(motion::UI).with_easing(motion::ease_out),
                |overlay, delta| overlay.opacity(delta),
            )
    }
}

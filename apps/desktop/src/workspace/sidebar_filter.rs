//! The sidebar's session filter, as the Nexus app's (`desktop/src/workbench/sidebar.tsx`, `sidebar-logic.ts`'s
//! `matchesQuery`, `message-search.tsx`): `/` (with no text field focused) or Ctrl+Shift+F (Cmd+Shift+F on macOS) opens
//! a field above the lists. Typing narrows chats, Code sessions and projects by title, project or branch as you type,
//! every word having to match. From 3 letters on an "In messages" section adds the sessions whose prompts or answers
//! hold the words: Code sessions from the local store (`wb_search`), chats from Gateway's search (`GET /v1/search`).
//! The Projects magnifier opens a project-only input in that header, without searching chats or messages.
//! Down and Up walk the rows, Enter opens one, Esc empties the field and then closes it.

use crate::workspace::overlay::OverlaySlot;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::sidebar::Sidebar;
use super::sidebar::{ROW, ROW_TEXT};
use super::{Workspace, glyph};
use crate::code::{CodeProject, CodeSession, CodeStore};
use crate::gateway::SearchHit;
use crate::i18n::tr;
use crate::model::SessionSummary;
use crate::palette::Palette;
pub(super) use nexus_desktop_sidebar::filter::{
    HITS, Kept, MessageHit, Open, PAUSE, SEQ_BIT, Scope, SidebarFilter, dismiss_clears, matches, searches_messages,
    session_matches, snippet_parts,
};

/// Whether the sidebar-wide field shows above the lists (Projects search has its own input in that head).
pub(super) fn shows_filter_field(sb: &Sidebar) -> bool {
    sb.filter.open && sb.filter.scope == Scope::Sidebar
}

impl Sidebar {
    /// Opens the field with focus in it, in `scope` (its text selected when it was open already).
    pub(super) fn open_filter_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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
    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.filter.input.clone() {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        self.typed(String::new(), cx);
    }

    /// The words changed: rows narrow at once, and the window searches the messages (`SidebarEvent::FilterTyped`).
    pub(super) fn typed(&mut self, query: String, cx: &mut Context<Self>) {
        self.filter.query = query;
        self.filter.cursor = None;
        self.filter.seq += 1;
        cx.emit(super::sidebar::SidebarEvent::FilterTyped);
        cx.notify();
    }
}

impl Workspace {
    pub(super) fn project_filter_open(&self, sb: &Sidebar) -> bool {
        sb.filter.open && sb.filter.scope == Scope::Projects
    }

    /// The Projects head no longer has a search button (the window head's search finds projects); the tests still drive the scope.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn toggle_project_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_filter_open(self.sidebar.state(cx)) {
            self.close_filter(window, cx);
        } else {
            self.open_filter_scope(Scope::Projects, window, cx);
        }
    }

    pub(super) fn filtering(&self, sb: &Sidebar) -> bool {
        sb.filter.active()
    }

    /// Chats and projects narrowed by the query. A project stays when its own name or branch matches (with all its
    /// sessions that match), or when a session does; one with no sessions stays when its name matches.
    pub(super) fn filter_kept<'a>(&'a self, sb: &'a Sidebar, chats: &'a [SessionSummary]) -> Kept<'a> {
        let query = sb.filter.query.as_str();
        let chats = chats
            .iter()
            .filter(|chat| sb.filter.scope == Scope::Sidebar && matches(query, &[&chat.title]))
            .collect();
        // A session with no project is found as a chat is, by its own words: the workspace's name is not its project.
        let loose = self
            .projects
            .iter()
            .filter(|project| project.empty_workspace && sb.filter.scope == Scope::Sidebar)
            .flat_map(|project| project.sessions.iter())
            .filter(|session| matches(query, &[&session.title, session.branch.as_deref().unwrap_or("")]))
            .collect();
        let projects = self
            .projects
            .iter()
            .filter(|project| !project.empty_workspace)
            .filter_map(|project| {
                let sessions: Vec<&CodeSession> = project
                    .sessions
                    .iter()
                    .filter(|session| session_matches(query, session, project))
                    .collect();
                let own = project.sessions.is_empty()
                    && matches(query, &[&project.name, project.branch.as_deref().unwrap_or("")]);
                (!sessions.is_empty() || own).then_some((project, sessions))
            })
            .collect();
        Kept { chats, loose, projects }
    }

    /// The sessions the filter keeps, without the chats: the empty workspace's (`loose`) and each project's.
    pub(super) fn filter_kept_sessions<'a>(
        &'a self,
        sb: &'a Sidebar,
    ) -> (Vec<&'a CodeSession>, Vec<(&'a CodeProject, Vec<&'a CodeSession>)>) {
        let kept = self.filter_kept(sb, &[]);
        (kept.loose, kept.projects)
    }

    /// Every row in the order drawn: chats, project sessions, then message hits.
    fn filter_targets(&self, sb: &Sidebar, cx: &App) -> Vec<(Open, bool)> {
        let chats = self.chat_sessions.rows(cx);
        let kept = self.filter_kept(sb, &chats);
        let mut targets: Vec<(Open, bool)> = super::sidebar::recent_rows(kept.chats, kept.loose)
            .iter()
            .map(|row| (row.open(), false))
            .collect();
        targets.extend(
            kept.projects
                .iter()
                .flat_map(|(_, sessions)| super::session_tree::tree(sessions))
                .map(|(session, _)| (Open::Code(session.id.clone()), false)),
        );
        targets.extend(self.filter_hits(sb).iter().map(|hit| (hit.open(), true)));
        targets
    }

    /// The message hits to show: the answers of the current words,
    pub(super) fn filter_hits<'a>(&self, sb: &'a Sidebar) -> Vec<&'a MessageHit> {
        if sb.filter.scope == Scope::Projects || !searches_messages(&sb.filter.query) {
            return Vec::new();
        }
        sb.filter.hits.iter().collect()
    }

    pub(super) fn filter_cursor<'a>(&self, sb: &'a Sidebar) -> Option<&'a (Open, bool)> {
        sb.filter.cursor.as_ref()
    }

    /// Opens the field with focus in it (its text selected when it was open already).
    pub(super) fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_filter_scope(Scope::Sidebar, window, cx);
    }

    fn open_filter_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar.open {
            self.toggle_sidebar(cx);
        }
        self.sidebar
            .edit(cx, |sidebar, cx| sidebar.open_filter_scope(scope, window, cx));
    }

    /// Clears search and restores focus to its trigger, or the composer for sidebar-wide search.
    pub(super) fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.sidebar.edit(cx, |sidebar, cx| sidebar.close_filter(window, cx));
        if !focused {
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.edit(cx, |sidebar, cx| sidebar.clear_filter(window, cx));
    }

    /// The words typed changed (`SidebarEvent::FilterTyped`): rows narrow at once, messages are searched once typing
    /// pauses.
    pub(super) fn filter_search(&mut self, cx: &mut Context<Self>) {
        let (seq, typed, scope) = {
            let filter = &self.sidebar.state(cx).filter;
            (filter.seq, filter.query.trim().to_string(), filter.scope)
        };
        if self.account_gateway().is_none() || scope == Scope::Projects || !searches_messages(&typed) {
            self.sidebar.edit(cx, |sidebar, cx| {
                sidebar.filter.hits.clear();
                sidebar.filter.pause = None;
                cx.notify();
            });
            return;
        }
        let reader = self.code.as_ref().map(CodeStore::reader);
        let pause = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            // The full-text search scans the whole history: run it on the background executor.
            let query = typed.clone();
            let code = cx
                .background_executor()
                .spawn(async move { reader.and_then(|reader| reader.search(&query, HITS).ok()) })
                .await
                .unwrap_or_default();
            let searched = this.update(cx, |this, cx| {
                if this.sidebar.state(cx).filter.seq != seq {
                    return;
                }
                // Code sessions are in the local store, chats are Gateway's: they land one after the other.
                let hits: Vec<MessageHit> = code
                    .into_iter()
                    .filter_map(|(id, seq, snippet)| {
                        let title = this.session_by_id(&id)?.title.clone();
                        Some(MessageHit {
                            id,
                            chat: false,
                            title,
                            snippet,
                            seq: Some(seq),
                        })
                    })
                    .collect();
                this.sidebar.edit(cx, |sidebar, cx| {
                    sidebar.filter.hits = hits;
                    cx.notify();
                });
                if let Some(account) = this.account_gateway() {
                    account.search(seq | SEQ_BIT, typed);
                }
            });
            if let Err(error) = searched {
                eprintln!("nexus-desktop-gpui: the sidebar's message search had no window: {error}");
            }
        });
        self.sidebar.edit(cx, |sidebar, _| sidebar.filter.pause = Some(pause));
    }

    /// The words typed, as the field's change event does it, with the search it asks for.
    #[cfg(test)]
    pub(super) fn filter_typed(&mut self, query: String, cx: &mut Context<Self>) {
        self.sidebar.edit(cx, |sidebar, cx| sidebar.typed(query, cx));
        self.filter_search(cx);
    }

    /// Gateway's answer for the filter: its chats join "In messages".
    pub(super) fn filter_searched(
        &mut self,
        seq: u64,
        results: Result<Vec<SearchHit>, String>,
        cx: &mut Context<Self>,
    ) {
        let sidebar = self.sidebar.state(cx);
        if sidebar.filter.scope != Scope::Sidebar || seq & !SEQ_BIT != sidebar.filter.seq {
            return;
        }
        let Ok(hits) = results else {
            return;
        };
        let chats = self.chat_sessions.rows(cx);
        let titled: Vec<String> = self
            .filter_kept(sidebar, &chats)
            .chats
            .iter()
            .map(|chat| chat.id.clone())
            .collect();
        let chats: Vec<MessageHit> = hits
            .into_iter()
            .filter(|hit| hit.entity == "session" && !titled.contains(&hit.id))
            .take(HITS)
            .map(|hit| MessageHit {
                id: hit.id,
                chat: true,
                title: hit.title,
                snippet: hit.subtitle.unwrap_or_default(),
                seq: None,
            })
            .collect();
        self.sidebar.edit(cx, |sidebar, cx| {
            sidebar.filter.hits.retain(|hit| !hit.chat);
            sidebar.filter.hits.extend(chats);
            cx.notify();
        });
    }

    /// Opens what a filter row names; the filter stays, so the next one is a Down away.
    pub(super) fn filter_open_row(&mut self, target: &Open, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Open::Chat(id) => {
                let chat = self.chat_sessions.state(cx).find(id).cloned().or_else(|| {
                    let hit = self
                        .sidebar
                        .state(cx)
                        .filter
                        .hits
                        .iter()
                        .find(|hit| hit.chat && &hit.id == id)?;
                    Some(SessionSummary {
                        id: id.clone(),
                        title: hit.title.clone(),
                        day: None,
                        at_ms: None,
                    })
                });
                if let Some(chat) = chat {
                    self.open(&chat, window, cx);
                }
            }
            Open::Code(id) => self.open_code(id, window, cx),
            Open::CodeAt(id, seq) => self.open_code_at(id, *seq, window, cx),
        }
    }

    /// Esc and the field's X: empty the field, or close it when it is empty already.
    pub(super) fn dismiss_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if dismiss_clears(&self.sidebar.state(cx).filter.query) {
            self.clear_filter(window, cx);
        } else {
            self.close_filter(window, cx);
        }
    }

    /// Keys while the filter is open and focus is in the sidebar's field: Down/Up walk rows, Enter opens, Esc clears
    /// and then closes. Whether the key was the filter's.
    pub(super) fn filter_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" => {
                self.dismiss_filter(window, cx);
                true
            }
            "down" | "up" => {
                let sidebar = self.sidebar.state(cx);
                let targets = self.filter_targets(sidebar, cx);
                if targets.is_empty() {
                    return true;
                }
                let at = sidebar
                    .filter
                    .cursor
                    .as_ref()
                    .and_then(|cursor| targets.iter().position(|target| target == cursor));
                let next = match (key, at) {
                    ("down", None) => 0,
                    ("down", Some(at)) => (at + 1) % targets.len(),
                    (_, None) | (_, Some(0)) => targets.len() - 1,
                    (_, Some(at)) => at - 1,
                };
                let cursor = targets[next].clone();
                self.sidebar.edit(cx, |sidebar, cx| {
                    sidebar.filter.cursor = Some(cursor);
                    cx.notify();
                });
                true
            }
            "enter" => {
                let sidebar = self.sidebar.state(cx);
                let targets = self.filter_targets(sidebar, cx);
                let target = sidebar.filter.cursor.clone().or_else(|| targets.first().cloned());
                if let Some((open, _)) = target {
                    self.filter_open_row(&open, window, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Whether a plain key is for the filter: `/` and Ctrl+Shift+F open it, the rest only while its field has focus.
    pub(super) fn on_filter_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let filter_focused = {
            let filter = &self.sidebar.state(cx).filter;
            filter.open
                && filter
                    .input
                    .as_ref()
                    .is_some_and(|input| input.focus_handle(cx).is_focused(window))
        };
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            // The More menu first, then select mode (its menus, the field's own Esc, then the mode).
            if self.sidebar.edit(cx, |sb, cx| sb.close_more(cx)) || self.picked_escape(filter_focused, cx) {
                return true;
            }
        }
        if !matches!(self.view, super::View::Settings(_)) {
            let modifiers = &keystroke.modifiers;
            let chord = if cfg!(target_os = "macos") {
                modifiers.platform
            } else {
                modifiers.control
            };
            if keystroke.key == "f" && chord && modifiers.shift && !modifiers.alt {
                self.open_filter(window, cx);
                return true;
            }
            let typing = window.context_stack().iter().any(|context| context.contains("Input"));
            // Select mode's Ctrl+A (Cmd+A) picks every row shown; in a text field it stays the field's.
            if keystroke.key == "a"
                && chord
                && !modifiers.shift
                && !modifiers.alt
                && !typing
                && self.selecting(self.sidebar.state(cx))
            {
                self.pick_all_shown(cx);
                return true;
            }
            if keystroke.key == "/" && !modifiers.modified() && !typing && !self.overlay.palette().is_some() {
                self.open_filter(window, cx);
                return true;
            }
        }
        let sidebar = self.sidebar.state(cx);
        let focused = sidebar
            .filter
            .input
            .as_ref()
            .is_some_and(|input| input.focus_handle(cx).is_focused(window));
        sidebar.filter.open
            && focused
            && !keystroke.modifiers.modified()
            && self.filter_key(keystroke.key.as_str(), window, cx)
    }

    /// Marks the row Down/Up reached with the hover tone.
    pub(super) fn filter_cursor_mark(
        &self,
        sb: &Sidebar,
        row: AnyElement,
        target: &Open,
        palette: Palette,
    ) -> AnyElement {
        if self.filter_cursor(sb) == Some(&(target.clone(), false)) {
            div()
                .rounded(px(crate::tokens::radius::CONTROL))
                .bg(palette.hover)
                .child(row)
                .into_any_element()
        } else {
            row
        }
    }

    /// The field: a filter glyph (not the Search row's magnifier: this narrows the list, Search goes everywhere), the
    /// input and an X on a filled 28px bar, with no border. The X does what Esc does, so the mouse can always leave.
    pub(super) fn render_filter_field(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let input = sb.filter.input.as_ref().filter(|_| shows_filter_field(sb))?;
        let tip = if dismiss_clears(&sb.filter.query) {
            tr("Clear search")
        } else {
            tr("Close")
        };
        let dismiss = super::sidebar::small_button("dismiss-session-filter", Lucide::X, palette)
            .focusable()
            .tab_index(0)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.dismiss_filter(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.dismiss_filter(window, cx);
                }
            }));
        Some(
            h_flex()
                .h(px(28.))
                .mx(px(8.))
                .mb(px(4.))
                .pl(px(8.))
                // The 22px X sits 3px from the bar's ends.
                .pr(px(3.))
                .gap(px(6.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .bg(palette.hover)
                .text_xs()
                .child(glyph(Lucide::ListFilter, palette.muted).size(px(13.)))
                .child(div().flex_1().min_w(px(0.)).child(Input::new(input).appearance(false)))
                .child(dismiss)
                .into_any_element(),
        )
    }

    /// The Projects title's slot becomes the input; the outer close button never moves.
    pub(super) fn render_project_filter_input(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(input) = sb.filter.input.as_ref().filter(|_| self.project_filter_open(sb)) else {
            return div().flex_1().min_w(px(0.)).child(tr("Projects")).into_any_element();
        };
        h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(28.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(6.))
            .bg(palette.hover)
            .border_1()
            .border_color(palette.muted)
            .child(glyph(Lucide::Search, palette.muted).size(px(13.)))
            .child(div().flex_1().min_w(px(0.)).child(Input::new(input).appearance(false)))
            .when(!sb.filter.query.is_empty(), |field| {
                field.child(
                    super::sidebar::small_button("clear-project-search", Lucide::X, palette)
                        .focusable()
                        .tab_index(0)
                        .tooltip(|window, cx| Tooltip::new(tr("Clear search")).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.clear_filter(window, cx);
                            }
                        })),
                )
            })
            .into_any_element()
    }

    /// "In messages": the sessions whose messages hold the words, each with a line around the match.
    pub(super) fn render_message_hits(
        &self,
        sb: &Sidebar,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hits = self.filter_hits(sb);
        if hits.is_empty() {
            return None;
        }
        let cursor = self.filter_cursor(sb).cloned();
        let rows: Vec<AnyElement> = hits
            .into_iter()
            .map(|hit| {
                let open = hit.open();
                let under = cursor.as_ref() == Some(&(open.clone(), true));
                let snippet = h_flex()
                    .overflow_hidden()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .children(snippet_parts(&hit.snippet).into_iter().map(|(text, hit)| {
                        div()
                            .when(hit, |part| {
                                part.text_color(palette.foreground).font_weight(FontWeight::MEDIUM)
                            })
                            .child(text)
                    }));
                v_flex()
                    .id(SharedString::from(format!("message-hit-{}", hit.id)))
                    .h(px(ROW + 12.))
                    .px(px(8.))
                    .justify_center()
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .cursor_pointer()
                    .text_color(palette.muted)
                    .when(under, |row| row.bg(palette.hover).text_color(palette.foreground))
                    .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                    .child(div().truncate().text_size(px(ROW_TEXT)).child(hit.title.clone()))
                    .child(snippet)
                    .on_click(cx.listener(move |this, _, window, cx| this.filter_open_row(&open, window, cx)))
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .child(
                    h_flex()
                        .h(px(28.))
                        .mt(px(16.))
                        .pl(px(8.))
                        .text_xs()
                        .text_color(palette.faint)
                        .child(tr("In messages")),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "sidebar_filter_tests.rs"]
mod tests;

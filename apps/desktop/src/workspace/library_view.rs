//! Artifacts, the Library (`ui/src/components/nexus-ui/library/library.tsx`): chats and pages shared with you, by you,
//! and your drafts, in four ownership tabs with a Kind menu, counts, and search over titles and people, on one
//! toolbar row when the column is wide enough; narrower, the tabs take a row of their own, and narrowest they
//! shorten and drop their counts (`page_toolbar`). A row opens in the main view, in place of the list, as the canon's library opens an artifact full
//! window: a page in its frame, a shared chat as Markdown, under the Artifacts header with ‹ Artifacts and Open in
//! session (`page_header.rs`). ‹ Artifacts and ⌘[ come back to the list as it was. Before, the row opened beside the
//! list in the Workbench. Another organization's share opens in the browser, as in the Nexus app. A switch right of
//! the search shows the items as rows or as cards (`library_gallery.rs`); the choice lasts across launches. Not here
//! yet: the preview pane, Show older, arrow keys.

use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Side, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::artifact_switcher::SessionArtifact;
use super::{Place, View, Workspace, artifact_list, glyph};
use crate::library::layout::Layout;
use crate::library::{self, Kind, Lists, Open, Row, Tab};
use crate::palette::Palette;

/// The list's widest, as `.library-main`.
const MAX_WIDTH: f32 = 1080.;
/// The column's padding on each side.
const SIDE: f32 = 48.;

#[path = "library_actions.rs"]
pub(super) mod actions;

#[path = "library_gallery.rs"]
mod gallery;

/// What the Library shows.
pub(super) struct LibraryState {
    pub tab: Tab,
    pub kind: Kind,
    /// Rows or cards, as saved.
    pub layout: Layout,
    /// The lists last read; `None` while the first read runs.
    pub lists: Option<Result<Lists, SharedString>>,
    pub query: String,
    /// Why the last row did not open.
    pub note: Option<SharedString>,
    pub scroll: ScrollHandle,
    pub dialog: Option<Entity<actions::LibraryDialog>>,
    /// The dialog came from the open page's header (`page_menu`, `share_page`), so it shows beside the page on any
    /// screen.
    pub dialog_beside_page: bool,
    /// The dialog came from a page's card in a conversation (`share_card_page`): it shows there, with or without a
    /// page open.
    pub dialog_from_card: bool,
    /// A card's Share waits for the lists to read its page: the page's id.
    pub card_share_pending: Option<String>,
    /// A card's More asked the lists to read again, for a page they did not have: the menu says so until they arrive.
    pub card_menu_reading: bool,
    /// The row open in the main view, in place of the list.
    pub reader: Option<Reader>,
    /// The row read last, which the list marks on the way back so the person sees where they were.
    pub last_read: Option<String>,
    /// The session each page was opened from in this run, by page id, for the reader's Open in session. A page no
    /// session opened here (one shared with you, or made on another computer) has none.
    pub origins: HashMap<String, Place>,
    /// The scopes (`Scope::artifact_key`) whose This session the person cleared: their Artifacts tab shows everything.
    pub session_cleared: HashSet<String>,
    /// The type chip picked under This session, by scope (`Scope::artifact_key`): another session starts on All.
    pub type_chips: HashMap<String, artifact_list::TypeChip>,
    /// The Artifacts tab asked for the lists; the answer clears it, so lists cleared later are read again.
    pub asked: bool,
    /// The search field over the lists.
    pub search: Entity<InputState>,
    /// The library row being opened, until its page or text arrives.
    pub opening: Option<String>,
}

/// A Library row read in the main view.
pub(super) struct Reader {
    pub row: Row,
    /// Why it did not open, in place of the page: Try again opens it again.
    pub failed: Option<SharedString>,
}

impl LibraryState {
    pub fn new(search: Entity<InputState>) -> LibraryState {
        LibraryState {
            search,
            opening: None,
            tab: Tab::All,
            kind: Kind::All,
            layout: Layout::load(),
            lists: None,
            query: String::new(),
            note: None,
            scroll: ScrollHandle::new(),
            dialog: None,
            dialog_beside_page: false,
            dialog_from_card: false,
            card_share_pending: None,
            card_menu_reading: false,
            reader: None,
            last_read: None,
            origins: HashMap::new(),
            session_cleared: HashSet::new(),
            type_chips: HashMap::new(),
            asked: false,
        }
    }
}

impl Workspace {
    pub(super) fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Artifacts again while a row is read: the list, as ‹ Artifacts would.
        self.library_back(window, cx);
        if !matches!(self.view, View::Library) {
            self.visit(Place::Library, cx);
        }
        self.reset_chat(cx);
        self.set_view(View::Library, cx);
        self.open_chat.edit_head(cx, |head| head.set_title("Artifacts".into()));
        // Artifacts opens ready to search.
        self.focus_page(window, cx);
        // The person came to open an artifact. Prepare while they pick one, under a short intent lease.
        crate::web::prepare(super::page_canvas::STARTUP, window, cx);
        self.reload_library(cx);
        cx.notify();
    }

    /// Read the lists again; what was read stays on screen until the answer.
    pub(super) fn reload_library(&mut self, cx: &App) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let org = self.org_scope.account(cx).map(|account| account.org_name.clone());
        account_gateway.load_library(org);
    }

    /// The lists, for the Artifacts tab's Library page: read once, while none are.
    pub(super) fn read_library_once(&mut self, cx: &App) {
        if self.library.lists.is_none() && !self.library.asked && self.account_gateway().is_some() {
            self.library.asked = true;
            self.reload_library(cx);
        }
    }

    /// Whether the Artifacts tab's Library page shows only the session's artifacts: in a session that made any, until
    /// the person clears it there.
    pub(super) fn session_filter_on(&self, cx: &App) -> bool {
        self.side.lists_artifacts() && !self.library.session_cleared.contains(&self.artifact_scope_key(cx))
    }

    /// This session on, or cleared with its ×, for the session on show.
    pub(super) fn set_session_filter(&mut self, on: bool, cx: &mut Context<Self>) {
        let scope = self.artifact_scope_key(cx);
        if on {
            self.library.session_cleared.remove(&scope);
        } else {
            self.library.session_cleared.insert(scope);
        }
        self.library.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// The type chip in force under This session for the session on show: All unless it made both types.
    pub(super) fn type_chip(&self, cx: &App) -> artifact_list::TypeChip {
        let picked = self
            .library
            .type_chips
            .get(&self.artifact_scope_key(cx))
            .copied()
            .unwrap_or_default();
        picked.in_force(self.side.made())
    }

    /// Pick a type chip for the session on show.
    pub(super) fn set_type_chip(&mut self, chip: artifact_list::TypeChip, cx: &mut Context<Self>) {
        self.library.type_chips.insert(self.artifact_scope_key(cx), chip);
        self.library.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn library_loaded(&mut self, lists: Result<Lists, String>) {
        self.library.asked = false;
        match (lists, &self.library.lists) {
            (Ok(lists), _) => self.library.lists = Some(Ok(lists)),
            // A failed refresh keeps the lists already read.
            (Err(_), Some(Ok(_))) => {}
            (Err(error), _) => self.library.lists = Some(Err(error.into())),
        }
        self.library.card_menu_reading = false;
        // The open page's ⋯ follows the lists: it appears for a page they now have, and goes with a deleted one.
        self.refresh_page_item();
    }

    fn open_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        // From the Artifacts tab's Library page (`artifact_list.rs`), it opens there, in the tab, with ‹ back to the page.
        let in_workbench = !matches!(self.view, View::Library);
        if in_workbench && !matches!(row.open, Open::Browser(_)) {
            self.library.last_read = Some(row.key.clone());
        }
        if !in_workbench && !matches!(row.open, Open::Browser(_)) {
            // It opens in the main view, in place of the list: what the Artifacts tab showed stays loaded, hidden,
            // and the Workbench does not open on it too.
            self.keep_shown_page(cx);
            if self.side.showing(super::side_pane::Tool::Artifacts) {
                self.side.open = false;
                self.side.maximized = false;
            }
            self.library.reader = Some(Reader {
                row: row.clone(),
                failed: None,
            });
            self.library.last_read = Some(row.key.clone());
        }
        if matches!(row.open, Open::SharedPage(_) | Open::Page(_)) {
            // The engine starts while Gateway answers with the page's address.
            crate::web::warm();
            // The person opened it: a design starts in full view.
            self.page_open.auto = false;
        }
        match &row.open {
            Open::SharedPage(id) => {
                let path = self.artifact_requested(self.org_path(&row.path, cx));
                account_gateway.frame_artifact(id.clone(), path)
            }
            Open::Page(id) => {
                let path = self.artifact_requested(self.org_path(&row.path, cx));
                account_gateway.frame_page(id.clone(), path)
            }
            Open::Chat(id) => {
                let path = self.artifact_requested(self.org_path(&row.path, cx));
                account_gateway.chat_text(id.clone(), row.title.clone(), path)
            }
            Open::Browser(url) => {
                if let Some(url) = library::reader_url(&self.gateway.site_url(), url) {
                    crate::external_link::open(&url, cx);
                }
            }
        }
        self.library.note = None;
        self.library.opening = (!matches!(row.open, Open::Browser(_))).then(|| row.key.clone());
        cx.notify();
    }

    /// Whether a Library row shows in the main view now, in place of the list.
    pub(super) fn library_reading(&self) -> bool {
        matches!(self.view, View::Library) && self.library.reader.is_some()
    }

    /// Whether `row` is the one read last: the list marks it on the way back.
    pub(super) fn library_last_read(&self, row: &Row) -> bool {
        self.library.last_read.as_deref() == Some(row.key.as_str())
    }

    /// ‹ Artifacts and ⌘[: back to the list, with its tab, kind, search and scroll as they were. The page stays
    /// loaded, hidden, so opening it again is quick.
    pub(super) fn library_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.reader.take().is_none() {
            return;
        }
        self.keep_shown_page(cx);
        self.page = None;
        self.library.opening = None;
        self.focus_page(window, cx);
        cx.notify();
    }

    /// The reader's Try again: open its row again.
    fn library_retry(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.library.reader.as_ref().map(|reader| reader.row.clone()) else {
            return;
        };
        self.open_row(&row, cx);
    }

    /// The row did not open: the reader says so in place of the page. False when no reader waits on it.
    pub(super) fn library_open_failed(&mut self, note: SharedString) -> bool {
        match &mut self.library.reader {
            Some(reader) if matches!(self.view, View::Library) => {
                reader.failed = Some(note);
                true
            }
            _ => false,
        }
    }

    /// The session the open page was opened from in this run, for Open in session.
    pub(super) fn page_origin(&self) -> Option<&Place> {
        // Gateway names the page as it frames it; the reader's row names it at once.
        let read = self.library.reader.as_ref().and_then(|reader| match &reader.row.open {
            Open::Page(id) => Some(id.as_str()),
            _ => None,
        });
        self.library.origins.get(self.page_id().or(read)?)
    }

    /// Remember the session on screen as where page `id` came from: a page a session's card or switcher opened.
    pub(super) fn note_page_origin(&mut self, id: &str) {
        let here = self.journal.current();
        if let Some(place @ (Place::Code(_) | Place::Chat(Some(_)))) = here {
            self.library.origins.insert(id.to_string(), place.clone());
        }
    }

    /// Open in session: the session that opened the page, with the page in its Artifacts tab.
    pub(super) fn open_page_in_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.page_origin().cloned() else {
            return;
        };
        // The page stays open: leaving the Library ends the reader, and the session's Workbench opens on it.
        self.library.reader = None;
        self.side.page_replaced();
        self.carry_artifact();
        self.open_place(place, window, cx);
        cx.notify();
    }

    /// The row read in the main view: the page under its header, or, until it answers, its title over Loading or what
    /// stopped it.
    pub(super) fn render_library_reader(&self, width: f32, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if self.page.is_some()
            && let Some(page) = self.render_page(palette, 44., width, cx)
        {
            return page;
        }
        let Some(reader) = &self.library.reader else {
            return div().into_any_element();
        };
        let narrow = width < super::page_header::SHARE_LABEL_MIN_WIDTH;
        let header = h_flex()
            .h(px(44.))
            .flex_none()
            .pl(px(crate::side::INSET - 8.))
            .pr(px(8.))
            .gap(px(4.))
            .border_b_1()
            .border_color(palette.border)
            .child(self.render_library_back(narrow, cx))
            .child(
                div()
                    .px(px(8.))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .debug_selector(|| "page-title".into())
                    .child(reader.row.title.clone()),
            );
        let body = match &reader.failed {
            None => div()
                .text_size(px(13.))
                .text_color(palette.faint)
                .debug_selector(|| "library-reader-loading".into())
                .child("Loading…")
                .into_any_element(),
            Some(note) => v_flex()
                .items_center()
                .gap(px(8.))
                .debug_selector(|| "library-reader-failed".into())
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child("Couldn't load this page"),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .text_center()
                        .text_size(px(13.))
                        .text_color(palette.faint)
                        .child(note.clone()),
                )
                .child(
                    Button::new("library-reader-retry")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.library_retry(cx))),
                )
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().flex().items_center().justify_center().child(body))
            .into_any_element()
    }

    /// ‹ Artifacts, at the reader header's left; ‹ alone when narrow.
    pub(super) fn render_library_back(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        Button::new("library-back")
            .icon(Lucide::ChevronLeft)
            .ghost()
            .flex_none()
            .when(!narrow, |button| button.label("Artifacts"))
            .accessibility_label("Back to Artifacts")
            .tooltip("Back to Artifacts")
            .debug_selector(|| "library-back".into())
            .on_click(cx.listener(|this, _, window, cx| this.library_back(window, cx)))
            .into_any_element()
    }

    /// `/app/<org><path>`, Nexus UI's address of an organization's page.
    pub(in crate::workspace) fn org_path(&self, path: &str, cx: &App) -> String {
        match self.org_scope.account(cx) {
            Some(account) => format!("/app/{}{path}", account.org),
            None => format!("/app?next={path}"),
        }
    }

    /// The Library page: in the main view, under its title; or, `workbench`, fit to the Artifacts tab with no title,
    /// its toolbar on two rows (the search and the kind, then the tabs) and the session's This session line under them
    /// (`artifact_list.rs`).
    pub(super) fn render_library(
        &self,
        width: f32,
        palette: Palette,
        workbench: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = &self.library;
        let tab = state.tab;
        // Narrower lists drop columns, as `.library-row`'s container queries.
        let columns = if width >= 900. {
            4
        } else if width >= 560. {
            1
        } else {
            0
        };
        let session = workbench && self.session_filter_on(cx);
        // The page's toolbar for its width: one row when everything fits, else stacked, the tabs on a row of their own.
        let shape = if workbench {
            PageToolbar::Stacked
        } else {
            page_toolbar(width)
        };
        let short = shape == PageToolbar::StackedShort;
        let made = self.side.made();
        let chip = self.type_chip(cx);
        let lists = match &state.lists {
            Some(Ok(lists)) => Some(lists),
            _ => None,
        };
        let tabs = h_flex()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(palette.hover)
            .children(Tab::ALL.map(|each| {
                // Under This session, each tab counts the session's lines on it.
                let count = match lists {
                    _ if session => artifact_list::session_count(lists, made, each, state.kind, chip),
                    Some(lists) => lists.count(each, state.kind),
                    None => String::new(),
                };
                // The narrowest page drops the counts, so the short labels fit.
                let count = if short {
                    String::new()
                } else {
                    tab_count(count, workbench)
                };
                h_flex()
                    .id(SharedString::from(format!("library-tab-{}", each.label())))
                    // On a row of their own the tabs share the toolbar's width, each centred in its part.
                    .when(shape != PageToolbar::OneRow, |chip| chip.flex_grow(1.).justify_center())
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(each == tab, |chip| chip.bg(palette.selected).text_color(palette.strong))
                    .when(each != tab, |chip| {
                        chip.text_color(palette.muted)
                            .hover(|style| style.text_color(palette.strong))
                    })
                    .child(if short { each.short_label() } else { each.label() })
                    .when(short, |chip| {
                        chip.tooltip(move |window, cx| Tooltip::new(each.label()).build(window, cx))
                    })
                    .when(!count.is_empty(), |chip| {
                        chip.child(div().text_size(px(11.)).text_color(palette.faint).child(count))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.library.tab = each;
                        this.library.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
            }));
        // Narrow lists keep one toolbar row: the kind button drops its "Kind:" prefix and the search shrinks.
        let compact = workbench || width < COMPACT_TOOLBAR;
        let kinds = self.kind_menu(compact, palette, cx);
        let search = h_flex()
            .flex_1()
            .min_w(px(36.))
            .when(shape == PageToolbar::OneRow, |search| search.max_w(px(220.)))
            .h(px(30.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .bg(palette.hover)
            .child(glyph(Lucide::Search, palette.faint))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .child(Input::new(&self.library.search).appearance(false)),
            );
        // The column inside its side padding, which the gallery's cards share.
        let content = page_content(width);
        let cards = !workbench && state.layout == Layout::Gallery;
        let now = library::chrono_lite::now();
        let body: AnyElement = if session {
            let lines = artifact_list::session_lines(lists, made, tab, state.kind, chip, &state.query);
            if lines.is_empty() && !state.query.trim().is_empty() {
                message(
                    &format!("Nothing matches “{}”", state.query.trim()),
                    "Try another word, or clear the filter.",
                    palette,
                )
                .into_any_element()
            } else if lines.is_empty() {
                message(
                    "Nothing from this session here",
                    "Clear This session to see everything the Library holds.",
                    palette,
                )
                .into_any_element()
            } else {
                v_flex()
                    .child(library_head(tab, columns, palette))
                    .children(lines.into_iter().enumerate().map(|(ix, line)| match line {
                        artifact_list::Line::Row(row) => {
                            self.render_library_row(ix, row, tab, columns, now, palette, cx)
                        }
                        artifact_list::Line::Made(artifact) => self.render_made_row(ix, artifact, columns, palette, cx),
                    }))
                    .into_any_element()
            }
        } else {
            match &state.lists {
                None if cards => gallery::skeleton(content, palette).into_any_element(),
                None => skeleton(palette).into_any_element(),
                Some(Err(error)) => message(
                    "Couldn't load the Library",
                    &format!("{error} Nothing shared was changed. Try again in a moment."),
                    palette,
                )
                .child(
                    h_flex()
                        .id("library-retry")
                        .mt(px(8.))
                        .h(px(28.))
                        .px(px(12.))
                        .rounded_full()
                        .bg(palette.selected)
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.border))
                        .active(|style| style.opacity(0.85))
                        .child("Try again")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.library.lists = None;
                            this.reload_library(cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
                Some(Ok(lists)) => {
                    let unfiltered = lists.rows(tab);
                    let all = library::filter_kind(unfiltered, state.kind);
                    let rows = lists.visible(tab, state.kind, &state.query);
                    if all.is_empty() && state.kind != Kind::All && !unfiltered.is_empty() {
                        message(
                            &format!("No {} yet", state.kind.label().to_lowercase()),
                            state.kind.note(),
                            palette,
                        )
                        .child(
                            div()
                                .id("library-show-everything")
                                .mt(px(8.))
                                .cursor_pointer()
                                .text_size(px(13.))
                                .child("Show everything")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.library.kind = Kind::All;
                                    this.library.scroll.set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                    } else if all.is_empty() {
                        let (title, detail) = match tab {
                            Tab::All => (
                                "Nothing made yet",
                                "Artifacts you and your agents make show here, with the chats shared with you. Ask for a doc, a sheet, a design or a site.",
                            ),
                            Tab::With => (
                                "Nothing shared with you yet",
                                "When someone shares a chat or an Artifact with you, your team or everyone in the organization, it shows here.",
                            ),
                            Tab::By => (
                                "You haven't shared anything yet",
                                "Open a chat and choose Share. What you share shows here, with who can read it.",
                            ),
                            Tab::Pages => (
                                "No drafts yet",
                                "Ask a session to write a doc or build a site, or publish one from the CLI with: nexus pages publish report.html",
                            ),
                        };
                        message(title, detail, palette).into_any_element()
                    } else if rows.is_empty() {
                        message(
                            &format!("Nothing matches “{}”", state.query.trim()),
                            "Try another word, or clear the filter.",
                            palette,
                        )
                        .into_any_element()
                    } else if cards {
                        self.render_cards(rows, content, palette, cx)
                    } else {
                        v_flex()
                            .child(library_head(tab, columns, palette))
                            .children(
                                rows.into_iter()
                                    .enumerate()
                                    .map(|(ix, row)| self.render_library_row(ix, row, tab, columns, now, palette, cx)),
                            )
                            .into_any_element()
                    }
                }
            }
        };
        let toolbar = if workbench {
            // Two rows in the Workbench: the search and the kind, then the tabs across the same width. This session is
            // a line under them, so no chip and × crowd the kind. A session that made pages and media gets type chips on
            // a row of their own under that line, for the same reason.
            v_flex()
                .gap(px(8.))
                .mb(px(12.))
                .child(h_flex().gap(px(8.)).child(search).child(kinds))
                .child(tabs.w_full())
                .when(self.side.lists_artifacts(), |bar| {
                    bar.child(self.session_line(session, palette, cx))
                })
                .when(session && artifact_list::chips_shown(made), |bar| {
                    bar.child(self.type_chips(chip, palette, cx))
                })
        } else if shape == PageToolbar::OneRow {
            // The search and the switch end the toolbar's one row; the search gives up width before anything wraps.
            let find = h_flex()
                .flex_1()
                .min_w(px(0.))
                .justify_end()
                .gap(px(8.))
                .child(search)
                .child(self.layout_switch(palette, cx));
            v_flex()
                .mb(px(16.))
                .child(h_flex().gap(px(8.)).child(tabs.flex_none()).child(kinds).child(find))
        } else {
            // Too narrow for one row: the tabs across the column, then the kind, the search and the switch.
            v_flex().gap(px(8.)).mb(px(16.)).child(tabs.w_full()).child(
                h_flex()
                    .gap(px(8.))
                    .child(kinds)
                    .child(search)
                    .child(self.layout_switch(palette, cx)),
            )
        };
        let column = if workbench {
            v_flex().w_full().px(px(12.)).pt(px(16.)).pb(px(24.))
        } else {
            v_flex()
                .w_full()
                .max_w(px(MAX_WIDTH))
                // Centred in the main area, as every page there.
                .mx_auto()
                .px(px(page_side(width)))
                .pt(px(32.))
                .pb(px(48.))
                .child(
                    v_flex()
                        .gap(px(4.))
                        .mb(px(24.))
                        .child(
                            div()
                                .text_size(px(28.))
                                .line_height(px(34.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.strong)
                                .child("Artifacts"),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(palette.faint)
                                .child("Chats, docs and sites shared with you and by you."),
                        ),
                )
        };
        div().size_full().child(
            div()
                .id("library")
                .debug_selector(move || {
                    if workbench {
                        "library-workbench".into()
                    } else {
                        "library".into()
                    }
                })
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&state.scroll)
                .child(
                    column
                        .child(toolbar)
                        .when_some(state.note.clone(), |column, note| {
                            column.child(
                                div()
                                    .mb(px(8.))
                                    .text_size(px(13.))
                                    .text_color(palette.destructive)
                                    .child(note),
                            )
                        })
                        .child(body),
                ),
        )
    }

    /// A Library row: its kind, title and line, the columns the width leaves, when it changed, and ⋯.
    #[allow(clippy::too_many_arguments)]
    fn render_library_row(
        &self,
        ix: usize,
        row: &Row,
        tab: Tab,
        columns: u8,
        now: library::chrono_lite::Seconds,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let opening = self.library.opening.as_deref() == Some(row.key.as_str()) || self.library_last_read(row);
        let open = row.clone();
        let context_row = row.clone();
        let workspace = cx.entity().downgrade();
        let page = matches!(row.open, Open::SharedPage(_) | Open::Page(_));
        row_shape()
            .id(("library-row", ix))
            .debug_selector(move || format!("library-row-{ix}"))
            .when(page, |line| {
                line.on_hover(|hovered, window, cx| {
                    crate::web::prepare_on_hover_then(super::page_canvas::STARTUP, *hovered, window, cx, || {})
                })
            })
            .min_h(px(52.))
            .text_size(px(13.))
            .tab_index(0)
            .cursor_pointer()
            .when(opening, |line| line.bg(palette.hover))
            .hover(|style| style.bg(palette.hover))
            .focus_visible(|style| style.bg(palette.hover))
            .active(|style| style.bg(palette.selected))
            .when(row.revoked, |line| line.opacity(0.6))
            .child(div().w(px(24.)).flex_none().child(glyph(kind_icon(row), palette.muted)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .min_w(px(0.))
                            .child(div().truncate().text_color(palette.strong).child(row.title.clone()))
                            .when(row.outside, |name| name.child(pill("Outside", palette)))
                            .when(row.revoked, |name| name.child(pill("Revoked", palette))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(kind_line(row)),
                    ),
            )
            .when(columns >= 1, |line| {
                line.child(cell(140., if tab == Tab::By { &row.audience } else { &row.shared_by }))
            })
            .when(columns >= 4, |line| {
                line.child(cell(140., if tab == Tab::By { kind_name(row) } else { &row.audience }))
            })
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .text_right()
                    .text_color(palette.faint)
                    .child(library::short_ago(&row.updated_at, now)),
            )
            .child(self.library_more(row, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !open.revoked {
                    this.open_row(&open, cx);
                }
            }))
            .context_menu(move |menu, _, cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return menu;
                };
                workspace.update(cx, |this, cx| this.library_menu(menu, &context_row, cx))
            })
            .into_any_element()
    }

    /// Under This session, a page the lists do not hold yet, or an image or a video the session saved: it opens in
    /// the Artifacts tab, as its card would (`artifact_list.rs`).
    fn render_made_row(
        &self,
        ix: usize,
        artifact: &SessionArtifact,
        columns: u8,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let read = self.library.last_read.as_deref() == Some(artifact.key());
        let open = artifact.clone();
        let menu_row = artifact.clone();
        let workspace = cx.entity().downgrade();
        let title: SharedString = format!("More actions for {}", artifact.label()).into();
        row_shape()
            .id(("library-made", ix))
            .debug_selector(move || format!("library-made-{ix}"))
            .min_h(px(52.))
            .text_size(px(13.))
            .tab_index(0)
            .cursor_pointer()
            .when(read, |line| line.bg(palette.hover))
            .hover(|style| style.bg(palette.hover))
            .focus_visible(|style| style.bg(palette.hover))
            .active(|style| style.bg(palette.selected))
            .child(
                div()
                    .w(px(24.))
                    .flex_none()
                    .child(glyph(artifact.icon(), palette.muted)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(div().truncate().text_color(palette.strong).child(artifact.label()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child(artifact_list::made_line(artifact)),
                    ),
            )
            .when(columns >= 1, |line| line.child(cell(140., "")))
            .when(columns >= 4, |line| line.child(cell(140., "")))
            .child(div().w(px(64.)).flex_none())
            .child(
                // Its own click stops here: the row under it would open the artifact.
                div()
                    .id(("library-made-actions", ix))
                    .w(px(44.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new(("library-made-more", ix))
                            .icon(Lucide::Ellipsis)
                            .ghost()
                            .w(px(32.))
                            .h(px(32.))
                            .accessibility_label(title.clone())
                            .tooltip(title)
                            .debug_selector(move || format!("library-made-more-{ix}"))
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                                let Some(workspace) = workspace.upgrade() else {
                                    return menu;
                                };
                                artifact_list::row_menu(menu, &menu_row, &workspace, cx)
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.library.last_read = Some(open.key().to_string());
                this.open_session_artifact(&open, window, cx);
            }))
            .into_any_element()
    }

    /// This session, as a line under the toolbar: on, "From this session · Show all"; off, "Only this session" turns it
    /// on again.
    fn session_line(&self, on: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (lead, action) = session_line_text(on);
        h_flex()
            .id("library-session")
            .debug_selector(|| "library-session".into())
            .gap(px(4.))
            .px(px(2.))
            .text_size(px(12.))
            .text_color(palette.faint)
            .when_some(lead, |line, lead| line.child(lead))
            .child(
                div()
                    .id("library-session-toggle")
                    .debug_selector(move || {
                        if on {
                            "library-session-clear".into()
                        } else {
                            "library-session-on".into()
                        }
                    })
                    .cursor_pointer()
                    .text_color(palette.foreground)
                    .hover(|style| style.text_color(palette.strong))
                    .child(action)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_session_filter(!on, cx))),
            )
            .into_any_element()
    }

    /// This session's type chips: All, Pages, Media, with the side pane's chip (`side::chip`).
    fn type_chips(&self, picked: artifact_list::TypeChip, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .debug_selector(|| "library-type-chips".into())
            .gap(px(4.))
            .children(artifact_list::TypeChip::ALL.map(|each| {
                crate::side::chip(
                    SharedString::from(format!("library-type-{}", each.label())),
                    each.label(),
                    each == picked,
                    palette,
                )
                .debug_selector(move || format!("library-type-{}", each.label()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_type_chip(each, cx)))
            }))
            .into_any_element()
    }
}

impl Workspace {
    /// The kind filter: one button that opens a menu of kinds, each with its icon and its count in the current tab.
    fn kind_menu(&self, compact: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let current = self.library.kind;
        let workspace = cx.entity().downgrade();
        let button = Button::new("library-kind")
            .ghost()
            .compact()
            .dropdown_caret(true)
            .h(px(30.))
            .px(px(10.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .bg(palette.hover)
            .text_size(px(13.))
            .text_color(if current == Kind::All {
                palette.muted
            } else {
                palette.strong
            })
            .label(kind_button_label(current, compact))
            .accessibility_label("Filter by kind")
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return menu;
                };
                let this = workspace.read(cx);
                // Each kind's count in the tab on screen, as the tabs count the kind on screen.
                let counts = match &this.library.lists {
                    Some(Ok(lists)) => Kind::ALL.map(|kind| lists.count(this.library.tab, kind)),
                    _ => Kind::ALL.map(|_| String::new()),
                };
                menu = menu.check_side(Side::Right).min_w(px(220.));
                for (kind, count) in Kind::ALL.into_iter().zip(counts) {
                    if kind == Kind::Site {
                        menu = menu.separator();
                    }
                    let label = kind_menu_label(kind);
                    let workspace = workspace.downgrade();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            h_flex().w_full().gap(px(12.)).child(label).child(
                                div()
                                    .ml_auto()
                                    .text_size(px(11.))
                                    .text_color(palette.faint)
                                    .child(count.clone()),
                            )
                        })
                        .icon(Icon::new(kind_glyph(kind)))
                        .checked(kind == current)
                        .on_click(move |_, _, cx| {
                            // The window may have closed while the menu was open; nothing is left to filter then.
                            if let Some(workspace) = workspace.upgrade() {
                                workspace.update(cx, |this, cx| {
                                    this.library.kind = kind;
                                    this.library.scroll.set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                });
                            }
                        }),
                    );
                }
                menu
            });
        h_flex()
            .flex_none()
            .gap(px(2.))
            .child(button)
            .when(current != Kind::All, |group| {
                group.child(
                    Button::new("library-kind-clear")
                        .ghost()
                        .icon(Lucide::X)
                        .w(px(26.))
                        .h(px(26.))
                        .accessibility_label("Show all kinds")
                        .tooltip("Show all kinds")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.library.kind = Kind::All;
                            this.library.scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}

/// Below this width the toolbar's kind button drops its "Kind:" prefix.
const COMPACT_TOOLBAR: f32 = 900.;

/// The kind button's text: "Kind: All", "Kind: Docs"; narrow, "Kind" or "Docs".
fn kind_button_label(kind: Kind, compact: bool) -> String {
    match (kind, compact) {
        (Kind::All, true) => "Kind".into(),
        (kind, true) => kind.label().into(),
        (kind, false) => format!("Kind: {}", kind.label()),
    }
}

/// The column's padding on each side of a narrow page.
const SIDE_NARROW: f32 = 24.;
/// Below this main-area width the page's column takes the narrow padding.
const NARROW_PAGE: f32 = 640.;
/// The column width the page's toolbar needs on one row: the tabs with their counts, the kind, a usable search and
/// the layout switch.
const ONE_ROW_MIN: f32 = 880.;
/// The column width the tabs need with their full labels and counts on a row of their own.
const FULL_TABS_MIN: f32 = 520.;

/// How the page's toolbar lays out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageToolbar {
    /// The tabs, the kind, the search and the switch on one row.
    OneRow,
    /// The tabs across the column, then the kind, the search and the switch.
    Stacked,
    /// Stacked, with short tab labels and no counts.
    StackedShort,
}

/// The column's padding on each side for a main area `width` wide.
fn page_side(width: f32) -> f32 {
    if width < NARROW_PAGE { SIDE_NARROW } else { SIDE }
}

/// The column inside its side padding, which the toolbar and the gallery's cards share.
fn page_content(width: f32) -> f32 {
    (width.min(MAX_WIDTH) - 2. * page_side(width)).max(0.)
}

/// The page's toolbar for a main area `width` wide: it stacks before anything overlaps.
fn page_toolbar(width: f32) -> PageToolbar {
    let content = page_content(width);
    if content >= ONE_ROW_MIN {
        PageToolbar::OneRow
    } else if content >= FULL_TABS_MIN {
        PageToolbar::Stacked
    } else {
        PageToolbar::StackedShort
    }
}

/// A tab's count as shown: the Workbench's narrow tabs drop an empty tab's "0" to keep their labels whole.
fn tab_count(count: String, workbench: bool) -> String {
    if workbench && count == "0" {
        String::new()
    } else {
        count
    }
}

/// The This session line: what leads it, and what its link says. On, "From this session · Show all"; off, the link
/// alone, "Only this session".
fn session_line_text(on: bool) -> (Option<&'static str>, &'static str) {
    if on {
        (Some("From this session ·"), "Show all")
    } else {
        (None, "Only this session")
    }
}

/// A row of the kind menu: "All kinds", then each kind's plural.
fn kind_menu_label(kind: Kind) -> &'static str {
    match kind {
        Kind::All => "All kinds",
        kind => kind.label(),
    }
}

/// A kind's icon, as Nexus UI's `ROW_ICON`; All is the grid of every kind.
pub(super) fn kind_glyph(kind: Kind) -> Lucide {
    match kind {
        Kind::All => Lucide::LayoutGrid,
        Kind::Chat => Lucide::MessageSquare,
        Kind::Doc => Lucide::FileText,
        Kind::Site => Lucide::AppWindow,
        Kind::Sheet => Lucide::Table,
        Kind::Board => Lucide::LayoutDashboard,
    }
}

/// The list's head: the columns the width leaves, as the rows under it.
fn library_head(tab: Tab, columns: u8, palette: Palette) -> Stateful<Div> {
    row_shape()
        .id("library-head")
        .min_h(px(32.))
        .text_size(px(11.))
        .text_color(palette.faint)
        .child(div().w(px(24.)).flex_none())
        .child(div().flex_1().min_w(px(0.)).child("Title"))
        .when(columns >= 1, |head| {
            head.child(cell(140., if tab == Tab::By { "Audience" } else { "Shared by" }))
        })
        .when(columns >= 4, |head| {
            head.child(cell(140., if tab == Tab::By { "Type" } else { "Audience" }))
        })
        .child(div().w(px(64.)).flex_none().text_right().child("Updated"))
        .child(div().w(px(44.)).flex_none().text_right().child("More"))
}

/// A row of the list and its columns' gaps; no line under it, the rows' spacing sets them apart.
fn row_shape() -> Div {
    h_flex().w_full().gap(px(16.)).px(px(12.)).rounded(px(8.))
}

fn kind(row: &Row) -> Kind {
    row.artifact_kind()
}

/// A row's icon, as Nexus UI's `ROW_ICON`.
fn kind_icon(row: &Row) -> Lucide {
    kind_glyph(kind(row))
}

/// The Type column: "Chat", "Doc", "Site".
fn kind_name(row: &Row) -> &'static str {
    match kind(row) {
        Kind::Chat => row.kind,
        kind => kind.name(),
    }
}

/// The line under the title: a chat's version and model; "Doc", or "Site · HTML" (`pageSub`).
fn kind_line(row: &Row) -> String {
    row.sub.clone()
}

fn cell(width: f32, text: &str) -> Div {
    div().w(px(width)).flex_none().truncate().child(text.to_string())
}

fn pill(text: &'static str, palette: Palette) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(6.))
        .bg(palette.hover)
        .text_size(px(11.))
        .text_color(palette.muted)
        .child(text)
}

fn message(title: &str, detail: &str, palette: Palette) -> Div {
    v_flex()
        .items_center()
        .py(px(64.))
        .gap(px(8.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(13.))
                .text_color(palette.faint)
                .child(detail.to_string()),
        )
}

/// Six grey rows the size of the list while the first read runs.
fn skeleton(palette: Palette) -> Div {
    v_flex().children((0..6).map(|ix| {
        h_flex()
            .min_h(px(52.))
            .gap(px(12.))
            .px(px(12.))
            .rounded(px(8.))
            .child(div().size(px(16.)).rounded(px(4.)).bg(palette.hover))
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .h(px(10.))
                            .w(px(180. + (ix % 3) as f32 * 60.))
                            .rounded(px(4.))
                            .bg(palette.hover),
                    )
                    .child(div().h(px(8.)).w(px(110.)).rounded(px(4.)).bg(palette.hover)),
            )
    }))
}

#[cfg(test)]
#[path = "library_reader_tests.rs"]
mod reader_tests;

#[cfg(test)]
mod tests {
    use super::{
        Kind, PageToolbar, kind, kind_button_label, kind_line, kind_menu_label, kind_name, page_content, page_side,
        page_toolbar, session_line_text, tab_count,
    };

    #[test]
    fn the_kind_button_names_the_filter_and_drops_its_prefix_when_narrow() {
        assert_eq!(kind_button_label(Kind::All, false), "Kind: All");
        assert_eq!(kind_button_label(Kind::Doc, false), "Kind: Docs");
        assert_eq!(kind_button_label(Kind::All, true), "Kind");
        assert_eq!(kind_button_label(Kind::Sheet, true), "Sheets");
        assert_eq!(kind_menu_label(Kind::All), "All kinds");
        assert_eq!(kind_menu_label(Kind::Board), "Designs");
    }

    #[test]
    fn the_workbench_tabs_drop_an_empty_count_and_the_page_keeps_it() {
        assert_eq!(tab_count("0".into(), true), "");
        assert_eq!(tab_count("1+".into(), true), "1+");
        assert_eq!(tab_count("0".into(), false), "0");
    }

    #[test]
    fn the_page_toolbar_stacks_before_it_overlaps() {
        // The widest column fits one row.
        assert_eq!(page_toolbar(1400.), PageToolbar::OneRow);
        assert_eq!(page_toolbar(976.), PageToolbar::OneRow);
        // Narrower, the tabs take a row of their own.
        assert_eq!(page_toolbar(975.), PageToolbar::Stacked);
        assert_eq!(page_toolbar(640.), PageToolbar::Stacked);
        // Narrowest, the tabs shorten and drop their counts.
        assert_eq!(page_toolbar(560.), PageToolbar::StackedShort);
        assert_eq!(page_toolbar(0.), PageToolbar::StackedShort);
    }

    #[test]
    fn a_narrow_page_takes_less_side_padding() {
        assert_eq!(page_side(1200.), 48.);
        assert_eq!(page_side(600.), 24.);
        assert_eq!(page_content(600.), 552.);
        assert_eq!(page_content(2000.), 984.);
    }

    #[test]
    fn the_session_line_offers_the_way_back() {
        assert_eq!(session_line_text(true), (Some("From this session ·"), "Show all"));
        assert_eq!(session_line_text(false), (None, "Only this session"));
    }
    use crate::library::{Open, Row};

    fn row(page: bool, format: Option<&str>) -> Row {
        Row {
            key: "k".into(),
            page,
            mine: false,
            owned_page: None,
            source_page: None,
            link: None,
            title: "T".into(),
            sub: if page {
                match format {
                    Some("md") => "Doc".into(),
                    Some("sheet") => "Sheet".into(),
                    Some("board") => "Design".into(),
                    Some("jsx") => "Site · React".into(),
                    _ => "Site · HTML".into(),
                }
            } else {
                String::new()
            },
            format: format.map(str::to_string),
            shared_by: "You".into(),
            author_email: String::new(),
            shares: Vec::new(),
            audience: "–".into(),
            kind: if page { "Page" } else { "Chat" },
            version: "v1".into(),
            updated_at: String::new(),
            outside: false,
            revoked: false,
            path: "/pages/p".into(),
            open: Open::Page("p".into()),
        }
    }

    #[test]
    fn tells_a_doc_from_a_site() {
        let doc = row(true, Some("md"));
        let site = row(true, Some("jsx"));
        let mut chat = row(false, None);
        chat.sub = "v3 · claude-sonnet-5.5".into();
        assert_eq!(kind(&doc), Kind::Doc);
        assert_eq!(kind(&site), Kind::Site);
        assert_eq!(kind(&chat), Kind::Chat);
        assert_eq!(kind_line(&doc), "Doc");
        assert_eq!(kind_line(&site), "Site · React");
        assert_eq!(kind_line(&chat), "v3 · claude-sonnet-5.5");
        assert_eq!(kind_name(&site), "Site");
        assert_eq!(kind_name(&chat), "Chat");
    }
}

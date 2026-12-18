//! The open page's comments list in the Artifacts tab (`page_panel.rs`): "All comments", a popover over the page at its
//! top right, the same size in every Workbench width, as Claude's artifacts list theirs. Its rows are the threads (the
//! open ones, or all of them with the filter's Show resolved); the selected row resolves and holds the thread's menu,
//! and the field at its foot comments on the whole page. It reads Gateway's `GET /v1/pages/{id}/comments` when the page
//! opens and again after each change of ours; Gateway sends no stream. The rules it draws by are in
//! `page_comment_rules.rs`.
//!
//! A new thread may be on a doc's passage or a canvas's pin (`page_comment_anchors.rs`): the page reports them, and
//! the list hands the Workspace the scripts that draw the threads' pins and marks in the page. A thread is read and
//! replied to in the comment card (`page_comment_card.rs`), which reads its threads from here: a click on a row opens
//! it beside the list.
//!
//! A thread talks to Nexus in a side chat of the page's session on this computer, and the answers show in the thread:
//! no chat opens (`page_comments_nexus.rs`).

use std::collections::HashMap;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Side, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::{Value, json};

use super::gateway_access::AccountGateway;
use super::glyph;
use super::page_canvas;
use super::page_comment_anchors::{self as anchors, Anchor};
use super::page_comment_answers::{self as answers, Answer};
use super::page_comment_composer::{ComposerEvent, PageCommentComposer};
use super::page_comment_nexus::NexusThreads;
use super::page_comment_rules::{self as rules, Comments, Draft, Filter, Thread};
use crate::gateway::Verb;
use crate::model::PageBlock;
use crate::pages::ui;
use crate::palette::Palette;
use crate::ui::tooltip::{ButtonTip as _, Tip as _};

#[path = "page_comments_nexus.rs"]
mod nexus;
pub(crate) use nexus::LocalAgent;

/// The list's width, as the comment card's: the most it takes of the pane.
pub(super) const POPOVER_WIDTH: f32 = 300.;
/// Its distance from the header and from the pane's right edge.
pub(super) const POPOVER_INSET: f32 = 8.;

/// What the list has read.
enum Load {
    Loading,
    Ready {
        comments: Comments,
        /// `comments` with Nexus's answers, in threads.
        threads: Vec<Thread>,
    },
    Failed(String),
    /// Comments are not for you on this page (404, or pages turned off): the list and its button hide.
    Hidden,
}

/// What the Workspace hears: the threads, the open count or the button's place changed (and with them the page's pins
/// and marks), the person closed the list, asked to see a thread's passage or pin in the page, opened a thread from a
/// row, or Nexus answered and wrote a version newer than the one shown.
pub(crate) enum RailEvent {
    Changed,
    Close,
    Focus(String),
    /// A row was clicked: its thread's card opens beside the list.
    Open(String),
    /// Nexus's answer wrote this version of the page.
    Wrote(PageBlock),
}

pub(crate) struct PageCommentsRail {
    gateway: AccountGateway,
    page_id: String,
    /// The version shown, for a new thread on the whole page.
    version: Option<u32>,
    load: Load,
    /// How many reads of the comments finished.
    reads: u64,
    filter: Filter,
    /// What a new thread is on: a passage selected in a doc or a pin placed on a canvas; else the whole page.
    anchor: Option<Anchor>,
    /// The thread the page marks and the list raises: the one whose row, pin or passage the person clicked.
    active: Option<String>,
    /// The field at the foot, for a new thread on the whole page.
    composer: Entity<PageCommentComposer>,
    sending: bool,
    /// Each thread's chat with Nexus, and the comments waiting for it.
    nexus: NexusThreads,
    /// Nexus's answers, by the comment each answers.
    answers: HashMap<String, Answer>,
    /// The side chats the threads talk to on this computer, and what runs them (`page_comments_nexus.rs`).
    local: nexus::Local,
    /// Why the last change of ours did not go through.
    error: Option<String>,
    scroll: ScrollHandle,
    _field: Subscription,
}

impl EventEmitter<RailEvent> for PageCommentsRail {}

impl PageCommentsRail {
    /// The list for page `page_id` shown at `version`.
    pub(crate) fn new(
        gateway: AccountGateway,
        page_id: String,
        version: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer =
            cx.new(|cx| PageCommentComposer::new("page-comments", "Comment on this page…", false, window, cx));
        let subscription = cx.subscribe_in(&composer, window, |this, _, event: &ComposerEvent, window, cx| {
            let ComposerEvent::Send = event;
            this.send(window, cx);
        });
        let local = nexus::Local::for_page(&page_id);
        let mut rail = Self {
            gateway,
            page_id,
            version,
            load: Load::Loading,
            reads: 0,
            filter: Filter::default(),
            anchor: None,
            active: None,
            composer,
            sending: false,
            nexus: NexusThreads::default(),
            answers: HashMap::new(),
            local,
            error: None,
            scroll: ScrollHandle::new(),
            _field: subscription,
        };
        rail.reload(cx);
        rail
    }

    /// The page's open threads, for the header's button; `None` while comments are hidden or not read yet.
    pub(crate) fn open_count(&self) -> Option<usize> {
        match &self.load {
            Load::Ready { threads, .. } => Some(rules::open_count(threads)),
            _ => None,
        }
    }

    /// The newest comment someone else wrote, by its `createdAt`: what the header's unread dot weighs against when the
    /// person last saw the comments. Nexus's replies count: they are news to the person who asked.
    pub(crate) fn newest_from_others(&self) -> Option<String> {
        let Load::Ready { threads, .. } = &self.load else {
            return None;
        };
        threads
            .iter()
            .flat_map(|thread| std::iter::once(&thread.root).chain(&thread.replies))
            .filter(|comment| !comment.mine || rules::by_nexus(comment))
            .map(|comment| comment.created_at.clone())
            .max()
    }

    /// Whether the list's field has the keys.
    #[cfg(test)]
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.composer.read(cx).field_focused(window, cx)
    }

    /// Whether the list shows resolved threads.
    #[cfg(test)]
    pub(crate) fn shows_resolved(&self) -> bool {
        self.filter.shows_resolved()
    }

    /// Whether the header shows the Comments button.
    pub(crate) fn available(&self) -> bool {
        !matches!(self.load, Load::Hidden)
    }

    /// What the page runs to draw the threads: a canvas's pins (with the one being placed and the one shown), and a
    /// doc's marked passages. Places only, never a comment's text. Empty until the comments are read. The pins show
    /// only in comment mode (`mode`): out of it the page gets none, so it reads as the page.
    pub(crate) fn page_scripts(&self, mode: bool) -> Vec<String> {
        let Load::Ready { threads, .. } = &self.load else {
            return Vec::new();
        };
        let draft = match &self.anchor {
            Some(Anchor::Pin { pin, .. }) if mode => Some(pin),
            _ => None,
        };
        let pinned: &[Thread] = if mode { threads } else { &[] };
        let pins = anchors::pins_message(pinned, self.version, draft, self.active.as_deref());
        vec![
            page_canvas::to_page(&pins),
            page_canvas::mark_quotes(&anchors::quote_marks(threads)),
        ]
    }

    /// The next new thread is on `anchor`, and the list's field takes the keys to write it.
    pub(crate) fn anchor_on(&mut self, anchor: Anchor, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_anchor(anchor, cx);
        self.composer.update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// The next new thread is on `anchor`: a passage selected in a doc, or a pin placed on a canvas. The page draws a
    /// pin being placed.
    pub(crate) fn pick_anchor(&mut self, anchor: Anchor, cx: &mut Context<Self>) {
        self.anchor = Some(anchor);
        self.active = None;
        self.error = None;
        cx.emit(RailEvent::Changed);
        cx.notify();
    }

    /// What the next new thread is on, if not the whole page.
    pub(crate) fn anchor(&self) -> Option<&Anchor> {
        self.anchor.as_ref()
    }

    /// The version shown, for a new thread.
    pub(crate) fn version(&self) -> Option<u32> {
        self.version
    }

    /// Whether the comments were read and the page is yours.
    pub(crate) fn owner(&self) -> bool {
        matches!(&self.load, Load::Ready { comments, .. } if comments.owner)
    }

    /// How many reads of the comments finished: a read after a change of ours has it.
    pub(crate) fn reads(&self) -> u64 {
        self.reads
    }

    /// Thread `id`, when the comments were read and it is there.
    pub(crate) fn thread(&self, id: &str) -> Option<&Thread> {
        match &self.load {
            Load::Ready { threads, .. } => threads.iter().find(|thread| thread.root.id == id),
            _ => None,
        }
    }

    /// `POST` a comment's `body` (`rules::new_comment`): the caller reads the answer, then `reload`s.
    pub(crate) fn post(&self, body: Value) -> impl std::future::Future<Output = nexus_client::Result<Value>> + 'static {
        self.gateway
            .request_typed(Verb::Post, nexus_client::page_comments::list(&self.page_id), Some(body))
    }

    /// The page shows `version` now: Nexus wrote it, or the reader picked it. The list, its threads and Nexus's
    /// conversations stay as they are.
    pub(crate) fn set_version(&mut self, version: Option<u32>, cx: &mut Context<Self>) {
        if self.version != version {
            self.version = version;
            cx.emit(RailEvent::Changed);
            cx.notify();
        }
    }

    /// Gather the threads again, with Nexus's answers.
    fn thread_again(&mut self, cx: &mut Context<Self>) {
        if let Load::Ready { comments, threads } = &mut self.load {
            *threads = rules::threads(&answers::with_answers(&comments.comments, &self.answers));
        }
        cx.emit(RailEvent::Changed);
        cx.notify();
    }

    /// The page marks thread `id`, or none.
    pub(crate) fn set_active(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.active != id {
            self.active = id;
            cx.emit(RailEvent::Changed);
            cx.notify();
        }
    }

    /// The canvas dropped the pin it was placing.
    pub(crate) fn drop_pin(&mut self, cx: &mut Context<Self>) {
        if matches!(self.anchor, Some(Anchor::Pin { .. })) {
            self.clear_anchor(cx);
        }
    }

    pub(crate) fn clear_anchor(&mut self, cx: &mut Context<Self>) {
        self.anchor = None;
        cx.emit(RailEvent::Changed);
        cx.notify();
    }

    /// The reader clicked thread `id`'s pin or passage in the page: the list shows and raises it.
    pub(crate) fn open_thread(&mut self, id: String, cx: &mut Context<Self>) {
        if let Load::Ready { threads, .. } = &self.load
            && let Some(thread) = threads.iter().find(|thread| thread.root.id == id)
            && !self.filter.shows(thread)
        {
            self.filter = Filter::All;
        }
        self.active = Some(id);
        cx.emit(RailEvent::Changed);
        cx.notify();
    }

    /// The person clicked thread `id`'s row: the list raises it, the page brings its passage or pin into view, and its
    /// card opens.
    fn pick_row(&mut self, id: String, cx: &mut Context<Self>) {
        self.active = Some(id.clone());
        cx.emit(RailEvent::Changed);
        cx.emit(RailEvent::Focus(id.clone()));
        cx.emit(RailEvent::Open(id));
        cx.notify();
    }

    /// Read the page's comments again.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let request = self
            .gateway
            .request_typed(Verb::Get, nexus_client::page_comments::list(&self.page_id), None);
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| this.loaded(answer, cx)).ok();
        })
        .detach();
    }

    fn loaded(&mut self, answer: nexus_client::Result<Value>, cx: &mut Context<Self>) {
        self.reads += 1;
        self.load = match answer {
            Ok(answer) => match serde_json::from_value::<Comments>(answer) {
                Ok(comments) => {
                    let threads = rules::threads(&answers::with_answers(&comments.comments, &self.answers));
                    Load::Ready { comments, threads }
                }
                Err(error) => {
                    log::warn!("page comments: unreadable answer: {error}");
                    Load::Failed("Comments did not load.".into())
                }
            },
            Err(nexus_client::Error::Core(error)) if rules::hides_comments(error.status, error.code.as_deref()) => {
                Load::Hidden
            }
            Err(error) => {
                log::warn!("page comments: {error}");
                Load::Failed("Comments did not load.".into())
            }
        };
        let owner = self.owner();
        self.composer.update(cx, |composer, cx| composer.set_owner(owner, cx));
        self.read_sides(cx);
        cx.emit(RailEvent::Changed);
        cx.notify();
    }

    /// Send what the field holds: a new thread on the whole page, or on the anchor an older canvas picked. With Send to
    /// Nexus checked, Nexus is asked on it once it is posted.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let (text, ask) = {
            let composer = self.composer.read(cx);
            (composer.text(cx), composer.asks())
        };
        let body = match rules::new_comment(&text, None, self.anchor.as_ref(), self.version) {
            Ok(body) => body,
            Err(Draft::Empty) => return,
            Err(Draft::TooLong(length)) => {
                self.error = Some(format!(
                    "A comment holds up to {} characters; this one has {length}.",
                    rules::MAX_BODY
                ));
                return cx.notify();
            }
        };
        self.set_sending(true, cx);
        self.error = None;
        let request = self.post(body);
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            // Fails only when the list closed meanwhile.
            this.update_in(cx, |this, window, cx| {
                this.set_sending(false, cx);
                match answer {
                    Ok(answer) => {
                        this.composer.update(cx, |composer, cx| composer.clear(window, cx));
                        this.anchor = None;
                        // Posted first, then sent: Nexus reads the thread with it.
                        if ask && let Some(id) = answer["id"].as_str().filter(|id| anchors::thread_id(id)) {
                            this.ask_nexus(id.to_string(), id.to_string(), text.trim().to_string(), cx);
                        }
                    }
                    Err(error) => this.error = Some(failure(&error, "Your comment was not sent.")),
                }
                this.reload(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn set_sending(&mut self, sending: bool, cx: &mut Context<Self>) {
        self.sending = sending;
        self.composer
            .update(cx, |composer, cx| composer.set_sending(sending, cx));
    }

    /// Resolve the thread `id` or open it again.
    pub(crate) fn resolve(&mut self, id: String, resolved: bool, cx: &mut Context<Self>) {
        let path = nexus_client::page_comments::comment(&self.page_id, &id);
        let request = self
            .gateway
            .request_typed(Verb::Patch, path, Some(json!({ "resolved": resolved })));
        self.change(request, "That thread did not change.", cx);
    }

    /// Delete the comment `id`; a thread's first comment takes its replies with it.
    pub(crate) fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let path = nexus_client::page_comments::comment(&self.page_id, &id);
        let request = self.gateway.request_typed(Verb::Delete, path, None);
        self.change(request, "That comment was not deleted.", cx);
    }

    /// Run a change, then read the comments again, whether it went through or not.
    fn change(
        &mut self,
        request: impl std::future::Future<Output = nexus_client::Result<Value>> + 'static,
        failed: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        cx.spawn(async move |this, cx| {
            let answer = request.await;
            // Fails only when the list closed meanwhile.
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.error = Some(failure(&error, failed));
                }
                this.reload(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The filter menu's Show resolved.
    pub(crate) fn show_resolved(&mut self, show: bool, cx: &mut Context<Self>) {
        self.filter = Filter::showing_resolved(show);
        cx.notify();
    }
}

/// What a refused change says: Gateway's own reason when it has one we word, else `fallback`.
pub(crate) fn failure(error: &nexus_client::Error, fallback: &str) -> String {
    match error {
        nexus_client::Error::Core(error) => rules::refusal(error.code.as_deref()).unwrap_or(fallback).to_string(),
        nexus_client::Error::Transport(_) => format!("{fallback} Check your connection."),
    }
}

impl Render for PageCommentsRail {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        // Sized to its rows: the popover around it caps the height, and then the rows scroll.
        v_flex()
            .w_full()
            .max_h_full()
            .min_h(px(0.))
            // Esc closes the list when nothing over it took the key first (a card, the filter's menu).
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(RailEvent::Close);
                }
            }))
            .child(self.render_head(palette, cx))
            .child(self.render_body(palette, cx))
            .children(
                self.error
                    .clone()
                    .map(|error| div().px(px(16.)).pb(px(8.)).child(ui::error_line(error, palette))),
            )
            .when(matches!(self.load, Load::Ready { .. }), |list| {
                list.child(self.render_field(palette, cx))
            })
    }
}

impl PageCommentsRail {
    /// "All comments", the filter and ✕.
    fn render_head(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let list = cx.entity().downgrade();
        let shows_resolved = self.filter.shows_resolved();
        let filter = Button::new("page-comments-filter")
            .ghost()
            .compact()
            .size(px(28.))
            .rounded(px(crate::tokens::ROW_RADIUS))
            .icon(Icon::new(Lucide::ListFilter).size(px(16.)).text_color(palette.icon))
            .tip_icon("Filter comments")
            .debug_selector(|| "page-comments-filter".into())
            .dropdown_menu(move |menu, _, _| {
                let list = list.clone();
                menu.check_side(Side::Right).min_w(px(176.)).item(
                    PopupMenuItem::new("Show resolved")
                        .checked(shows_resolved)
                        .on_click(move |_, _, cx| {
                            // The list may have closed while the menu was open.
                            if let Some(list) = list.upgrade() {
                                list.update(cx, |list, cx| list.show_resolved(!shows_resolved, cx));
                            }
                        }),
                )
            });
        h_flex()
            .h(px(44.))
            .flex_none()
            .pl(px(16.))
            .pr(px(8.))
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.strong)
                    .child("All comments"),
            )
            .child(filter)
            .child(
                icon_button("page-comments-close", Lucide::X, "Close", palette)
                    .size(px(28.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(RailEvent::Close))),
            )
    }

    fn render_body(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            div()
                .px(px(16.))
                .py(px(24.))
                .text_size(px(13.))
                .text_color(palette.secondary)
                .text_center()
                .child(text)
        };
        let threads = match &self.load {
            Load::Loading => return note("Loading comments…".into()).into_any_element(),
            Load::Hidden => return div().into_any_element(),
            Load::Failed(error) => {
                return v_flex()
                    .items_center()
                    .px(px(16.))
                    .py(px(24.))
                    .gap(px(12.))
                    .text_size(px(13.))
                    .text_color(palette.secondary)
                    .child(error.clone())
                    .child(
                        ui::button("page-comments-retry", "Try again", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.load = Load::Loading;
                                this.reload(cx);
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element();
            }
            Load::Ready { threads, comments } => (threads, comments.owner),
        };
        let (threads, owner) = threads;
        let shown: Vec<&Thread> = threads.iter().filter(|thread| self.filter.shows(thread)).collect();
        if shown.is_empty() {
            return note(rules::empty_list(threads).into()).into_any_element();
        }
        div()
            .id("page-comments-threads")
            .debug_selector(|| "page-comments-threads".into())
            .flex_shrink(1.)
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                v_flex().px(px(8.)).pb(px(8.)).gap(px(2.)).children(
                    shown
                        .into_iter()
                        .map(|thread| self.render_row(thread, owner, palette, cx)),
                ),
            )
            .into_any_element()
    }

    /// A thread as a flat row: avatar, name and age, the comment in two lines, and its replies. The selected row is
    /// raised and holds ✓ (resolve) and the thread's menu; a resolved one is faded with a Resolved tag.
    fn render_row(&self, thread: &Thread, owner: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = thread.root.id.clone();
        let open = thread.open();
        let selected = self.active.as_deref() == Some(id.as_str());
        let mut actions = h_flex().ml_auto().gap(px(2.)).flex_none();
        if !open {
            actions = actions.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(6.))
                    .bg(palette.selected)
                    .text_size(px(11.))
                    .text_color(palette.secondary)
                    .child("Resolved"),
            );
        }
        if selected {
            if open && rules::can_resolve(thread, owner) {
                let resolve_id = id.clone();
                actions = actions.child(
                    icon_button(
                        SharedString::from(format!("page-comment-resolve-{id}")),
                        Lucide::Check,
                        "Resolve",
                        palette,
                    )
                    .tip_icon("Resolve")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.resolve(resolve_id.clone(), true, cx);
                    })),
                );
            }
            let more = SharedString::from(format!("page-comment-more-{id}"));
            if let Some(menu) = thread_menu(more, thread, owner, cx.entity().downgrade(), palette, None) {
                actions = actions.child(menu);
            }
        }
        let row_id = id.clone();
        v_flex()
            .id(SharedString::from(format!("page-thread-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("page-thread-{id}")
            })
            .p(px(12.))
            .gap(px(6.))
            .rounded(px(crate::tokens::radius::CARD))
            .cursor_pointer()
            .when(selected, |row| row.bg(palette.selected))
            .when(!selected, |row| row.hover(|style| style.bg(palette.hover)))
            .when(!open, |row| row.opacity(0.6))
            .children(row_parts(thread, actions, palette))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_row(row_id.clone(), cx)))
            .into_any_element()
    }

    /// The whole page's field at the foot, or an older canvas's pin while it waits for its first comment.
    fn render_field(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let anchor = self.anchor.as_ref().map(|anchor| {
            h_flex()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(anchor.label()),
                )
                .child(
                    icon_button(
                        "page-comment-drop-anchor",
                        Lucide::X,
                        "Comment on the whole page",
                        palette,
                    )
                    .tip_icon("Comment on the whole page")
                    .size(px(20.))
                    .on_click(cx.listener(|this, _, _, cx| this.clear_anchor(cx))),
                )
        });
        v_flex()
            .flex_none()
            .mx(px(8.))
            .mb(px(8.))
            .gap(px(6.))
            .children(anchor.map(|anchor| anchor.px(px(4.))))
            .child(self.composer.clone())
    }
}

/// What a thread's row shows, in the list and in its pin's preview: avatar, name, age and `actions`; the comment in two
/// lines; and its replies.
pub(super) fn row_parts(thread: &Thread, actions: impl IntoElement, palette: Palette) -> Vec<AnyElement> {
    let name = rules::author(&thread.root);
    let head = h_flex()
        .gap(px(8.))
        .text_size(px(13.))
        .child(avatar(&name, palette))
        .child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(name),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(palette.faint)
                .whitespace_nowrap()
                .child(crate::pull_page::comment_time(&thread.root.created_at)),
        )
        .child(actions);
    let body = div()
        .text_size(px(13.))
        .line_height(px(19.5))
        .text_color(palette.foreground)
        .line_clamp(2)
        .child(thread.root.body.clone());
    let replies =
        rules::replies_label(thread).map(|replies| div().text_size(px(12.)).text_color(palette.faint).child(replies));
    let mut parts = vec![head.into_any_element(), body.into_any_element()];
    parts.extend(replies.map(IntoElement::into_any_element));
    parts
}

/// A thread's … menu, on the list's selected row and in the thread's card: Reopen on a resolved thread, and Delete
/// thread in red. None when it would hold nothing. `on_open` hears the menu open and close.
pub(super) fn thread_menu(
    id: SharedString,
    thread: &Thread,
    owner: bool,
    rail: WeakEntity<PageCommentsRail>,
    palette: Palette,
    on_open: Option<std::rc::Rc<dyn Fn(bool)>>,
) -> Option<AnyElement> {
    let reopen = !thread.open() && rules::can_resolve(thread, owner);
    let delete = rules::can_delete(&thread.root, owner);
    if !reopen && !delete {
        return None;
    }
    let thread = thread.root.id.clone();
    let selector = id.clone();
    Some(
        Button::new(id)
            .ghost()
            .compact()
            .size(px(24.))
            .rounded(px(crate::tokens::ROW_RADIUS))
            .icon(Icon::new(Lucide::Ellipsis).size(px(14.)).text_color(palette.icon))
            .tip_icon("More")
            .debug_selector(move || selector.to_string())
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(176.));
                if reopen {
                    let (rail, id) = (rail.clone(), thread.clone());
                    menu = menu.item(
                        PopupMenuItem::new("Reopen")
                            .icon(Icon::new(Lucide::RotateCcw))
                            .on_click(move |_, _, cx| {
                                // The list may have closed while the menu was open.
                                if let Some(rail) = rail.upgrade() {
                                    rail.update(cx, |rail, cx| rail.resolve(id.clone(), false, cx));
                                }
                            }),
                    );
                }
                if delete {
                    let (rail, id) = (rail.clone(), thread.clone());
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            h_flex()
                                .gap(px(8.))
                                .text_color(palette.destructive)
                                .child(glyph(Lucide::Trash, palette.destructive).size(px(14.)))
                                .child("Delete thread")
                        })
                        .on_click(move |_, _, cx| {
                            if let Some(rail) = rail.upgrade() {
                                rail.update(cx, |rail, cx| rail.delete(id.clone(), cx));
                            }
                        }),
                    );
                }
                menu
            })
            .when_some(on_open, |menu, on_open| {
                menu.on_open_change(move |open, _, _| on_open(*open))
            })
            .into_any_element(),
    )
}

/// A square icon button named `name`, as the list's head and rows and the card's author row use. Add
/// `.tip_icon(name)` where the icon alone does not say what it does; ✕ needs none.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    icon: Lucide,
    name: &'static str,
    palette: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::ROW_RADIUS))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(glyph(icon, palette.icon).size(px(14.)))
        .aria_label(name)
}

/// A comment author's initials in a round badge.
pub(super) fn avatar(name: &str, palette: Palette) -> Div {
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(palette.selected)
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.foreground)
        .child(rules::initials(name))
}

/// Nexus's badge on the replies it posts.
pub(super) fn nexus_avatar(palette: Palette) -> Div {
    avatar("Nexus", palette)
        .bg(palette.primary)
        .text_color(palette.primary_foreground)
}

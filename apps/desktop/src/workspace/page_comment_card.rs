//! The comment card over the page, as Claude's artifacts comment in place. A click with a canvas's Comment tool, a
//! click on a thread's pin or a doc's marked passage, or Comment on a doc's selection opens it at that point; a row of
//! the comments list opens it beside the list.
//!
//! A new thread's card is headed by the page's title and the passage quoted (two lines), or by a breadcrumb to the pin
//! (`Title › Board`), then the composer. A thread's card shows the quote or the breadcrumb, then the first comment
//! under an author row with ✓ (resolve), … (Reopen, Delete thread) and ✕, then the replies (Nexus's answers among them,
//! as a conversation, the newest kept in view), and the reply composer pinned under them while they scroll. The
//! composer has
//! the keys when the card opens. Esc, ✕ or a click elsewhere closes it; a new thread not sent drops its pin.
//!
//! The rail (`page_comments.rs`) keeps the threads, the anchor of the thread being written and the list. The card
//! reads them from the rail and asks the rail to change them, so the two never disagree.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::glass::FloatingGround;
use super::page_comment_anchors::{self as anchors, Anchor};
use super::page_comment_composer::{ComposerEvent, PageCommentComposer};
use super::page_comment_rules::{self as rules, Comment, Draft, Thread};
use super::page_comments::{self as rail, PageCommentsRail};
use crate::pages::ui;
use crate::palette::Palette;
use crate::tokens::radius;
use crate::ui::tooltip::Tip as _;

/// The card's width, as the design's pinned thread.
pub(super) const CARD_WIDTH: f32 = 300.;
/// The tallest the card grows: past it, the comments scroll and the composer stays.
const CARD_MOST: f32 = 460.;

/// What the card shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CardOn {
    /// A new thread on the rail's anchor.
    Draft,
    /// Thread `id`.
    Thread(String),
}

/// Where the card opens, in the page's pixels: beside a click or a pin (on its left near the pane's right edge), under a
/// doc's selection, or beside the comments list, for a thread opened from its row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CardAt {
    Point(f32, f32),
    /// 8 px under the end of a selection at this point.
    Under(f32, f32),
    List,
}

/// What the Workspace hears: the card closed.
pub(crate) enum CardEvent {
    Close,
}

pub(crate) struct PageCommentCard {
    rail: Entity<PageCommentsRail>,
    on: CardOn,
    at: CardAt,
    /// The page's title, for the head.
    title: SharedString,
    composer: Entity<PageCommentComposer>,
    sending: bool,
    /// The rail's reads when the card took its thread: a thread missing from a later read is gone.
    since: u64,
    /// Why the last comment did not go.
    error: Option<String>,
    /// Whether the thread's … menu is open: a click in it is not a click outside the card.
    menu_open: Rc<Cell<bool>>,
    /// The thread's comments: they keep the newest in view, as a conversation does.
    scroll: ScrollHandle,
    /// The thread's comments last drawn, and whether the last one was still working: a new reply or an answer that came
    /// in scrolls to it.
    shown: (usize, bool),
    _composer: Subscription,
    _rail: Subscription,
}

impl EventEmitter<CardEvent> for PageCommentCard {}

/// The composer's hint for what the card shows.
fn placeholder(on: &CardOn) -> &'static str {
    match on {
        CardOn::Draft => "Add a comment",
        CardOn::Thread(_) => "Reply…",
    }
}

impl PageCommentCard {
    pub(crate) fn new(
        rail: Entity<PageCommentsRail>,
        on: CardOn,
        at: CardAt,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = rail.read(cx).owner();
        let (composer, subscription) = Self::new_composer(&on, owner, window, cx);
        let rail_reads = rail.read(cx).reads();
        // A thread deleted or gone from the page closes its card.
        let watch = cx.observe(&rail, |this: &mut Self, rail, cx| {
            let rail = rail.read(cx);
            if let CardOn::Thread(id) = &this.on
                && rail.reads() > this.since
                && rail.thread(id).is_none()
            {
                return cx.emit(CardEvent::Close);
            }
            let owner = rail.owner();
            let shown = this.thread_shape(cx);
            if shown != this.shown {
                this.shown = shown;
                this.scroll.scroll_to_bottom();
            }
            this.composer.update(cx, |composer, cx| composer.set_owner(owner, cx));
            cx.notify();
        });
        let scroll = ScrollHandle::new();
        // A thread opens on its newest comment.
        scroll.scroll_to_bottom();
        let mut card = Self {
            rail,
            on,
            at,
            title,
            composer,
            sending: false,
            since: rail_reads,
            error: None,
            menu_open: Rc::default(),
            scroll,
            shown: (0, false),
            _composer: subscription,
            _rail: watch,
        };
        card.shown = card.thread_shape(cx);
        card
    }

    /// How many comments the thread shows, and whether the last is Nexus still working.
    fn thread_shape(&self, cx: &App) -> (usize, bool) {
        let CardOn::Thread(id) = &self.on else {
            return (0, false);
        };
        self.rail.read(cx).thread(id).map_or((0, false), |thread| {
            let working = thread.replies.last().is_some_and(|reply| reply.working);
            (thread.replies.len(), working)
        })
    }

    /// A composer for `on`, with the keys.
    fn new_composer(
        on: &CardOn,
        owner: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<PageCommentComposer>, Subscription) {
        let hint = placeholder(on);
        let composer = cx.new(|cx| PageCommentComposer::new("page-comment-card", hint, owner, window, cx));
        composer.update(cx, |composer, cx| composer.focus(window, cx));
        let subscription = cx.subscribe_in(&composer, window, |this, _, event: &ComposerEvent, window, cx| {
            let ComposerEvent::Send = event;
            this.send(window, cx);
        });
        (composer, subscription)
    }

    /// Where it opened.
    pub(crate) fn at(&self) -> CardAt {
        self.at
    }

    /// What it shows.
    pub(crate) fn on(&self) -> &CardOn {
        &self.on
    }

    /// Whether its composer has the keys.
    #[cfg(test)]
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.composer.read(cx).field_focused(window, cx)
    }

    /// Its composer.
    #[cfg(test)]
    pub(crate) fn composer(&self) -> &Entity<PageCommentComposer> {
        &self.composer
    }

    /// Close it: a new thread not sent drops its anchor, so the page drops the pin being placed.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        match &self.on {
            CardOn::Draft => self.rail.update(cx, |rail, cx| rail.clear_anchor(cx)),
            CardOn::Thread(_) => self.rail.update(cx, |rail, cx| rail.set_active(None, cx)),
        }
        cx.emit(CardEvent::Close);
    }

    /// Send what the composer holds: a new thread on the anchor, or a reply in the thread shown. With Send to Nexus
    /// checked, Nexus is asked on the thread once the comment is posted.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let (text, ask) = {
            let composer = self.composer.read(cx);
            (composer.text(cx), composer.asks())
        };
        let rail = self.rail.read(cx);
        let (thread, anchor) = match &self.on {
            CardOn::Draft => (None, rail.anchor()),
            CardOn::Thread(id) => (Some(id.as_str()), None),
        };
        // A reply asks only on an open thread (a new one is open).
        let ask = ask
            && thread
                .and_then(|id| rail.thread(id))
                .is_none_or(|thread| rules::can_ask(thread, rail.owner()));
        let body = match rules::new_comment(&text, thread, anchor, rail.version()) {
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
        let request = rail.post(body);
        self.set_sending(true, cx);
        self.error = None;
        cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            // Fails only when the card closed meanwhile.
            this.update_in(cx, |this, window, cx| {
                this.set_sending(false, cx);
                match answer {
                    Ok(answer) => {
                        let posted = answer["id"]
                            .as_str()
                            .filter(|id| anchors::thread_id(id))
                            .map(String::from);
                        let thread = match &this.on {
                            CardOn::Draft => posted.clone(),
                            CardOn::Thread(id) => Some(id.clone()),
                        };
                        this.sent(&answer, window, cx);
                        // Posted first, then sent: Nexus reads the thread with this comment in it.
                        if let (true, Some(thread), Some(comment)) = (ask, thread, posted) {
                            let text = text.trim().to_string();
                            this.rail
                                .update(cx, |rail, cx| rail.ask_nexus(thread, comment, text, cx));
                        }
                    }
                    Err(error) => this.error = Some(rail::failure(&error, "Your comment was not sent.")),
                }
                this.rail.update(cx, |rail, cx| rail.reload(cx));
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

    /// Gateway took the comment (`answer` is it): a reply clears the composer; a new thread shows in the card, or the
    /// card closes when Gateway named no id.
    fn sent(&mut self, answer: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.on != CardOn::Draft {
            return self.composer.update(cx, |composer, cx| composer.clear(window, cx));
        }
        self.rail.update(cx, |rail, cx| rail.clear_anchor(cx));
        let Some(id) = answer["id"].as_str().filter(|id| anchors::thread_id(id)) else {
            return cx.emit(CardEvent::Close);
        };
        self.on = CardOn::Thread(id.to_string());
        self.since = self.rail.read(cx).reads();
        let owner = self.rail.read(cx).owner();
        let (composer, subscription) = Self::new_composer(&self.on, owner, window, cx);
        self.composer = composer;
        self._composer = subscription;
        let id = id.to_string();
        self.rail.update(cx, |rail, cx| rail.set_active(Some(id), cx));
    }
}

impl Render for PageCommentCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let rail = self.rail.read(cx);
        let owner = rail.owner();
        let thread = match &self.on {
            CardOn::Draft => None,
            CardOn::Thread(id) => rail.thread(id).cloned(),
        };
        let open = thread.as_ref().is_none_or(Thread::open);
        let menu_open = self.menu_open.clone();
        v_flex()
            .id("page-comment-card")
            .debug_selector(|| "page-comment-card".into())
            .relative()
            .w(px(CARD_WIDTH))
            .max_h(px(CARD_MOST))
            .p(px(12.))
            .gap(px(10.))
            .rounded(px(radius::MODAL))
            .occlude()
            .floating_ground(radius::MODAL, palette.menu, true, &palette)
            .border_1()
            .border_color(palette.menu_ring())
            .shadow(palette.pop_drop())
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                // A click in the thread's menu, which draws outside the card, closes only the menu.
                if !menu_open.get() {
                    this.close(cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .children(self.render_head(thread.as_ref(), palette, cx))
            .children(
                thread
                    .as_ref()
                    .map(|thread| self.render_thread(thread, owner, palette, cx)),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| ui::error_line(error, palette).into_any_element()),
            )
            .when(open, |card| card.child(self.composer.clone()))
    }
}

impl PageCommentCard {
    /// The title and the quote, or a breadcrumb to the pin: what the comment is on.
    fn render_head(&self, thread: Option<&Thread>, palette: Palette, cx: &App) -> Vec<AnyElement> {
        let (line, quote) = match thread {
            Some(thread) => match (&thread.root.quote, &thread.root.pin) {
                (Some(quote), _) => (None, Some(quote.clone())),
                (None, Some(pin)) => (Some(breadcrumb(&self.title, &anchors::pin_place(pin))), None),
                (None, None) => (None, None),
            },
            None => match self.rail.read(cx).anchor() {
                Some(Anchor::Quote { quote, .. }) => (Some(self.title.to_string()), Some(quote.clone())),
                Some(Anchor::Pin { name, .. }) => (Some(breadcrumb(&self.title, name)), None),
                None => (Some(self.title.to_string()), None),
            },
        };
        let line = line.map(|line| {
            div()
                .debug_selector(|| "page-comment-card-head".into())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(line)
                .into_any_element()
        });
        let quote = quote.map(|quote| {
            div()
                .debug_selector(|| "page-comment-card-quote".into())
                .flex_none()
                .pl(px(8.))
                .border_l_2()
                .border_color(palette.border)
                .text_size(px(12.))
                .text_color(palette.secondary)
                .line_clamp(2)
                .child(quote)
                .into_any_element()
        });
        line.into_iter().chain(quote).collect()
    }

    /// The thread's comments, oldest first, each under its byline; the first holds the thread's actions. They scroll
    /// past the card's height, under the composer.
    fn render_thread(&self, thread: &Thread, owner: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let actions = self.render_actions(thread, owner, palette, cx);
        v_flex()
            .id("page-comment-card-thread")
            .debug_selector(|| "page-comment-card-thread".into())
            .flex_shrink(1.)
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .gap(px(12.))
            .child(render_comment(&thread.root, Some(actions), palette))
            .children(thread.replies.iter().map(|reply| render_comment(reply, None, palette)))
            .into_any_element()
    }

    /// ✓ on an open thread, the thread's … menu, and ✕; a resolved thread says so.
    fn render_actions(&self, thread: &Thread, owner: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = thread.root.id.clone();
        let open = thread.open();
        let menu_open = self.menu_open.clone();
        let on_open: Rc<dyn Fn(bool)> = Rc::new(move |open| menu_open.set(open));
        h_flex()
            .ml_auto()
            .flex_none()
            .gap(px(2.))
            .when(!open, |row| {
                row.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(radius::CONTROL))
                        .bg(palette.selected)
                        .text_size(px(11.))
                        .text_color(palette.secondary)
                        .child("Resolved"),
                )
            })
            .when(open && rules::can_resolve(thread, owner), |row| {
                row.child(
                    rail::icon_button("page-comment-card-resolve", Lucide::Check, "Resolve", palette)
                        .tip_icon("Resolve")
                        .debug_selector(|| "page-comment-card-resolve".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = id.clone();
                            this.rail.update(cx, |rail, cx| rail.resolve(id, true, cx));
                        })),
                )
            })
            .children(rail::thread_menu(
                "page-comment-card-more".into(),
                thread,
                owner,
                self.rail.downgrade(),
                palette,
                Some(on_open),
            ))
            .child(
                rail::icon_button("page-comment-card-close", Lucide::X, "Close", palette)
                    .debug_selector(|| "page-comment-card-close".into())
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .into_any_element()
    }
}

/// `Title › place`: where a point comment is.
fn breadcrumb(title: &str, place: &str) -> String {
    format!("{title} › {place}")
}

/// A comment under its byline (avatar, name, age, and `actions` on the thread's first comment).
fn render_comment(comment: &Comment, actions: Option<AnyElement>, palette: Palette) -> Div {
    let nexus = rules::by_nexus(comment);
    let badge = if nexus {
        rail::nexus_avatar(palette)
    } else {
        rail::avatar(&rules::author(comment), palette)
    };
    v_flex()
        .flex_none()
        .gap(px(4.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_size(px(13.))
                .child(badge)
                .child(
                    div()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(rules::byline(comment)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .whitespace_nowrap()
                        .child(crate::pull_page::comment_time(&comment.created_at)),
                )
                .children(actions),
        )
        .child(
            div()
                .pl(px(30.))
                .text_size(px(13.))
                .line_height(px(19.5))
                // Nexus still working reads as a quiet note, not as an answer.
                .text_color(if comment.working {
                    palette.faint
                } else {
                    palette.foreground
                })
                .when(comment.working, |body| body.italic())
                .child(comment.body.clone()),
        )
}

//! The Assistant's conversations in the title bar over the thread: the open conversation's title, which opens the list,
//! and `+`, which starts a new one (⇧⌘J over the thread does the same).
//!
//! The list is the agent API's (`GET /agent/conversations`), newest first, read once the account is known and again
//! each time it opens. Conversations not used in 72 hours sit under "Inactive" at the bottom, and a dot marks one with a
//! reply not read yet. Its search box narrows it by title. While the agent API has the list off (404), the title is
//! plain text and only `+` stays. The rules without a toolkit are `nexus_desktop_core::agent_conversations`'s.

use chrono::Utc;
use futures::StreamExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::agent_conversations::{self as list, Outcome, Summary};

use super::code_dock::menu_box;
use super::overlay::{Overlay, OverlaySlot as _};
use super::sidebar::NEW_CONVERSATION_HINT;
use super::{Workspace, bar_button, glyph};
use crate::agent::Call;
use crate::pages::assistant_views::Gather;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use crate::workspace::{MenuTrigger as _, menu_item_hover};

/// Where the list stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ListState {
    /// Not read yet, or being read for the first time.
    #[default]
    Unread,
    /// The agent API has the list off (404): the title opens nothing.
    Hidden,
    /// The last read failed: the list says so in one line.
    Unavailable,
    Ready,
}

/// The list as the agent API sent it last, and its search box.
#[derive(Default)]
pub(super) struct Conversations {
    pub(super) state: ListState,
    pub(super) rows: Vec<Summary>,
    next: Option<String>,
    query: String,
    search: Option<Entity<InputState>>,
    _search_changed: Option<Subscription>,
    _read: Option<Task<()>>,
    /// The last archive failed: the list says so in one line until the next archive or list read.
    pub(super) archive_failed: bool,
}

const ROW_GROUP: &str = "assistant-conversation-row";

/// A row's archive: shown while the pointer is over the row.
fn archive_button(id: &str, palette: Palette, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let archive = id.to_string();
    div()
        .id(SharedString::from(format!("assistant-conversation-archive-{id}")))
        .flex_none()
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .invisible()
        .group_hover(ROW_GROUP, |style| style.visible())
        .hover(|style| style.bg(palette.hover))
        .tip_icon("Archive")
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.archive_listed_conversation(&archive, window, cx);
        }))
        .child(glyph(Lucide::Archive, palette.faint).size(px(13.)))
}

/// A call's reply, once its answer ended. None when it broke off.
async fn reply_of(stream: crate::agent::Stream) -> Option<crate::pages::assistant_views::Reply> {
    let crate::agent::Stream { mut chunks, _stop } = stream;
    let mut gather = Gather::default();
    while let Some(chunk) = chunks.next().await {
        if let Some(reply) = gather.push(chunk) {
            return Some(reply);
        }
    }
    None
}

impl Workspace {
    /// Read the list's first page, or the page after `before` (Show more). A list the agent API has off stays hidden
    /// for the account.
    pub(super) fn read_conversations(&mut self, before: Option<String>, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        if !self.assistant_available() || self.assistant.conversations.state == ListState::Hidden {
            return;
        }
        let Some(call) = Call::conversations(before.as_deref()) else {
            return;
        };
        let base = nexus_desktop_core::agent::base_url(
            crate::desktop_settings::load().agents_api_url.as_deref(),
            &crate::gateway::app_gateway_url(),
        );
        let crate::agent::Stream { mut chunks, _stop } = account_gateway.agent(base, call);
        let scope = self.assistant_scope(cx);
        self.assistant.conversations._read = Some(cx.spawn(async move |this, cx| {
            let _stop = _stop;
            let mut gather = Gather::default();
            let mut reply = None;
            while let Some(chunk) = chunks.next().await {
                if let Some(done) = gather.push(chunk) {
                    reply = Some(done);
                    break;
                }
            }
            let Some(reply) = reply else { return };
            this.update(cx, |workspace, cx| {
                // Another account since: its own read lists its conversations.
                if workspace.assistant_scope(cx) == scope {
                    let outcome = list::outcome(reply.status, reply.body.as_ref());
                    workspace.conversations_read(outcome, before.is_some(), cx);
                }
            })
            .ok();
        }));
    }

    /// A read ended: a first page replaces the rows, a later one adds to them. The marks of what was seen follow.
    fn conversations_read(&mut self, outcome: Outcome, more: bool, cx: &mut Context<Self>) {
        let state = &mut self.assistant.conversations;
        match outcome {
            Outcome::Hidden => {
                state.state = ListState::Hidden;
                state.rows.clear();
                state.next = None;
                self.overlay.close_conversation_list();
            }
            Outcome::Unavailable => state.state = ListState::Unavailable,
            Outcome::Page(page) => {
                state.rows = if more {
                    list::merge(&state.rows, page.conversations)
                } else {
                    let mut rows = page.conversations;
                    list::sort(&mut rows);
                    rows
                };
                state.next = page.next;
                state.state = ListState::Ready;
                state.archive_failed = false;
                let rows = state.rows.clone();
                let open = self.assistant_conversation(cx);
                self.keep_seen(cx, |seen| seen.observe(&rows, open.as_deref()));
            }
        }
        cx.notify();
    }

    /// Whether the title over the thread opens the list: the agent API has it on.
    pub(super) fn conversation_list_on(&self) -> bool {
        self.assistant.conversations.state != ListState::Hidden
    }

    /// The title over the thread: the list's title for the open conversation, else its first message's first line.
    pub(super) fn assistant_thread_title(&self, cx: &App) -> String {
        let Some(page) = self.assistant_kept_page() else {
            return list::NEW_TITLE.to_string();
        };
        let page = page.read(cx);
        let open = page.conversation();
        let listed = open.and_then(|id| {
            self.assistant
                .conversations
                .rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.title.as_str())
        });
        list::thread_title(listed, page.first_message(), open.is_some())
    }

    /// `+`, or ⇧⌘J over the thread: a new conversation, with the composer focused. False while an answer streams.
    pub(super) fn new_assistant_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(page) = self.assistant_kept_page() else {
            return false;
        };
        self.overlay.close_conversation_list();
        let left = page.read(cx).conversation().map(String::from);
        let started = page.update(cx, |page, cx| page.new_conversation(window, cx));
        if started && let Some(left) = left {
            let at = self.seen_now(&left);
            self.keep_seen(cx, |seen| seen.mark(&left, at));
        }
        cx.notify();
        started
    }

    /// A row of the list: the thread opens that conversation and reads it back. Both the one left and the one opened
    /// count as seen now.
    pub(super) fn open_listed_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.assistant_kept_page() else {
            return;
        };
        let left = page.read(cx).conversation().map(String::from);
        if !page.update(cx, |page, cx| page.open_conversation(id, window, cx)) {
            return;
        }
        self.overlay.close_conversation_list();
        let left = left.map(|left| {
            let at = self.seen_now(&left);
            (left, at)
        });
        let opened = self.seen_now(id);
        self.keep_seen(cx, |seen| {
            if let Some((left, at)) = &left {
                seen.mark(left, *at);
            }
            seen.mark(id, opened);
        });
        let shown = self.listed(id).map(|row| row.updated);
        self.mark_read(id, shown, cx);
        cx.notify();
    }

    /// When `id` counts as seen now: this computer's time, or its last activity in the list when another clock put that
    /// later.
    fn seen_now(&self, id: &str) -> chrono::DateTime<Utc> {
        let now = Utc::now();
        self.assistant
            .conversations
            .rows
            .iter()
            .find(|row| row.id == id)
            .map_or(now, |row| row.updated.max(now))
    }

    fn listed(&self, id: &str) -> Option<&Summary> {
        self.assistant.conversations.rows.iter().find(|row| row.id == id)
    }

    /// `call` to the agent API for the account, when the Assistant is there.
    fn call_agent(&self, call: Call) -> Option<crate::agent::Stream> {
        let account_gateway = self.account_gateway()?;
        if !self.assistant_available() {
            return None;
        }
        let base = nexus_desktop_core::agent::base_url(
            crate::desktop_settings::load().agents_api_url.as_deref(),
            &crate::gateway::app_gateway_url(),
        );
        Some(account_gateway.agent(base, call))
    }

    /// The person read `id`, up to `up_to` (the row's last activity shown) or up to now: its dot goes at once, and the
    /// agent API keeps the mark for every surface. Nothing waits on the answer: an agent API without read marks (404)
    /// or a failure leaves the mark kept here, and the next read of the list says what the agent API holds.
    fn mark_read(&mut self, id: &str, up_to: Option<chrono::DateTime<Utc>>, cx: &mut Context<Self>) {
        if let Some(row) = self.assistant.conversations.rows.iter_mut().find(|row| row.id == id) {
            row.unread = false;
        }
        // The list off (404) has no read marks either.
        if self.assistant.conversations.state == ListState::Hidden {
            return;
        }
        let Some(stream) = Call::mark_read(id, up_to).and_then(|call| self.call_agent(call)) else {
            return;
        };
        cx.spawn(async move |_, _| {
            reply_of(stream).await;
        })
        .detach();
    }

    /// An answer ended in the open conversation while the person looks at the thread: it is read up to now.
    pub(super) fn assistant_answer_ended(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.view, super::View::Page(crate::pages::PageId::Agent)) {
            return;
        }
        if let Some(open) = self.assistant_conversation(cx) {
            self.mark_read(&open, None, cx);
        }
    }

    /// A row's archive. Done, or gone already (404), the row leaves the list, and an open thread on it moves to a new
    /// conversation as `+` does. A failure keeps the row and says so in one line ([`list::ARCHIVE_FAILED`]).
    fn archive_listed_conversation(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stream) = Call::archive(id).and_then(|call| self.call_agent(call)) else {
            return;
        };
        self.assistant.conversations.archive_failed = false;
        let scope = self.assistant_scope(cx);
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let status = reply_of(stream).await.map(|reply| reply.status);
            this.update_in(cx, |workspace, window, cx| {
                // Another account since: its list never held this row.
                if workspace.assistant_scope(cx) == scope {
                    workspace.conversation_archived(&id, status, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn conversation_archived(&mut self, id: &str, status: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        if !status.is_some_and(list::archive_dropped) {
            self.assistant.conversations.archive_failed = true;
            cx.notify();
            return;
        }
        self.assistant.conversations.rows.retain(|row| row.id != id);
        if self.assistant_conversation(cx).as_deref() == Some(id) {
            self.new_assistant_conversation(window, cx);
        }
        cx.notify();
    }

    /// Open the list, or close it. Opening reads it again and empties its search box.
    fn toggle_conversation_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.conversation_list() {
            self.overlay.close_conversation_list();
            cx.notify();
            return;
        }
        self.open_overlay(Overlay::ConversationList);
        let search = match self.assistant.conversations.search.clone() {
            Some(search) => search,
            None => {
                let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search conversations"));
                self.assistant.conversations._search_changed =
                    Some(
                        cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
                            if let InputEvent::Change = event {
                                this.assistant.conversations.query = state.read(cx).value().to_string();
                                cx.notify();
                            }
                        }),
                    );
                self.assistant.conversations.search = Some(search.clone());
                search
            }
        };
        self.assistant.conversations.query.clear();
        search.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.read_conversations(None, cx);
        cx.notify();
    }

    /// The title and `+`, at the left of the title bar over the thread.
    pub(super) fn render_conversation_title(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.assistant_thread_title(cx);
        let open = self.overlay.conversation_list();
        let can_switch = self
            .assistant_kept_page()
            .is_none_or(|page| page.read(cx).can_switch(cx));
        let words = div()
            .min_w(px(0.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.foreground)
            .child(title);
        let heading = if self.conversation_list_on() {
            h_flex()
                .id("assistant-conversation-title")
                .h(px(28.))
                .min_w(px(0.))
                .ml(px(-6.))
                .px(px(6.))
                .gap(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(open, |button| button.bg(palette.selected))
                .hover(|style| style.bg(palette.selected))
                .child(words)
                .child(glyph(Lucide::ChevronDown, palette.faint).size(px(14.)).flex_none())
                .menu_trigger(
                    open,
                    cx,
                    |this: &Workspace| this.overlay.conversation_list(),
                    |this, window, cx| this.toggle_conversation_list(window, cx),
                )
                .into_any_element()
        } else {
            h_flex()
                .id("assistant-conversation-title")
                .h(px(28.))
                .min_w(px(0.))
                .child(words)
                .into_any_element()
        };
        h_flex()
            .min_w(px(0.))
            .max_w(relative(0.6))
            .gap(px(2.))
            .child(div().relative().min_w(px(0.)).child(heading).when(open, |title| {
                title.child(self.render_conversation_list(can_switch, palette, cx))
            }))
            .child(
                bar_button("assistant-plus", Lucide::Plus, palette)
                    .when(!can_switch, |button| button.opacity(0.4).cursor_default())
                    .tip_icon_with("New conversation", |window, cx| {
                        Tooltip::new(format!("New conversation ({NEW_CONVERSATION_HINT})")).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_assistant_conversation(window, cx);
                    })),
            )
    }

    /// The list under the title: its search box, the recent conversations, then "Inactive".
    fn render_conversation_list(&self, can_switch: bool, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.assistant.conversations;
        let open = self.assistant_conversation(cx);
        let marks = &self.assistant.marks.seen;
        let shown = list::filter(&state.rows, &state.query);
        let (recent, inactive) = list::groups(&shown, Utc::now());
        let row = |row: &Summary| {
            let current = open.as_deref() == Some(row.id.as_str());
            let unread = marks.dot(row, open.as_deref());
            // Not on the open conversation while the thread cannot move off it.
            let archive = (can_switch || !current).then(|| archive_button(&row.id, palette, cx));
            let id = row.id.clone();
            h_flex()
                .id(SharedString::from(format!("assistant-conversation-{}", row.id)))
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(6.))
                .text_color(palette.foreground)
                .group(ROW_GROUP)
                .when(current, |item| item.bg(palette.selected))
                .when(can_switch, |item| {
                    item.cursor_pointer().hover(|style| menu_item_hover(style, palette))
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .when(unread, |dot| dot.bg(palette.status_info)),
                )
                .child(div().flex_1().min_w(px(0.)).truncate().child(row.title.clone()))
                .children(archive)
                .on_click(cx.listener(move |this, _, window, cx| this.open_listed_conversation(&id, window, cx)))
        };
        let line = |text: &'static str| div().px(px(8.)).py(px(6.)).text_color(palette.faint).child(text);
        let empty = shown.is_empty();
        let body = v_flex()
            .gap(px(1.))
            .when(!can_switch, |body| body.child(line("Switch when the answer ends.")))
            .when(state.state == ListState::Unavailable, |body| {
                body.child(line(list::LIST_UNAVAILABLE).whitespace_normal())
            })
            .when(state.archive_failed, |body| {
                body.child(
                    line(list::ARCHIVE_FAILED)
                        .whitespace_normal()
                        .debug_selector(|| "assistant-archive-failed".into()),
                )
            })
            .when(empty && state.state == ListState::Unread, |body| {
                body.child(line("Loading…"))
            })
            .when(empty && state.state == ListState::Ready, |body| {
                body.child(line(if state.query.trim().is_empty() {
                    "No conversations yet."
                } else {
                    "No conversation has that title."
                }))
            })
            .children(recent.into_iter().map(row))
            .when(!inactive.is_empty(), |body| {
                body.child(
                    div()
                        .px(px(8.))
                        .pt(px(8.))
                        .pb(px(2.))
                        .text_size(px(11.5))
                        .text_color(palette.faint)
                        .child("Inactive"),
                )
                .children(inactive.into_iter().map(row))
            })
            .when_some(
                state.next.clone().filter(|_| state.query.trim().is_empty()),
                |body, next| {
                    body.child(
                        h_flex()
                            .id("assistant-conversations-more")
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .text_color(palette.muted)
                            .cursor_pointer()
                            .hover(|style| menu_item_hover(style, palette))
                            .child("Show more")
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.read_conversations(Some(next.clone()), cx)),
                            ),
                    )
                },
            );
        deferred(
            menu_box("assistant-conversations", 300., palette)
                .absolute()
                .top(px(34.))
                .left(px(-6.))
                .rounded(px(10.))
                .text_size(px(13.))
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.overlay.close_conversation_list();
                    cx.notify();
                }))
                .when_some(state.search.clone(), |menu, search| {
                    menu.child(
                        h_flex()
                            .flex_none()
                            .h(px(32.))
                            .px(px(8.))
                            .mb(px(4.))
                            .gap(px(8.))
                            .border_b_1()
                            .border_color(palette.border)
                            .child(glyph(Lucide::Search, palette.faint))
                            .child(div().flex_1().child(Input::new(&search).appearance(false))),
                    )
                })
                .child(body),
        )
        .with_priority(1)
    }
}

#[cfg(test)]
#[path = "assistant_conversations_tests.rs"]
mod tests;

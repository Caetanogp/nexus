//! The native Channels workspace. Its navigation, timeline and composer share
//! the same account-scoped entity, including when a thread replaces a narrow pane.
mod display;
mod group_view;
mod header;
mod input;
mod message;
mod navigation;
mod nexus;
mod parts;
mod resize;

use super::conversations::Mode;
use super::*;
use crate::{palette::Palette, tokens, workspace::glyph};
pub(super) use display::reaction_key;
use display::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, tooltip::Tooltip, v_flex};
use parts::*;
pub(super) use resize::Split;

pub(super) fn button(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Stateful<Div> {
    let name = text.into();
    div()
        .id(id.into())
        .tab_index(0)
        .aria_label(name.clone())
        .cursor_pointer()
        .rounded(px(tokens::radius::CONTROL))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .child(name)
}

pub(super) fn action(id: impl Into<SharedString>, text: impl Into<SharedString>, p: Palette) -> Stateful<Div> {
    button(id, text)
        .text_color(p.secondary)
        .hover(move |s| s.bg(p.hover))
        .focus_visible(move |s| s.shadow(vec![p.focus_ring()]))
}

pub(super) fn title(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_color(p.strong)
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(text.into())
}

impl Channels {
    fn status(&self, p: Palette, cx: &Context<Self>) -> Div {
        h_flex()
            .px(px(20.))
            .py(px(8.))
            .gap(px(8.))
            .flex_none()
            .when_some(self.problem.clone(), |h, e| {
                h.child(label(e, p).text_color(p.destructive))
                    .child(action("retry", "Retry", p).on_click(cx.listener(|this, _, w, cx| this.refresh(w, cx))))
            })
            .when(self.loading && self.problem.is_none(), |h| {
                h.child(label("Loading messages…", p))
            })
    }

    fn first_channel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let clear = self.session.is_some() && self.problem.is_none() && !self.loading;
        v_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p(px(20.))
            .when(self.session.is_none(), |s| {
                s.child("Sign in and check the configured Board URL.")
            })
            .when(!clear, |s| s.child(self.status(p, cx)))
            .when(clear, |s| {
                s.child(glyph(Lucide::MessagesSquare, p.icon).size(px(24.)))
                    .child(title("Start a conversation", p))
                    .child(
                        button("start-general", "Start #general")
                            .debug_selector(|| "board-start".into())
                            .bg(p.primary)
                            .text_color(p.primary_foreground)
                            .hover(|s| s.opacity(0.86))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.directory.channels.push(nexus_board_client::Channel {
                                    path: "general".into(),
                                    messages: None,
                                    threads: None,
                                });
                                this.destination.path = Some("general".into());
                                this.restore_draft(Pane::Channel, w, cx);
                                this.focus_current(w, cx);
                            })),
                    )
            })
    }
}

/// These are the native title and sidebar slots. Their listeners belong to the
/// same Board entity as the timeline, even when the workspace is showing a session.
pub(super) struct Region {
    board: WeakEntity<Channels>,
    header: bool,
}

impl Region {
    pub(super) fn new(board: &Entity<Channels>, header: bool, cx: &mut Context<Self>) -> Self {
        cx.observe(board, |_, _, cx| cx.notify()).detach();
        Self {
            board: board.downgrade(),
            header,
        }
    }
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::pages::palette(cx).solid();
        self.board
            .update(cx, |board, cx| {
                if self.header {
                    board.heading(board.layout(window, true, cx), p, cx)
                } else {
                    board.navigation(p, cx)
                }
            })
            .unwrap_or_else(|_| div())
    }
}

impl Channels {
    fn layout(&self, window: &Window, header: bool, cx: &App) -> Layout {
        let size = window.viewport_size();
        let sidebar = self.host.as_ref().and_then(WeakEntity::upgrade).map_or(0., |owner| {
            let ws = owner.read(cx);
            if ws.sidebar.open { ws.sidebar_room() } else { 0. }
        });
        Layout::at(
            f32::from(size.width) - sidebar,
            size.height.into(),
            self.nexus.open || self.destination.root.is_some(),
        )
        .with_preference(self.split.width)
        .with_title_controls(header && sidebar == 0.)
    }

    fn content(&self, layout: Layout, p: Palette, cx: &Context<Self>) -> Div {
        let mut body = h_flex()
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .items_start()
            .border_t_1()
            .border_color(p.control_ring(false))
            .overflow_hidden()
            .bg(canvas_color(p))
            .text_color(p.foreground)
            .text_size(px(14.))
            .line_height(px(20.));
        if self.link.expanded {
            return body.child(self.slack_settings(p, cx));
        }
        if self.conversations.mode.is_some() {
            return body.child(self.conversation_panel(p, cx));
        }
        if self.destination.path.is_none() && !self.loading {
            return body.child(self.first_channel(p, cx));
        }

        let thread = self.destination.root.is_some();
        let split = layout.thread > 0.;
        let body = if self.nexus.open {
            if split {
                body = body.child(self.panel(thread, layout, p, cx));
            }
            body.child(self.nexus_panel(layout, p, cx))
        } else {
            body.when(!thread || split, |r| r.child(self.panel(false, layout, p, cx)))
                .when(thread, |r| r.child(self.panel(true, layout, p, cx)))
        };
        body.when(split, |row| row.child(self.resize_edge(layout, p, cx)))
    }
}

impl Render for Channels {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::pages::palette(cx).solid();
        let layout = self.layout(window, false, cx);
        #[cfg(test)]
        if self.host.is_none() {
            // The standalone GPUI test window provides the two slots normally owned by Workspace.
            let layout = Layout::at(
                f32::from(window.viewport_size().width) - tokens::SIDEBAR,
                window.viewport_size().height.into(),
                self.nexus.open || self.destination.root.is_some(),
            )
            .with_preference(self.split.width);
            return h_flex()
                .size_full()
                .child(
                    v_flex()
                        .w(px(tokens::SIDEBAR))
                        .h_full()
                        .flex_none()
                        .child(self.navigation(p, cx)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .child(div().h(px(tokens::HEAD)).flex_none().child(self.heading(layout, p, cx)))
                        .child(div().flex_1().min_h_0().child(self.content(layout, p, cx))),
                );
        }
        self.content(layout, p, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{Channels, Pane};
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn the_composer_builds_in_channel_and_thread_modes(cx: &mut TestAppContext) {
        super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|window, cx| Channels::new(None, window, cx));
        board.update(cx, |board, cx| {
            board.destination.path = Some("general".into());
            assert_eq!(board.placeholder(Pane::Channel), "Message #general");
            for root in [None, Some("1".into())] {
                board.destination.root = root;
                let _composer = board.composer(board.active_pane(), 480., false, crate::pages::palette(cx), cx);
            }
            assert_eq!(board.placeholder(Pane::Thread), "Reply in thread");
        });
    }

    #[gpui_kit::test]
    fn private_answer_can_be_reviewed_without_sending_or_replacing_the_wrong_draft(cx: &mut TestAppContext) {
        super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|w, cx| Channels::new(None, w, cx));
        board.update_in(cx, |board, w, cx| {
            board.destination.path = Some("help".into());
            board.destination.root = Some("post".into());
            board
                .channel_box
                .input
                .update(cx, |input, cx| input.set_value("public draft", w, cx));
            board
                .reply_box
                .input
                .update(cx, |input, cx| input.set_value("prior reply", w, cx));
            board.nexus.open = true;
            let mut chat = crate::agent::Pane::new(None).0;
            let answer = serde_json::from_value(serde_json::json!({
                "kind":"answer", "model":"fixture", "text":"suggestion"
            }))
            .expect("valid agent reply");
            chat.entries.push(crate::agent::Entry::User("Draft a reply".into()));
            chat.entries.push(crate::agent::Entry::Agent(vec![answer]));
            board.nexus.chats.insert(board.destination.clone(), chat);
            let p = crate::pages::palette(cx);
            for width in [320., 1150.] {
                let layout = super::Layout::at(width, 850., true);
                let _panel = board.nexus_panel(layout, p, cx);
            }
            board.insert_answer("suggestion", w, cx);
            assert!(!board.nexus.open && board.writing.is_none());
            assert_eq!(board.channel_box.input.read(cx).value().to_string(), "public draft");
            assert_eq!(
                board.reply_box.input.read(cx).value().to_string(),
                "prior reply\n\nsuggestion"
            );
        });
    }

    #[gpui_kit::test]
    fn escape_dismisses_the_picker_and_protects_the_draft(cx: &mut TestAppContext) {
        super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|w, cx| Channels::new(None, w, cx));
        board.update_in(cx, |board, w, cx| {
            board.destination.path = Some("general".into());
            board
                .channel_box
                .input
                .update(cx, |input, cx| input.set_value("not sent", w, cx));
            board.channel_box.editor.picker = Some(':');
            board.escape(w, cx);
            assert!(board.channel_box.editor.picker.is_none());
            board.escape(w, cx);
            assert_eq!(board.channel_box.input.read(cx).value().to_string(), "not sent");
        });
    }
}

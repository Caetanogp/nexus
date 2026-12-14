//! The title bar over the Assistant, as brand v5 A24 draws it on the desktop.
//!
//! - Over the thread (A24·c) the title is the open conversation's: a click opens the list of conversations, and `+`
//!   beside it starts a new one (`assistant_conversations.rs`). ⋯ sits at the right end, and holds New conversation
//!   and the Assistant's views. The composer has no New conversation link, and no strip of tabs sits over the thread.
//!
//! The words and sizes are the board's: 13 px. The web has the same title bar.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::code_dock::menu_box;
use super::overlay::{Overlay, OverlaySlot as _};
use super::{Workspace, bar_button};
use crate::pages::PageId;
use crate::palette::Palette;
use crate::workspace::{MenuTrigger as _, menu_item_hover};

/// The views ⋯ opens over the thread, in the order the strip had them.
pub(super) const MENU_VIEWS: [PageId; 6] = [
    PageId::AgentDiscover,
    PageId::AgentMemory,
    PageId::AgentApprovals,
    PageId::AgentVault,
    PageId::AgentWatches,
    PageId::AgentPrivacy,
];

impl Workspace {
    /// Whether the title bar over `id` is the Assistant's: the thread.
    pub(super) fn assistant_titled(&self, id: PageId) -> bool {
        self.assistant_available() && id == PageId::Agent
    }

    /// The thread's title, `+` and ⋯.
    pub(super) fn render_assistant_title(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let bar = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .pl(px(20.))
            .pr(px(8.))
            .gap(px(4.))
            .text_size(px(13.));
        bar.child(self.render_conversation_title(palette, cx))
            .child(div().flex_1())
            .child(self.render_assistant_more(palette, cx))
    }

    /// ⋯ at the title bar's right end over the thread, and its menu.
    fn render_assistant_more(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.overlay.assistant_menu();
        div()
            .relative()
            .flex_none()
            .child(
                bar_button("assistant-more", Lucide::Ellipsis, palette)
                    .when(open, |button| button.bg(palette.hover))
                    .when(!open, |button| {
                        button
                            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("More").build(window, cx))
                    })
                    .menu_trigger(
                        open,
                        cx,
                        |this: &Workspace| this.overlay.assistant_menu(),
                        |this, _, cx| {
                            this.toggle_overlay(Overlay::AssistantMenu);
                            cx.notify();
                        },
                    ),
            )
            .when(open, |more| more.child(self.render_assistant_menu(palette, cx)))
    }

    /// New conversation while there is one to leave, then the Assistant's views (the web's ⋯).
    fn render_assistant_menu(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: ElementId, label: &'static str| {
            h_flex()
                .id(id)
                .h(px(30.))
                .px(px(8.))
                .rounded(px(6.))
                .text_color(palette.foreground)
                .cursor_pointer()
                .hover(|style| menu_item_hover(style, palette))
                .child(label)
        };
        let fresh = self
            .assistant_kept_page()
            .is_some_and(|page| page.read(cx).can_start_over());
        deferred(
            menu_box("assistant-menu", 220., palette)
                .absolute()
                .top(px(34.))
                .right_0()
                .rounded(px(10.))
                .text_size(px(13.))
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.overlay.close_assistant_menu();
                    cx.notify();
                }))
                .when(fresh, |menu| {
                    menu.child(
                        item("assistant-new-conversation".into(), "New conversation").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.overlay.close_assistant_menu();
                                this.new_assistant_conversation(window, cx);
                            },
                        )),
                    )
                    .child(div().my(px(4.)).h(px(1.)).bg(palette.border))
                })
                .children(MENU_VIEWS.map(|id| {
                    item(("assistant-menu-view", id as usize).into(), id.label()).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.overlay.close_assistant_menu();
                            this.open_assistant(id, window, cx);
                        },
                    ))
                })),
        )
        .with_priority(1)
    }
}

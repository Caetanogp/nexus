//! The stash in the bot's strip: the session's button and menu (`stash_parts.rs`) over this computer's stashed drafts,
//! which the window keeps (`workspace/stash.rs`). A bot's message is text, so the menu lists the drafts with no
//! image, file or comment, and bringing one back swaps it with what the box holds.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::{menu_box, menu_label};
use nexus_desktop_ui::stash_parts::{StashRowLook, stash_button, stash_row};
use nexus_desktop_ui::tooltip::Tip as _;

use super::BotPage;
use crate::palette::Palette;

/// One stashed draft the bot can take.
pub struct StashedText {
    pub id: String,
    pub look: StashRowLook,
}

/// The window's stash, as the bot's strip reads and changes it.
#[derive(Clone)]
pub struct StashLinks {
    /// The drafts with text only, newest first.
    pub list: Rc<dyn Fn(&App) -> Vec<StashedText>>,
    /// Takes the draft `id` out, stashing the given text in its place; its text, if it is still there.
    #[allow(clippy::type_complexity)]
    pub take: Rc<dyn Fn(&str, String, &mut App) -> Option<String>>,
    pub drop: Rc<dyn Fn(&str, &mut App)>,
}

impl BotPage {
    fn stash_links(&self) -> Option<StashLinks> {
        self.composer_links.as_ref().map(|links| links.stash.clone())
    }

    /// Brings `id` back into the box; what the box held takes its place in the stash.
    fn bring_back(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(links) = self.stash_links() else {
            return;
        };
        let here = self.draft(cx);
        if let Some(text) = (links.take)(id, here, cx)
            && let Some(composer) = &self.composer
        {
            composer.input.update(cx, |input, cx| input.set_value(text, window, cx));
            composer.input.focus_handle(cx).focus(window, cx);
        }
        self.stash_open = false;
        cx.notify();
    }

    fn drop_stashed(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(links) = self.stash_links() {
            (links.drop)(id, cx);
        }
        cx.notify();
    }

    /// The stash button, shown once a draft the bot can take is stashed, and its menu over it.
    pub(super) fn render_stash(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let links = self.stash_links()?;
        let list = (links.list)(cx);
        if list.is_empty() {
            return None;
        }
        let open = self.stash_open;
        let button = stash_button("bot-stash", list.len(), false, palette)
            .map(|button| {
                if open {
                    button.aria_label("Stashed drafts")
                } else {
                    button.tip_icon("Stashed drafts")
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.stash_open = !this.stash_open;
                cx.notify();
            }));
        let menu = crate::motion::presence("bot-stash-menu", open, cx).map(|phase| {
            let mut menu = menu_box("bot-stash-menu", 320., palette)
                .max_h(px(320.))
                .text_size(px(13.))
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.stash_open = false;
                    cx.notify();
                }))
                .child(menu_label("Stashed drafts", palette));
            for (ix, entry) in list.into_iter().enumerate() {
                let id = entry.id.clone();
                let delete = entry.id;
                menu = menu.child(stash_row(
                    ix,
                    entry.look,
                    cx.listener(move |this, _, window, cx| this.bring_back(&id, window, cx)),
                    cx.listener(move |this, _, _, cx| this.drop_stashed(&delete, cx)),
                    palette,
                ));
            }
            div().absolute().top_0().left_0().child(
                deferred(
                    anchored()
                        .anchor(Anchor::BottomLeft)
                        .offset(point(px(0.), px(-8.)))
                        .snap_to_window_with_margin(px(12.))
                        .child(phase.menu("bot-stash-menu", 4., menu)),
                )
                .with_priority(1),
            )
        });
        Some(div().relative().child(button).children(menu).into_any_element())
    }
}

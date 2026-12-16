//! The messages that wait for the bot, over its message box: the session's "On queue" rows (`dock_parts.rs`), each with
//! Edit and X. A message leaves for the chat once the bot can take it. While a pause holds them, a line says what ends
//! it. Gateway starts them in order, so a row has no grip and no "Send now".

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::RunCard;
use nexus_desktop_code_view::dock_parts::{ON_QUEUE_CAP, ON_QUEUE_LINE, on_queue_row, on_queue_words};
use nexus_desktop_models::bots_run_state::{Place, hold_line};
use nexus_desktop_ui::buttons::small_icon_button;
use nexus_desktop_ui::composer_parts::composer_tray;
use nexus_desktop_ui::dock_pieces::{QUEUE_OPEN_EXTRA, queue_actions, queue_line, queue_opens};

use super::BotPage;
use crate::motion;
use crate::palette::Palette;

/// The row of a run no person's message started.
const TRIGGERED: &str = "A trigger's run";

impl BotPage {
    /// The runs whose message waits on the box, oldest first.
    pub(super) fn queued(&self, cx: &App) -> Vec<RunCard> {
        let Some(chat) = self.bots.read(cx).chat(&self.id).ready() else {
            return Vec::new();
        };
        chat.cards
            .iter()
            .rev()
            .filter(|card| {
                self.standing(card, cx)
                    .is_some_and(|standing| standing.place == Place::Queue)
            })
            .cloned()
            .collect()
    }

    /// The tray over the message box, open while something waits in it.
    pub(super) fn render_queue(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let queued = self.queued(cx);
        let shown = !queued.is_empty();
        let hold = self.bots.read(cx).bot(&self.id).and_then(hold_line).map(|line| {
            h(ON_QUEUE_LINE)
                .debug_selector(|| "bot-queue-hold".into())
                .text_size(px(13.))
                .text_color(palette.foreground)
                .child(line)
        });
        let open = self.queue_hovered.clone();
        let any_open = queued
            .iter()
            .any(|card| open.as_ref() == Some(&card.run.id) && card.message.as_deref().is_some_and(queue_opens));
        let rows: Vec<AnyElement> = queued
            .into_iter()
            .map(|card| self.queue_row(card, open.as_deref(), palette, cx))
            .collect();
        let tray = composer_tray(false, palette).child(
            div()
                .debug_selector(|| "bot-queue".into())
                .mx(px(12.))
                .pt(px(8.))
                .pb(px(4.))
                .children(hold)
                .child(
                    div()
                        .id("bot-queue-rows")
                        .w_full()
                        .max_h(px(ON_QUEUE_CAP + if any_open { QUEUE_OPEN_EXTRA } else { 0. }))
                        .overflow_y_scroll()
                        .children(rows),
                ),
        );
        motion::reveal("bot-queue-tray", shown, shown.then(|| tray.into_any_element()))
    }

    fn queue_row(&self, card: RunCard, open: Option<&str>, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let bots = self.bots.read(cx);
        let (offered, busy) = (bots.takes_back(), bots.taking_back(&card.run.id));
        let id = card.run.id.clone();
        let text = card.message.clone();
        let words = text.as_deref().unwrap_or(TRIGGERED);
        let opened = open == Some(id.as_str()) && text.as_deref().is_some_and(queue_opens);
        let action = |name: &str, icon: Lucide, tip: &'static str, edit: bool, cx: &mut Context<Self>| {
            let selector = format!("{name}-{id}");
            let run = id.clone();
            small_icon_button(SharedString::from(selector.clone()), icon, palette)
                .debug_selector(move || selector.clone())
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        let id = this.id.clone();
                        this.bots.update(cx, |bots, cx| bots.take_back(&id, &run, edit, cx));
                    }))
                })
        };
        let actions = offered.then(|| {
            queue_actions(ON_QUEUE_LINE)
                .when(text.is_some(), |actions| {
                    actions.child(action("bot-queue-edit", Lucide::Pencil, "Edit", true, cx))
                })
                .child(action("bot-queue-take-back", Lucide::X, "Take back", false, cx))
        });
        let hovered = id.clone();
        on_queue_row(
            SharedString::from(format!("bot-queue-row-{id}")),
            on_queue_words(queue_line(words), words, opened, palette),
            None,
            palette,
        )
        .debug_selector(move || format!("bot-queue-row-{id}"))
        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.queue_hovered = Some(hovered.clone());
            } else if this.queue_hovered.as_ref() == Some(&hovered) {
                this.queue_hovered = None;
            }
            cx.notify();
        }))
        .when(busy, |row| row.opacity(0.5))
        .children(actions)
        .into_any_element()
    }
}

/// A line `height` px high.
fn h(height: f32) -> Div {
    div().h(px(height)).flex().items_center()
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;

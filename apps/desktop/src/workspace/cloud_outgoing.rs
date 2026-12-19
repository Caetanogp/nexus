//! The queue rows of messages on their way to another machine, and the line under one the machine refused. The outbox
//! they come from is `nexus_desktop_sessions::outgoing`; these are its tests through the view.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Window, div, px};

pub(super) use nexus_desktop_sessions::outgoing::Place;

use crate::i18n::tr;
use crate::palette::Palette;
use crate::ui::card_buttons::text_button;

/// What the one-check receipt of a message on its way says, and its tooltip.
pub(super) const WAITING_WORDS: &str = "Waiting for the machine";
pub(super) const NOT_READ_YET: &str = "The machine is starting. The message goes to the session once it is up.";

/// What a message the machine refused says under it.
pub(super) const NOT_SENT: &str = "Not sent";

/// The line under a message the machine refused (`outgoing::Refused`): "Not sent" and why, then Try again and Edit,
/// which puts it back in the composer.
pub(super) fn refused_line(
    ix: usize,
    error: &str,
    palette: Palette,
    retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    edit: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .id(("refused-line", ix))
        .debug_selector(move || format!("refused-line-{ix}"))
        .flex_wrap()
        .justify_end()
        .gap(px(8.))
        .text_size(px(12.))
        .child(
            h_flex()
                .gap(px(4.))
                .text_color(palette.destructive)
                .child(
                    Icon::new(Lucide::CircleAlert)
                        .size(px(12.))
                        .text_color(palette.destructive),
                )
                .child(tr(NOT_SENT)),
        )
        .child(div().text_color(palette.faint).child(error.to_string()))
        .child(
            text_button(("refused-retry", ix), tr("Try again"), false, palette)
                .debug_selector(move || format!("refused-retry-{ix}"))
                .on_click(retry),
        )
        .child(
            text_button(("refused-edit", ix), tr("Edit"), false, palette)
                .debug_selector(move || format!("refused-edit-{ix}"))
                .on_click(edit),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "cloud_outgoing_tests.rs"]
mod view_tests;

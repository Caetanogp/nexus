//! The Overview's Commands section body: the commands still running in the session, whoever started them. Past
//! `model::COMMANDS_SHOWN` the rest fold under "N more commands", as Side chats fold under "All side chats", so a
//! session with many dev servers and watchers keeps its pull request and facts in view. The head is the section's
//! (`sections.rs`); the rows and the toggle's handler come from `rows.rs`; this file only lays them out.
use super::*;
use crate::palette::Palette;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;

/// The `rows` shown, then the toggle when `fold` holds the number of hidden commands. `show_all` is whether the person
/// unfolded the list.
pub(super) fn command_rows(
    rows: Vec<AnyElement>,
    fold: Option<usize>,
    show_all: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    p: Palette,
) -> AnyElement {
    let mut section = v_flex()
        .id("background-commands")
        .debug_selector(|| "background-commands".into())
        .w_full()
        .min_w(px(0.))
        .children(rows);
    if let Some(hidden) = fold {
        section = section.child(
            h_flex()
                .id("all-background-commands")
                .debug_selector(|| "all-background-commands".into())
                .h(px(28.))
                .pl(px(8. + 14. + 10.))
                .rounded(px(8.))
                .text_size(px(12.))
                .text_color(p.faint)
                .cursor_pointer()
                .hover(|style| style.text_color(p.foreground))
                .child(if show_all {
                    "Fewer commands".to_string()
                } else {
                    format!("{} more {}", hidden, plural(hidden))
                })
                .on_click(on_toggle),
        );
    }
    section.into_any_element()
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "command" } else { "commands" }
}

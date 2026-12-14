//! The sidebar's Bots group (canvas 01 "Sidebar and identity"), with `NEXUS_UI_BOTS` on and bots on for the sign-in.
//! Bots is the first group under the places, above the projects: the person's own bots, then company bots, one flat
//! list, each with its Facets mark and the shared state marks. Company bots carry a small building glyph. Six rows,
//! then "All bots" with the count. With no bots, one quiet "Make a bot" row, so the group never vanishes. Nexus keeps
//! the Assistant's row at the top and is not listed again here.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotOwnerKind};
use nexus_desktop_ui::facet::{Look, facet};

use super::glyph;
use super::sidebar::{ROW, ROW_TEXT, Sidebar, SidebarEvent, group_head, state_slot, status_mark};
use crate::code::Status;
use crate::models::bots::Bots;
use crate::models::bots_rows::Status as BotStatus;
use crate::palette::Palette;

/// The bots group, while the window shows bots ([`super::Workspace::bots_shown`]); None otherwise, and nothing is
/// drawn or asked.
pub(super) fn group(
    bots: &Entity<Bots>,
    selected: Option<&str>,
    sb: &Sidebar,
    palette: Palette,
    cx: &App,
) -> Option<AnyElement> {
    let model = bots.read(cx);
    model.org()?;
    let rows = model.sidebar();
    let (shown, more) = rows.shown();
    let mut group = div()
        .id("sidebar-bots")
        .debug_selector(|| "sidebar-bots".into())
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(
            group_head("Bots", palette).mt(px(4.)).child(
                div()
                    .id("sidebar-new-bot")
                    .ml_auto()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .child(glyph(Lucide::Plus, palette.faint).size(px(14.)))
                    .on_click(sb.ask(SidebarEvent::NewBot)),
            ),
        );
    if shown.is_empty() {
        // Still reading, or no bots yet: one quiet row says where bots go, and opens New bot.
        group = group.child(make_a_bot(palette).on_click(sb.ask(SidebarEvent::NewBot)));
    }
    for bot in shown {
        let status = model.status(&bot.id).unwrap_or(BotStatus::Idle);
        let picked = selected == Some(bot.id.as_str());
        group =
            group.child(bot_row(bot, status, picked, palette).on_click(sb.ask(SidebarEvent::OpenBot(bot.id.clone()))));
    }
    if more > 0 {
        group = group.child(all_bots(more, palette));
    }
    Some(group.into_any_element())
}

/// The mark a bot row ends with: the session marks for running, needs you and failed; a pause glyph while paused,
/// never the needs-you colour, as paused is not an ask; nothing at rest.
fn trailing(id: &str, status: BotStatus, palette: Palette) -> Option<AnyElement> {
    let mark = match status {
        BotStatus::Idle => return None,
        BotStatus::Running => Status::Running,
        BotStatus::NeedsDecision => Status::NeedsYou,
        BotStatus::Failed => Status::Failed,
        BotStatus::Paused(_) => {
            return Some(
                div()
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(Lucide::Pause, palette.faint).size(px(12.)))
                    .into_any_element(),
            );
        }
    };
    Some(status_mark(&format!("bot-{id}"), mark, palette))
}

/// One bot's row: its mark (turning while it works), its name, and its state.
fn bot_row(bot: &Bot, status: BotStatus, picked: bool, palette: Palette) -> Stateful<Div> {
    let look = Look::of(bot.avatar.as_deref(), &bot.id);
    let mark_color = if picked { palette.foreground } else { palette.icon };
    row_frame(SharedString::from(format!("sidebar-bot-{}", bot.id)), picked, palette)
        .child(facet(
            SharedString::from(format!("sidebar-bot-mark-{}", bot.id)),
            look,
            16.,
            mark_color,
            status == BotStatus::Running,
        ))
        .child(div().flex_1().min_w(px(0.)).truncate().child(bot.name.clone()))
        .when(bot.owner_kind == BotOwnerKind::Company, |row| {
            row.child(glyph(Lucide::Building2, palette.faint).size(px(12.)))
        })
        .child(state_slot(trailing(&bot.id, status, palette)))
}

/// "Make a bot", quiet: the group's one row while there are no bots.
fn make_a_bot(palette: Palette) -> Stateful<Div> {
    row_frame("sidebar-make-a-bot", false, palette)
        .text_color(palette.faint)
        .child(glyph(Lucide::CirclePlus, palette.faint).size(px(16.)))
        .child(div().flex_1().child("Make a bot"))
}

/// "All bots" and how many more there are, after six rows.
fn all_bots(more: usize, palette: Palette) -> Stateful<Div> {
    row_frame("sidebar-all-bots", false, palette)
        .text_color(palette.faint)
        .child(glyph(Lucide::Ellipsis, palette.faint).size(px(16.)))
        .child(div().flex_1().child("All bots"))
        .child(div().text_size(px(11.5)).child(more.to_string()))
}

/// A sidebar row's frame, as the places' rows: 32px, the row text, a fill under the pointer, filled when picked.
fn row_frame(id: impl Into<ElementId>, picked: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(ROW))
        .px(px(8.))
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(ROW_TEXT))
        .cursor_pointer()
        .relative()
        .when(picked, |row| row.bg(palette.selected).text_color(palette.foreground))
        .when(!picked, |row| {
            row.text_color(palette.secondary)
                .child(crate::motion::hover_fill("hover", palette.hover, 8.))
        })
        .hover(move |style| style.text_color(palette.foreground))
        .active(|style| style.opacity(0.85))
}

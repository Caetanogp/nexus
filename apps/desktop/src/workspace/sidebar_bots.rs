//! The sidebar's Bots group (canvas 01 "Sidebar and identity"), with `NEXUS_UI_BOTS` on and bots on for the sign-in.
//! Bots is the first group under the places, above the projects: the person's own bots, then company bots, one flat
//! list, each with its Facets mark and the shared state marks. Company bots carry a small building glyph. Six rows,
//! then "All bots" with the count. With no bots, one quiet "Make a bot" row, so the group never vanishes. Nexus is
//! not listed: while this group shows, the Assistant has no row in the sidebar, and its shortcut and the palette
//! open it.

use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotOwnerKind};
use nexus_desktop_ui::facet::{Look, facet};

use super::folder_motion::Transition;
use super::row_exit;
use super::sidebar::{ROW, ROW_TEXT, Sidebar, SidebarEvent, group_head, loudest, state_slot, status_mark};
use super::sidebar_bot_menu::BotMenu;
use super::{Workspace, glyph};
use crate::code::Status;
use crate::models::bots::Bots;
use crate::models::bots_rows::Status as BotStatus;
use crate::palette::Palette;

/// The group's id among the sidebar's folded sections (`Sidebar::folded_sections`), so its fold moves and is kept as
/// theirs. A section's id is `s` and hex digits (`ProjectGroups::add_section`) or `DEFAULT_SECTION`, never this one.
pub(super) const FOLD: &str = "bots";
/// The gap over each row.
const GAP: f32 = 1.;

/// The bots group, while the window shows bots ([`super::Workspace::bots_shown`]); None otherwise, and nothing is
/// drawn or asked. Its head folds it as a section's does (`Sidebar::fold_section`), and while folded shows its bots'
/// loudest state.
pub(super) fn group(
    ws: &Workspace,
    bots: &Entity<Bots>,
    selected: Option<&str>,
    sb: &Sidebar,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let model = bots.read(cx);
    model.org()?;
    let rows = model.sidebar();
    let (shown, more) = rows.shown();
    // Each row's bot and state, held apart from the model so the rows can take the window's listeners.
    let shown: Vec<(Bot, BotStatus)> = shown
        .iter()
        .map(|bot| ((*bot).clone(), model.status(&bot.id).unwrap_or(BotStatus::Idle)))
        .collect();
    let folded = sb.folded_sections.contains(FOLD);
    let expansion = sb
        .section_fold_motion
        .get(FOLD)
        .copied()
        .unwrap_or_else(|| Transition::settled(if folded { 0. } else { 1. }));
    // A folded group hides its rows' marks: its head shows the loudest, so work and a wait stay in sight.
    let hidden_state = folded
        .then(|| {
            loudest(
                rows.bots
                    .iter()
                    .filter_map(|bot| session_status(model.status(&bot.id)?)),
            )
        })
        .flatten();
    // While the group folds, its moving marks are clipped and faded with their rows, not drawn over the list.
    let drawn: Vec<AnyElement> = super::sidebar_marks::in_place_while(expansion.moving(), || {
        if !expansion.visible() {
            return Vec::new();
        }
        let mut drawn = Vec::new();
        if shown.is_empty() {
            // Still reading, or no bots yet: one quiet row says where bots go, and opens New bot.
            let row = make_a_bot(palette).on_click(sb.ask(SidebarEvent::NewBot));
            drawn.push(row.into_any_element());
        }
        for (bot, status) in &shown {
            let picked = selected == Some(bot.id.as_str());
            drawn.push(menu_row(ws, bot, *status, picked, sb, palette, window, cx));
        }
        if more > 0 {
            drawn.push(all_bots(more, palette).into_any_element());
        }
        drawn
    });
    // Every row is one height, so the group folds from its real height; a deleted bot's row folds away first.
    let now = Instant::now();
    let others = drawn.len().saturating_sub(shown.len());
    let height = (ROW + GAP) * others as f32
        + GAP * shown.len() as f32
        + sb.row_exits.height(
            shown.iter().map(|(bot, _)| (bot.id.as_str(), ROW)),
            now,
            cx.reduce_motion(),
        );
    let contents = div()
        .flex()
        .flex_col()
        .flex_none()
        .pt(px(GAP))
        .gap(px(GAP))
        .children(drawn);
    let body = expansion.draw(
        div().flex_none().child(contents),
        "sidebar-bots-rows".into(),
        move |frame, value| {
            frame
                .when(value < 1., |frame| frame.h(px(height * value)).overflow_hidden())
                .opacity(value)
        },
    );
    Some(
        div()
            .id("sidebar-bots")
            .debug_selector(|| "sidebar-bots".into())
            .flex()
            .flex_col()
            .child(head(hidden_state, sb, palette))
            .child(body)
            .into_any_element(),
    )
}

/// The group's head: its name, the loudest state of the rows it folded away, and "+". A click elsewhere on it folds the
/// group or opens it, as a section's head does.
fn head(hidden_state: Option<Status>, sb: &Sidebar, palette: Palette) -> Stateful<Div> {
    group_head("Bots", palette)
        .mt(px(4.))
        .id("sidebar-bots-head")
        .debug_selector(|| "sidebar-bots-head".into())
        .gap(px(8.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .on_click(sb.on(|sb, _, _, cx| {
            cx.emit(SidebarEvent::ProjectHeadClicked);
            let folded = sb.folded_sections.contains(FOLD);
            sb.fold_section(FOLD, !folded, cx);
        }))
        .child(div().flex_1())
        .children(hidden_state.map(|state| status_mark("bots-folded", state, palette)))
        .child(
            div()
                .id("sidebar-new-bot")
                .debug_selector(|| "sidebar-new-bot".into())
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .child(glyph(Lucide::Plus, palette.faint).size(px(14.)))
                // Its click makes a bot, and does not fold the group under it.
                .on_click(sb.on(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(SidebarEvent::NewBot);
                })),
        )
}

/// The session state a bot's state is drawn as; None at rest and while paused, which is not an ask.
fn session_status(status: BotStatus) -> Option<Status> {
    match status {
        BotStatus::Idle | BotStatus::Paused(_) => None,
        BotStatus::Running => Some(Status::Running),
        BotStatus::NeedsDecision => Some(Status::NeedsYou),
        BotStatus::Failed => Some(Status::Failed),
    }
}

/// The mark a bot row ends with: the session marks for running, needs you and failed; a pause glyph while paused,
/// never the needs-you colour, as paused is not an ask; nothing at rest.
fn trailing(id: &str, status: BotStatus, palette: Palette) -> Option<AnyElement> {
    if let BotStatus::Paused(_) = status {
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
    Some(status_mark(&format!("bot-{id}"), session_status(status)?, palette))
}

/// One bot's row with its "…" menu (`sidebar_bot_menu.rs`): the name field while it is renamed, else the row, whose
/// "…" takes the state's place on hover, opened by a click on "…" or a right-click. A deleted bot's row fades and
/// folds (`row_exit.rs`).
#[allow(clippy::too_many_arguments)]
fn menu_row(
    ws: &Workspace,
    bot: &Bot,
    status: BotStatus,
    picked: bool,
    sb: &Sidebar,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    if let Some(field) = BotMenu::bot_rename_row(ws, &bot.id, palette, cx) {
        return field;
    }
    let group = SharedString::from(format!("sidebar-bot-row-{}", bot.id));
    let mark = state_slot(trailing(&bot.id, status, palette)).into_any_element();
    let tail = BotMenu::bot_row_tail(ws, bot, group.clone(), mark, palette, cx);
    let row = bot_row(bot, status, picked, palette)
        .group(group)
        .child(tail)
        .on_click(sb.ask(SidebarEvent::OpenBot(bot.id.clone())))
        .on_mouse_down(MouseButton::Right, BotMenu::open_bot_menu_listener(&bot.id, cx))
        .children(BotMenu::render_bot_menu(ws, bot, palette, cx))
        .into_any_element();
    match sb.row_exits.frame(&bot.id, Instant::now(), cx.reduce_motion()) {
        Some(frame) => row_exit::draw(row, &bot.id, ROW, frame, palette, window),
        None => row,
    }
}

/// One bot's row: its mark (turning while it works), its name, and its company glyph. Its tail is the caller's.
fn bot_row(bot: &Bot, status: BotStatus, picked: bool, palette: Palette) -> Stateful<Div> {
    let look = Look::of(bot.avatar.as_deref(), &bot.id);
    let mark_color = if picked { palette.foreground } else { palette.icon };
    let selector = format!("sidebar-bot-{}", bot.id);
    row_frame(SharedString::from(selector.clone()), picked, palette)
        .debug_selector(move || selector)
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

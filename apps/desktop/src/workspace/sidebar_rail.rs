//! The sidebar's new design (Settings › Appearance › New design, `paths::new_design`). The card keeps its place and
//! its glass; inside it a rail of tabs runs down the left edge, with a hairline between it and the list of the tab
//! picked. Work holds the projects and sections (`sidebar_rail_work.rs`); Chat holds the chats; Inbox and Artifacts
//! list their pages' views and open them; Board has nothing to list yet. The tabs and their rules are the sidebar
//! crate's (`rail.rs`). With the setting off, none of this draws: `render_sidebar_panel` keeps today's sidebar.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sidebar::rail::{self, RailTab};

use super::{Sidebar, SidebarEvent, count, place_row};
use crate::i18n::tr;
use crate::inbox::Filter;
use crate::library::Tab;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use crate::workspace::{View, Workspace, glyph, initials};

/// The rail's width, its hairline included.
pub(super) const RAIL: f32 = 52.;
/// A rail button's side and corner.
const BUTTON: f32 = 36.;
const BUTTON_RADIUS: f32 = 8.;
/// The avatar at the rail's foot.
const AVATAR: f32 = 28.;

/// The whole panel in the new design: the rail, the hairline, and the list of the tab that shows.
pub(super) fn panel(
    ws: &Workspace,
    sb: &Sidebar,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let account = ws.account_gateway().is_some();
    let showing = rail::showing(sb.rail, account);
    let list = match showing {
        RailTab::Work => super::rail_work::list(ws, sb, palette, window, cx),
        RailTab::Chat => chat_list(ws, sb, palette, cx),
        RailTab::Inbox => inbox_list(ws, palette, cx),
        RailTab::Board => board_list(palette),
        RailTab::Artifacts => artifacts_list(ws, palette, cx),
    };
    let selecting = ws.selecting(sb);
    h_flex()
        .id("sidebar-rail-panel")
        .debug_selector(|| "sidebar-rail-panel".into())
        .w(px(ws.sidebar_width()))
        .h_full()
        .items_stretch()
        .child(rail_column(ws, sb, showing, account, palette, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                // The organization and its switcher stay at the top, as in today's sidebar: the rail has no room for a
                // name, and the person must still change organization.
                .child(ws.render_org(palette, cx))
                .child(list)
                .children(ws.render_bulk_bar(sb, palette, cx))
                .children(account.then(|| ws.render_cloud_strip(palette, cx)).flatten())
                // In select mode the bar takes the footer's place, as in today's sidebar.
                .children(
                    (!selecting && account)
                        .then(|| ws.render_sidebar_team(palette, cx))
                        .flatten(),
                )
                .children(
                    (!selecting && account)
                        .then(|| ws.render_setup_checklist(palette, cx))
                        .flatten(),
                )
                .children((!selecting).then(|| ws.render_sidebar_awake(palette, cx)).flatten()),
        )
        // The pointer on the card holds the session rows (`sidebar_hold.rs`).
        .relative()
        .child(sb.hold.watch(sb.this()))
        .into_any_element()
}

/// The rail: New session, the tabs, and the person at its foot.
fn rail_column(
    ws: &Workspace,
    sb: &Sidebar,
    showing: RailTab,
    account: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let new_session = rail_button(
        "rail-new-session",
        gpui_kit::assets::IconName::SquarePen,
        false,
        palette,
    )
    .tip_icon_keys(tr("New session"), super::NEW_HINT)
    .on_click(sb.ask(SidebarEvent::NewSession));
    let tabs = rail::shown(account).into_iter().map(|tab| {
        let id = SharedString::from(format!("rail-{}", tab.label().to_lowercase()));
        let dot = tab == RailTab::Inbox && ws.inbox_state.unread > 0;
        rail_button(id, tab.icon(), tab == showing, palette)
            .tip_icon(tr(tab.label()))
            .when(dot, |button| button.child(unread_dot(palette)))
            .on_click(sb.on(move |sb, _: &ClickEvent, _, cx| sb.pick_rail(tab, cx)))
    });
    v_flex()
        .id("sidebar-rail")
        .debug_selector(|| "sidebar-rail".into())
        .w(px(RAIL))
        .flex_none()
        .h_full()
        .items_center()
        .gap(px(4.))
        .pt(px(4.))
        .pb(px(10.))
        .border_r_1()
        .border_color(palette.border)
        .child(new_session)
        .children(tabs)
        .child(div().flex_1())
        // Settings, as today's gear beside the person: signed out, the account menu has no Settings.
        .child(
            rail_button("rail-settings", gpui_kit::assets::IconName::Settings, false, palette)
                .tip_icon(tr("Settings"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_settings(super::SettingsSection::Appearance, window, cx)
                })),
        )
        .child(avatar(ws, palette, cx))
}

/// A 36px rail button with its icon, filled while it is the tab that shows.
fn rail_button(
    id: impl Into<ElementId>,
    icon: gpui_kit::assets::IconName,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .size(px(BUTTON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(BUTTON_RADIUS))
        .cursor_pointer()
        .when(selected, |button| button.bg(palette.selected))
        .when(!selected, |button| button.hover(|style| style.bg(palette.hover)))
        .active(|style| style.opacity(0.85))
        .child(glyph(icon, if selected { palette.foreground } else { palette.icon }).size(px(18.)))
}

/// The dot on a tab with unread items.
fn unread_dot(palette: Palette) -> impl IntoElement {
    div()
        .absolute()
        .top(px(5.))
        .right(px(5.))
        .size(px(7.))
        .rounded_full()
        .bg(palette.status_info)
}

/// The person's initials at the rail's foot; a click opens the account menu, as today's person row does.
fn avatar(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let name: SharedString = ws
        .org_scope
        .account(cx)
        .map(|account| account.name.clone().into())
        .unwrap_or_else(|| "Not signed in".into());
    let open = ws.overlay.person_menu();
    div()
        .relative()
        .child(
            div()
                .id("rail-person")
                .debug_selector(|| "rail-person".into())
                .size(px(AVATAR))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.selected)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .tip_icon(name.clone())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_overlay(Overlay::PersonMenu);
                    cx.notify();
                }))
                .child(initials(&name)),
        )
        // Over the avatar, as today's person row opens it (`render_person`).
        .when_some(crate::motion::presence("person-menu", open, cx), |foot, phase| {
            let menu = phase.menu("person-menu", 4., ws.render_person_menu(palette, cx));
            foot.child(
                div().absolute().top_0().left_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomLeft)
                            .offset(point(px(0.), px(-6.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )
                    .with_priority(1),
                ),
            )
        })
}

/// A list's head: its name, and what the caller puts at its end.
pub(super) fn list_head(title: SharedString) -> Div {
    h_flex().h(px(32.)).pl(px(10.)).pr(px(4.)).mb(px(6.)).gap(px(4.)).child(
        div()
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    )
}

/// A list with nothing to show yet: one quiet line under its head.
fn empty(text: SharedString, palette: Palette) -> impl IntoElement {
    div()
        .px(px(10.))
        .py(px(6.))
        .text_size(px(12.5))
        .text_color(palette.faint)
        .child(text)
}

/// The column a tab's list fills.
fn column(id: &'static str) -> Stateful<Div> {
    v_flex()
        .id(id)
        .debug_selector(move || id.into())
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .pt(px(2.))
        .px(px(8.))
        .pb(px(8.))
}

/// Chat: every chat, newest first, as the default section listed them in today's sidebar.
fn chat_list(ws: &Workspace, sb: &Sidebar, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let now = crate::code::now_ms();
    let mut chats = ws.chat_sessions.rows(cx).to_vec();
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.at_ms.unwrap_or(i64::MIN)));
    let rows: Vec<AnyElement> = chats
        .iter()
        .map(|chat| ws.render_chat_row(sb, chat, false, false, now, palette, cx))
        .collect();
    let list = column("rail-chat-list").child(list_head(tr("Chat")));
    if rows.is_empty() {
        let line = if ws.account_gateway().is_some() {
            tr("No chats yet.")
        } else {
            tr("Sign in to chat.")
        };
        return list.child(empty(line, palette)).into_any_element();
    }
    list.children(rows).into_any_element()
}

/// Inbox: its three views. A click shows that view on the Inbox page.
fn inbox_list(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let on_page = matches!(ws.view, View::Inbox);
    let rows = Filter::ALL.into_iter().map(|filter| {
        let id: &'static str = match filter {
            Filter::All => "rail-inbox-all",
            Filter::Needs => "rail-inbox-needs",
            Filter::Unread => "rail-inbox-unread",
        };
        let icon = match filter {
            Filter::All => gpui_kit::assets::IconName::Inbox,
            Filter::Needs => gpui_kit::assets::IconName::BellDot,
            Filter::Unread => gpui_kit::assets::IconName::Mail,
        };
        let unread = ws.inbox_state.unread;
        place_row(
            id,
            icon,
            tr(filter.label()),
            on_page && ws.inbox_state.filter == filter,
            palette,
        )
        .when(filter == Filter::Unread && unread > 0, |row| {
            row.child(count(unread, palette))
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_inbox_filter(filter, cx);
            this.open_inbox(window, cx);
        }))
    });
    column("rail-inbox-list")
        .child(list_head(tr("Inbox")))
        .children(rows)
        .into_any_element()
}

/// Board: the app has no boards yet, so the tab says so.
fn board_list(palette: Palette) -> AnyElement {
    column("rail-board-list")
        .child(list_head(tr("Board")))
        .child(empty(tr("No boards yet."), palette))
        .into_any_element()
}

/// Artifacts: the Library's tabs. A click shows that tab on the Artifacts page.
fn artifacts_list(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    let on_page = matches!(ws.view, View::Library);
    let rows = Tab::ALL.into_iter().map(|tab| {
        let (id, icon): (&'static str, gpui_kit::assets::IconName) = match tab {
            Tab::All => ("rail-artifacts-all", gpui_kit::assets::IconName::FileText),
            Tab::Pages => ("rail-artifacts-pages", gpui_kit::assets::IconName::FilePen),
            Tab::With => ("rail-artifacts-with", gpui_kit::assets::IconName::Inbox),
            Tab::By => ("rail-artifacts-by", gpui_kit::assets::IconName::Send),
        };
        place_row(id, icon, tr(tab.label()), on_page && ws.library.tab == tab, palette).on_click(cx.listener(
            move |this, _, window, cx| {
                this.library.tab = tab;
                this.open_library(window, cx);
            },
        ))
    });
    column("rail-artifacts-list")
        .child(list_head(tr("Artifacts")))
        .children(rows)
        .into_any_element()
}

/// Whether a rail tab's list shows now; for tests.
#[cfg(test)]
pub(super) fn showing(ws: &Workspace, cx: &App) -> RailTab {
    rail::showing(ws.sidebar.state(cx).rail, ws.account_gateway().is_some())
}

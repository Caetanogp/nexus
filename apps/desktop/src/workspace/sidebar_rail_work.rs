//! The new design's Work list (`sidebar_rail.rs`): its head with search and "+", Nexus, Needs you, the bots, then one
//! list of sections and projects (`render_projects`), each folding, with the snoozed and settled sessions after them.
//! Archived sits apart at the list's foot, where it stays however far the list scrolls. Chats are not here: they are
//! the Chat tab's.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Sidebar, SidebarEvent, count, menu_row, place_row, place_row_with, shortcut_hint, small_button};
use crate::code::Status;
use crate::i18n::tr;
use crate::inbox::Filter;
use crate::palette::Palette;
use crate::ui::tooltip::Tip as _;
use crate::workspace::MenuTrigger;
use crate::workspace::overlay::{Overlay, OverlaySlot};
use crate::workspace::{View, Workspace};

/// Archived's tallest while open: its rows scroll inside it, so the list above keeps its room.
const ARCHIVED_MAX: f32 = 240.;

/// The Work tab's list.
pub(super) fn list(
    ws: &Workspace,
    sb: &Sidebar,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let filtering = ws.filtering(sb);
    let selecting = ws.selecting(sb);
    let rows = v_flex()
        .id("rail-work-list")
        .debug_selector(|| "rail-work-list".into())
        .track_scroll(&sb.filter.scroll)
        // A dragged session near the list's edge scrolls it (`session_drag_edge.rs`).
        .on_drag_move(sb.on(
            |sb, event: &DragMoveEvent<crate::workspace::session_drag::SessionDrag>, _, cx| {
                sb.drag_near_edge(event.event.position, event.bounds, cx);
            },
        ))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .px(px(8.))
        .pb(px(8.))
        // Its moving marks are drawn over the sidebar, not in this list (`sidebar_marks.rs`).
        .children(sb.marks.clone().collect(|| {
            let mut groups: Vec<AnyElement> = Vec::new();
            if !filtering {
                groups.extend(places(ws, sb, selecting, palette, cx));
            }
            if !filtering && let Some(bots) = ws.org_scope.bots.as_ref() {
                let open = match &ws.view {
                    View::Bot(page) => Some(page.read(cx).id().to_string()),
                    _ => None,
                };
                groups.extend(crate::workspace::sidebar_bots::group(
                    ws,
                    bots,
                    open.as_deref(),
                    sb,
                    palette,
                    window,
                    cx,
                ));
            }
            // Sections and projects, one list; a session filed in a section shows only there.
            groups.push(ws.render_projects(sb, palette, window, cx).into_any_element());
            if !filtering {
                let now = crate::code::now_ms();
                groups.push(ws.render_aside_groups(sb, now, palette, window, cx).into_any_element());
            }
            groups.extend(
                ws.render_message_hits(sb, palette, cx)
                    .map(IntoElement::into_any_element),
            );
            if ws.account_gateway().is_some() {
                groups.extend(ws.render_following(palette, cx).map(IntoElement::into_any_element));
            }
            groups
        }));
    let archived = (!filtering).then(|| {
        div()
            .id("rail-archived")
            .debug_selector(|| "rail-archived".into())
            .flex_none()
            .max_h(px(ARCHIVED_MAX))
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(4.))
            .children(
                sb.marks
                    .clone()
                    .collect(|| vec![ws.render_archived(sb, palette, window, cx).into_any_element()]),
            )
    });
    v_flex()
        .flex_1()
        .min_h(px(0.))
        .pt(px(2.))
        .child(div().px(px(8.)).child(head(ws, palette, cx)))
        .children(ws.render_select_head(sb, palette, cx))
        .children(ws.render_filter_field(sb, palette, cx))
        .child(rows)
        .children(archived)
        .into_any_element()
}

/// Nexus (the Assistant, with an agent API and no Bots group) and Needs you, over the bots.
fn places(
    ws: &Workspace,
    sb: &Sidebar,
    selecting: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    if ws.assistant_available() && !ws.bots_shown(cx) {
        let row = ws.assistant.row;
        rows.push(
            place_row_with(
                "your-agent",
                super::assistant_mark(row.thinking, palette),
                tr("Nexus"),
                matches!(ws.view, View::Page(crate::pages::PageId::Agent)),
                palette,
            )
            .child(super::assistant_state(row, ws.assistant.paused, palette))
            .on_click(sb.ask(SidebarEvent::OpenAssistant))
            .into_any_element(),
        );
    }
    if ws.account_gateway().is_some() {
        let waiting = needs_you(ws);
        let on_page = matches!(ws.view, View::Inbox) && ws.inbox_state.filter == Filter::Needs;
        rows.push(
            place_row("rail-needs-you", Lucide::BellDot, tr("Needs you"), on_page, palette)
                .when(waiting > 0, |row| row.child(count(waiting, palette)))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.set_inbox_filter(Filter::Needs, cx);
                    this.open_inbox(window, cx);
                }))
                .into_any_element(),
        );
    }
    // In select mode the places can't be picked: they step back (`sidebar_select.rs`).
    vec![
        v_flex()
            .gap(px(1.))
            .children(rows)
            .when(selecting, |places| places.opacity(0.4))
            .into_any_element(),
    ]
}

/// How many of this computer's sessions wait for the person.
fn needs_you(ws: &Workspace) -> usize {
    ws.projects
        .iter()
        .flat_map(|project| &project.sessions)
        .filter(|session| session.status == Status::NeedsYou)
        .count()
}

/// "Work", the search (the palette) and "+".
fn head(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let search = small_button("rail-work-search", Lucide::Search, palette)
        .size(px(26.))
        .tip_icon_keys(tr("Search"), super::SEARCH_HINT)
        .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)));
    super::rail::list_head(tr("Work"))
        .child(search)
        .child(new_button(ws, palette, cx))
}

/// "+" and its menu: New session, then New project, New section and, with bots, New bot. It is the sidebar's add
/// menu (`Overlay::AddGroupMenu`), whose old "+" the new design does not draw.
fn new_button(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let open = ws.overlay.add_group_menu();
    let button = small_button("rail-work-new", Lucide::Plus, palette)
        .size(px(26.))
        .bg(palette.hover)
        .when(open, |button| button.bg(palette.selected))
        .map(|button| {
            if open {
                button.aria_label(tr("New"))
            } else {
                button.tip_icon(tr("New"))
            }
        })
        .menu_trigger(
            open,
            cx,
            |this| this.overlay.add_group_menu(),
            |this, _, cx| {
                this.toggle_overlay(Overlay::AddGroupMenu);
                cx.notify();
            },
        );
    let phase = crate::motion::presence("rail-work-new-menu", open, cx);
    div().relative().child(button).when_some(phase, |anchor, phase| {
        anchor.child(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(30.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(phase.menu("rail-work-new-menu", -4., new_menu(ws, palette, cx))),
            )
            .with_priority(1),
        )
    })
}

fn new_menu(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let close = |this: &mut Workspace| {
        this.overlay.close_add_group_menu();
    };
    let new_session = menu_row("rail-new-session-item", Lucide::SquarePen, tr("New session"), palette)
        .child(div().flex_1())
        .child(shortcut_hint(super::NEW_HINT, palette))
        .on_click(cx.listener(move |this, _, window, cx| {
            close(this);
            this.start_new_session(window, cx);
        }));
    // Signed in, the New project dialog; on this computer alone, a folder.
    let new_project = menu_row("rail-new-project", Lucide::FolderPlus, tr("New project"), palette).on_click(
        cx.listener(move |this, _, window, cx| {
            close(this);
            if this.account_gateway().is_some() {
                this.open_new_project(window, cx);
            } else {
                this.add_project(cx);
            }
        }),
    );
    let new_section = menu_row("rail-new-section", Lucide::LayoutList, tr("New section"), palette).on_click(
        cx.listener(move |this, _, window, cx| {
            close(this);
            this.new_section(None, window, cx);
        }),
    );
    let new_bot = ws.bots_shown(cx).then(|| {
        menu_row("rail-new-bot", Lucide::Hexagon, tr("New bot"), palette).on_click(cx.listener(
            move |this, _, window, cx| {
                close(this);
                this.open_new_bot(window, cx);
            },
        ))
    });
    super::menu_box("rail-new-menu", 240., palette)
        .text_size(px(super::ROW_TEXT))
        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.overlay.close_add_group_menu();
            cx.notify();
        }))
        .child(new_session)
        .child(div().my(px(4.)).h(px(1.)).bg(palette.border))
        .child(new_project)
        .child(new_section)
        .children(new_bot)
}

/// The new design's mark beside a top session filed in a section: its project's letter, 16px, so the person sees
/// where it runs while it shows only in the section. With the setting off, or for a session with no project here, the
/// row stays as it is.
pub(in crate::workspace) fn with_project_letter(
    ws: &Workspace,
    row: AnyElement,
    session: &crate::code::CodeSession,
    depth: usize,
    palette: Palette,
) -> AnyElement {
    if depth > 0 || !crate::paths::new_design() {
        return row;
    }
    let Some(project) = ws
        .projects
        .iter()
        .find(|project| !project.empty_workspace && project.sessions.iter().any(|each| each.id == session.id))
    else {
        return row;
    };
    let Some(letter) = nexus_desktop_sidebar::rail::letter(&project.name) else {
        return row;
    };
    let selector = format!("project-letter-{}", session.id);
    gpui_kit::component::h_flex()
        .w_full()
        .child(
            div()
                .debug_selector(move || selector)
                .flex_none()
                .ml(px(4.))
                .size(px(LETTER))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.hover)
                .text_color(palette.secondary)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(SharedString::from(letter.to_string())),
        )
        .child(div().flex_1().min_w(px(0.)).child(row))
        .into_any_element()
}

/// The project letter's side.
const LETTER: f32 = 16.;

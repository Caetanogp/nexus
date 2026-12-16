//! Select mode through the drawn sidebar: a session's ⋯ menu starts it, a plain click then picks instead of opening,
//! the head and bar show, and Esc leaves in its order. Headless: no credentials or agent processes.

use gpui_kit::{Entity, Keystroke, Modifiers, MouseButton, Task, TestAppContext, VisualTestContext};

use crate::code::{CodeProject, CodeSession};
use crate::workspace::overlay::{Overlay, OverlaySlot as _};
use crate::workspace::session_menu::{MenuPage, SessionMenu};
use crate::workspace::{View, Workspace};

fn session(id: &str, updated_at: i64) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": id, "projectId": "p", "title": format!("Session {id}"), "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": updated_at, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // Menus close with a fade on the wall clock, not the test's: with motion reduced they go at once, so a closing
    // menu never sits over the rows the next click aims at.
    cx.update(|cx| cx.set_reduce_motion(true));
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::Chat;
        workspace.projects = vec![CodeProject {
            id: "p".into(),
            name: "Gateway".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec![],
            machine: None,
            added_at: 0,
            sessions: vec![session("a", 3), session("b", 2), session("c", 1)],
            empty_workspace: false,
        }];
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    // A fresh frame first: select mode's head moves the rows down, and the last frame's bounds would miss them.
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

fn key(cx: &mut VisualTestContext, workspace: &Entity<Workspace>, keys: &'static str) {
    let keystroke = Keystroke::parse(keys).unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_keystroke(&keystroke, window, cx)
    });
    cx.run_until_parked();
}

fn picked(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> Vec<String> {
    workspace.update_in(cx, |workspace, _, cx| {
        let mut ids = workspace.picked_ids(workspace.sidebar.state(cx));
        ids.sort();
        ids
    })
}

fn selecting(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> bool {
    workspace.update_in(cx, |workspace, _, cx| workspace.selecting(workspace.sidebar.state(cx)))
}

/// Opens session `id`'s ⋯ menu, as a right click on its row does.
fn open_menu(cx: &mut VisualTestContext, workspace: &Entity<Workspace>, id: &str) {
    let id = id.to_string();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(Overlay::SessionMenu(SessionMenu {
            id,
            page: MenuPage::Main,
            in_title: false,
        }));
        cx.notify();
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn select_in_a_session_menu_starts_select_mode_and_a_click_then_picks(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    assert!(cx.debug_bounds("select-all").is_none(), "no head out of select mode");
    open_menu(cx, &workspace, "a");
    click(cx, "session-select-a");
    assert!(selecting(cx, &workspace));
    assert_eq!(picked(cx, &workspace), ["a"]);
    assert!(cx.debug_bounds("select-all").is_some(), "the head shows");
    assert!(cx.debug_bounds("bulk-bar").is_some(), "the bar shows");
    workspace.update_in(cx, |workspace, _, _| {
        assert!(workspace.overlay.session_menu().is_none(), "Select closed the menu");
    });
    // A plain click picks the row instead of opening it.
    click(cx, "code-b-title");
    assert_eq!(picked(cx, &workspace), ["a", "b"]);
    workspace.update_in(cx, |workspace, _, _| {
        assert!(matches!(workspace.view, View::Chat), "nothing opened");
    });
    // And lets go of a picked one.
    click(cx, "code-a-title");
    assert_eq!(picked(cx, &workspace), ["b"]);
    // The head's check picks every row shown.
    click(cx, "select-all");
    assert_eq!(picked(cx, &workspace), ["a", "b", "c"]);
    // Done leaves.
    click(cx, "select-done");
    assert!(!selecting(cx, &workspace));
    assert!(cx.debug_bounds("bulk-bar").is_none());
}

#[gpui_kit::test]
fn esc_closes_the_bar_s_menu_then_leaves_select_mode(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    open_menu(cx, &workspace, "b");
    click(cx, "session-select-b");
    let more = cx.debug_bounds("bulk-more").expect("More is drawn").center();
    cx.simulate_mouse_down(more, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(more, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("bulk-delete").is_some(), "More shows Delete");
    key(cx, &workspace, "escape");
    assert!(
        cx.debug_bounds("bulk-delete").is_none(),
        "the first Esc closes the menu"
    );
    assert!(selecting(cx, &workspace), "and keeps the mode");
    key(cx, &workspace, "escape");
    assert!(!selecting(cx, &workspace), "the second leaves it");
    assert!(picked(cx, &workspace).is_empty());
}

fn archived(id: &str) -> CodeSession {
    let mut session = session(id, 0);
    session.archived = true;
    session
}

#[gpui_kit::test]
fn a_project_head_s_check_picks_its_sessions_and_never_folds_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    assert!(
        cx.debug_bounds("group-check-p").is_none(),
        "no group check out of select mode"
    );
    open_menu(cx, &workspace, "a");
    click(cx, "session-select-a");
    click(cx, "group-check-p");
    assert_eq!(picked(cx, &workspace), ["a", "b", "c"]);
    // All picked: the next click lets the group go, and select mode stays.
    click(cx, "group-check-p");
    assert!(picked(cx, &workspace).is_empty());
    assert!(selecting(cx, &workspace));
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            !workspace.sidebar.state(cx).folded_projects.contains("p"),
            "the check never folds the project"
        );
    });
}

#[gpui_kit::test]
fn archived_s_check_picks_the_folded_group_and_the_bar_offers_restore(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_list.archived = vec![archived("x"), archived("y")];
        cx.notify();
    });
    open_menu(cx, &workspace, "a");
    click(cx, "session-select-a");
    click(cx, "group-check-archived");
    assert_eq!(picked(cx, &workspace), ["a", "x", "y"]);
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(!workspace.sidebar.state(cx).archived_open, "Archived stays folded");
    });
    // A mixed pick archives.
    assert!(cx.debug_bounds("bulk-archive").is_some());
    assert!(cx.debug_bounds("bulk-restore").is_none());
    // Only archived ones picked: Restore takes Archive's place.
    click(cx, "code-a-title");
    assert_eq!(picked(cx, &workspace), ["x", "y"]);
    assert!(cx.debug_bounds("bulk-restore").is_some());
    assert!(cx.debug_bounds("bulk-archive").is_none());
}

#[gpui_kit::test]
fn an_open_archived_group_s_rows_count_as_shown(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_list.archived = vec![archived("x")];
        workspace.sidebar.edit(cx, |sidebar, cx| {
            sidebar.archived_open = true;
            cx.notify();
        });
    });
    open_menu(cx, &workspace, "a");
    click(cx, "session-select-a");
    click(cx, "select-all");
    assert_eq!(picked(cx, &workspace), ["a", "b", "c", "x"]);
}

struct BulkMenuCard {
    which: super::BulkMenu,
    palette: crate::palette::Palette,
}

impl gpui_kit::Render for BulkMenuCard {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::prelude::*;
        gpui_kit::div().p(gpui_kit::px(20.)).child(
            super::bulk_menu_box(self.which, self.palette)
                .debug_selector(|| "bulk-menu".into())
                .child(gpui_kit::div().h(gpui_kit::px(30.))),
        )
    }
}

/// The bar's menus follow the Transparency setting as the row ⋯ menu does: glass at its Blur on a see-through window,
/// in light and dark, a solid fill on an opaque one. Each has the row menu's width for the same page.
#[gpui_kit::test]
fn the_bar_s_menus_lie_on_glass_only_on_a_see_through_window(cx: &mut TestAppContext) {
    use super::BulkMenu;
    use crate::frost::Transparency;
    use crate::palette::Palette;
    use crate::tokens::menu::{CONFIRM_WIDTH, MIN_WIDTH, SNOOZE_WIDTH};
    cx.update(gpui_kit::init);
    for (which, width) in [
        (BulkMenu::Snooze, SNOOZE_WIDTH),
        (BulkMenu::More, MIN_WIDTH),
        (BulkMenu::Delete, CONFIRM_WIDTH),
    ] {
        for dark in [false, true] {
            for (palette, glass) in [
                (Palette::solid_for(dark), false),
                (Palette::solid_for(dark).frosted(Transparency::Frost), true),
                (Palette::solid_for(dark).frosted(Transparency::Glass), true),
            ] {
                let (_, cx) = cx.add_window_view(|_, _| BulkMenuCard { which, palette });
                cx.run_until_parked();
                let menu = cx.debug_bounds("bulk-menu").expect("the menu is drawn");
                assert_eq!(menu.size.width, gpui_kit::px(width), "{which:?} width");
                assert_eq!(
                    cx.debug_bounds("floating-glass").is_some(),
                    glass,
                    "{which:?}, dark {dark}, glass {glass}"
                );
            }
        }
    }
}

/// The bar's buttons sit the same inset from each edge of the bar they near, so their corners stay concentric with
/// the bar's.
#[gpui_kit::test]
fn the_bar_s_buttons_sit_concentric_in_its_corners(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    open_menu(cx, &workspace, "a");
    click(cx, "session-select-a");
    let bar = cx.debug_bounds("bulk-bar").expect("the bar is drawn");
    let more = cx.debug_bounds("bulk-more").expect("More is drawn");
    let inset = gpui_kit::px(super::BAR_INSET);
    assert_eq!(more.top() - bar.top(), inset, "top inset");
    assert_eq!(bar.bottom() - more.bottom(), inset, "bottom inset");
    assert_eq!(bar.right() - more.right(), inset, "right inset");
}

#[gpui_kit::test]
fn the_more_place_opens_find_a_session(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    let more = cx.debug_bounds("sidebar-more").expect("More is drawn").center();
    cx.simulate_mouse_down(more, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(more, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.sidebar.state(cx).more.is_open());
    });
    click(cx, "sidebar-more-find");
    workspace.update_in(cx, |workspace, _, cx| {
        let sb = workspace.sidebar.state(cx);
        assert!(!sb.more.is_open(), "the menu closed");
        assert!(sb.filter.open, "the filter opened");
        assert!(!workspace.selecting(sb), "Find does not select");
    });
}

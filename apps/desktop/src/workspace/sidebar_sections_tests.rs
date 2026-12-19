//! The sections over the projects: a session in one shows there alone and counts there alone, and a section shows
//! five rows before "Show N more", as a project does.

use crate::code::CodeSession;
use crate::workspace::overlay::OverlaySlot as _;
use crate::workspace::{CodeProject, Workspace};
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};

pub(super) fn session(id: &str, project: &str) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 1, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

pub(super) fn project(id: &str, sessions: Vec<CodeSession>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec![],
        machine: None,
        added_at: 0,
        empty_workspace: false,
        sessions,
    }
}

/// A window with `projects` in its sidebar.
pub(super) fn fixture(
    cx: &mut TestAppContext,
    projects: Vec<CodeProject>,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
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
        workspace.view = crate::workspace::View::Chat;
        workspace.projects = projects;
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn top(cx: &mut VisualTestContext, selector: &'static str) -> f32 {
    f32::from(
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .origin
            .y,
    )
}

#[gpui_kit::test]
fn a_section_sits_over_the_projects_and_its_sessions_leave_their_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(
        cx,
        vec![
            project("gateway", vec![session("one", "gateway"), session("two", "gateway")]),
            project("desktop", vec![session("three", "desktop")]),
        ],
    );
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let week = groups.add_section("Release week", 1);
        groups.file_in_section("one", Some(&week));
        groups.file_in_section("two", Some(&week));
        groups.file_in_section("three", Some(&week));
        cx.notify();
        week
    });
    cx.run_until_parked();
    let head = format!("section-{week}").leak();
    assert!(
        top(cx, head) < top(cx, "project-gateway"),
        "the section is over the projects"
    );
    for row in ["code-one-title", "code-two-title", "code-three-title"] {
        assert!(top(cx, row) > top(cx, head), "{row} is under the section");
        assert!(top(cx, row) < top(cx, "project-gateway"), "{row} is not in its project");
    }
    // Each counts only in the section: the projects keep no count.
    assert!(cx.debug_bounds("project-count-gateway").is_none());
    assert!(cx.debug_bounds("project-count-desktop").is_none());
    // Back in its project, it counts there again.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.groups.groups.file_in_section("two", None);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("project-count-gateway").is_some());
    assert!(top(cx, "code-two-title") > top(cx, "project-gateway"));
}

#[gpui_kit::test]
fn a_pinned_session_leads_its_section_with_or_without_a_dragged_order(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let mut pinned = session("three", "desktop");
    pinned.pinned = true;
    let (workspace, cx) = fixture(
        cx,
        vec![
            project("gateway", vec![session("one", "gateway"), session("two", "gateway")]),
            project("desktop", vec![pinned]),
        ],
    );
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let week = groups.add_section("Release week", 1);
        for id in ["one", "two", "three"] {
            groups.file_in_section(id, Some(&week));
        }
        cx.notify();
        week
    });
    cx.run_until_parked();
    // Moved in from the menu or the head: no order yet, and the pin still leads, though its project comes later.
    assert!(top(cx, "code-three-title") < top(cx, "code-one-title"));
    assert!(top(cx, "code-three-title") < top(cx, "code-two-title"));
    // A drop among its rows keeps an order that puts it last: the pin still leads.
    workspace.update_in(cx, |workspace, _, cx| {
        let order = ["two", "one", "three"].map(String::from).to_vec();
        let key = crate::project_groups::section_key(&week);
        workspace.groups.groups.set_session_order(&key, order);
        cx.notify();
    });
    cx.run_until_parked();
    // Once the rows have glided to their places (`sidebar_hold.rs`).
    cx.executor().advance_clock(crate::motion::UI_LONG * 2);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(top(cx, "code-three-title") < top(cx, "code-two-title"));
    assert!(top(cx, "code-two-title") < top(cx, "code-one-title"));
}

#[gpui_kit::test]
fn a_section_shows_five_rows_then_show_more(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let ids: Vec<String> = (0..7).map(|at| format!("s{at}")).collect();
    let sessions = ids.iter().map(|id| session(id, "gateway")).collect();
    let (workspace, cx) = fixture(cx, vec![project("gateway", sessions)]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let week = groups.add_section("Release week", 1);
        for id in &ids {
            groups.file_in_section(id, Some(&week));
        }
        cx.notify();
        week
    });
    cx.run_until_parked();
    let drawn = |cx: &mut VisualTestContext| {
        ids.iter()
            .filter(|id| cx.debug_bounds(format!("code-{id}-title").leak()).is_some())
            .count()
    };
    assert_eq!(drawn(cx), 5);
    let more = format!("section-show-more-{week}").leak();
    assert!(cx.debug_bounds(more).is_some(), "Show 2 more");
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.sidebar.edit(cx, |sidebar, cx| {
            sidebar.section_show_all.insert(week.clone());
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(drawn(cx), 7, "Show more shows them all");
    assert!(cx.debug_bounds(more).is_none());
}

#[gpui_kit::test]
fn move_to_section_files_a_session_and_its_project_takes_it_back(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(
        cx,
        vec![project(
            "gateway",
            vec![session("one", "gateway"), session("two", "gateway")],
        )],
    );
    let week = workspace.update_in(cx, |workspace, window, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.toggle_session_menu("one", false, window, cx);
        workspace.set_menu_page(super::super::session_menu::MenuPage::MoveToSection, cx);
        week
    });
    cx.run_until_parked();
    // The page: the session's own project (checked: it is in no section), the sections, then New section.
    for item in [
        format!("session-section-{week}-one"),
        "session-section-project-one".into(),
        "session-section-new-one".into(),
    ] {
        assert!(cx.debug_bounds(item.clone().leak()).is_some(), "{item} is on the page");
    }
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.move_to_section("one", Some(week.clone()), cx)
    });
    cx.run_until_parked();
    let filed = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .groups
                .groups
                .section_of("one")
                .map(|section| section.id.clone())
        })
    };
    assert_eq!(filed(&workspace, cx), Some(week.clone()));
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.overlay.session_menu().is_none()),
        "the menu closes"
    );
    let head = format!("section-{week}").leak();
    assert!(top(cx, "code-one-title") > top(cx, head));
    assert!(top(cx, "code-one-title") < top(cx, "project-gateway"));
    // Its project, from the same page, takes it back.
    workspace.update_in(cx, |workspace, _, cx| workspace.move_to_section("one", None, cx));
    cx.run_until_parked();
    assert_eq!(filed(&workspace, cx), None);
    assert!(top(cx, "code-one-title") > top(cx, "project-gateway"));
}

/// The bounds `selector` was drawn at.
fn bounds(cx: &mut VisualTestContext, selector: &str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    cx.debug_bounds(selector.to_string().leak())
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// Whether `inner` shows whole inside `outer`.
fn shows_within(inner: gpui_kit::Bounds<gpui_kit::Pixels>, outer: gpui_kit::Bounds<gpui_kit::Pixels>) -> bool {
    inner.top() >= outer.top() - gpui_kit::px(0.5) && inner.bottom() <= outer.bottom() + gpui_kit::px(0.5)
}

/// Draws two frames: the menu's list measures its rows in the first, and shows the one it opened on from there.
fn draw_settled(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// Adds `count` sections below the default one, and answers their ids in the sidebar's order. The window grows so the
/// sidebar holds them all.
fn many_sections(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, count: usize) -> Vec<String> {
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1400.), gpui_kit::px(2400.)));
    workspace.update_in(cx, |workspace, _, cx| {
        for at in 0..count {
            workspace
                .groups
                .groups
                .add_section(&format!("Section {at}"), at as i64 + 1);
        }
        cx.notify();
        workspace
            .groups
            .groups
            .sections()
            .iter()
            .map(|section| section.id.clone())
            .collect()
    })
}

#[gpui_kit::test]
fn move_to_section_lists_the_project_first_and_scrolls_a_long_list(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    // Enough sections to scroll, few enough that the session's row, under its section's head, is on screen.
    let ids = many_sections(&workspace, cx, 10);
    // In a section past the seven the list shows.
    let deep = ids[8].clone();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.groups.groups.file_in_section("one", Some(&deep));
        cx.notify();
    });
    // Once the row has glided to its section (`sidebar_hold.rs`).
    cx.run_until_parked();
    cx.executor().advance_clock(crate::motion::UI_LONG * 2);
    draw_settled(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_session_menu("one", false, window, cx);
        workspace.set_menu_page(super::super::session_menu::MenuPage::MoveToSection, cx);
    });
    draw_settled(cx);
    let project = bounds(cx, "session-section-project-one");
    let list = bounds(cx, "session-section-list-one");
    let new = bounds(cx, "session-section-new-one");
    // The project leads, then the sections, then New section.
    assert!(project.bottom() <= list.top(), "the project is over the sections");
    assert!(list.bottom() <= new.top(), "New section is under the sections");
    // The list holds seven rows and scrolls the rest.
    let most = gpui_kit::px(super::super::section_pick::list_max_height() + 0.5);
    assert!(list.size.height <= most, "the list is capped: {:?}", list.size.height);
    // The session's section, far down, shows: the list opened on it.
    let checked = bounds(cx, &format!("session-section-{deep}-one"));
    assert!(
        shows_within(checked, list),
        "the checked section is scrolled into view: {checked:?} in {list:?}"
    );
}

#[gpui_kit::test]
fn the_section_chip_lists_the_project_first_and_scrolls_a_long_list(cx: &mut TestAppContext) {
    use crate::workspace::new_code::LaunchMenu;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_new_session_section_in_memory(true);
    let (workspace, cx) = fixture(cx, vec![project("desktop", vec![session("three", "desktop")])]);
    let ids = many_sections(&workspace, cx, 20);
    let deep = ids[ids.len() - 2].clone();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_session_in_section(&deep, window, cx)
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_launch_menu(LaunchMenu::Section, window, cx)
    });
    draw_settled(cx);
    let project = bounds(cx, "launch-section-project");
    let list = bounds(cx, "launch-section-list");
    let new = bounds(cx, "launch-section-new");
    assert!(project.bottom() <= list.top(), "the project is over the sections");
    assert!(list.bottom() <= new.top(), "New section is under the sections");
    let most = gpui_kit::px(super::super::section_pick::list_max_height() + 0.5);
    assert!(list.size.height <= most, "the list is capped: {:?}", list.size.height);
    let checked = bounds(cx, &format!("launch-section-{deep}"));
    assert!(
        shows_within(checked, list),
        "the picked section is scrolled into view: {checked:?} in {list:?}"
    );
}

#[gpui_kit::test]
fn more_makes_a_new_section_under_the_others(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    workspace.update(cx, |workspace, _| {
        workspace.groups.groups.add_section("Bugs", 1);
    });
    let more = cx.debug_bounds("sidebar-more").expect("More is drawn").center();
    cx.simulate_mouse_down(more, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::default());
    cx.simulate_mouse_up(more, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::default());
    cx.run_until_parked();
    click(cx, "sidebar-more-new-section");
    let (names, renaming, open) = workspace.read_with(cx, |workspace, cx| {
        let names: Vec<String> = workspace
            .groups
            .groups
            .sections()
            .iter()
            .filter(|section| section.id != crate::project_groups::DEFAULT_SECTION)
            .map(|section| section.name.clone())
            .collect();
        let last = workspace
            .groups
            .groups
            .sections()
            .last()
            .map(|section| section.id.clone());
        let renaming = workspace
            .org_scope
            .project_ui
            .section_renaming
            .as_ref()
            .map(|r| r.id.clone());
        (names, renaming == last, workspace.sidebar.state(cx).more.is_open())
    });
    assert_eq!(names, ["Bugs", "New section"], "the new section goes under the others");
    assert!(renaming, "its name is typed in its head");
    assert!(!open, "the menu closed");
}

#[gpui_kit::test]
fn a_new_section_scrolls_the_list_to_its_head(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let projects = (0..40)
        .map(|n| {
            let id = format!("p{n}");
            let sessions = (0..3).map(|s| session(&format!("{id}-{s}"), &id)).collect();
            project(&id, sessions)
        })
        .collect();
    let (workspace, cx) = fixture(cx, projects);
    // The person scrolled down to the last project, whose menu makes the section.
    workspace.update_in(cx, |workspace, _, cx| {
        let list = workspace.sidebar.state(cx).filter.scroll.clone();
        list.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-100_000.)));
        workspace.sidebar.edit(cx, |_, cx| cx.notify());
    });
    cx.run_until_parked();
    let list = bounds(cx, "sidebar-groups");
    assert!(
        bounds(cx, "project-p0").bottom() < list.top(),
        "the list starts scrolled past the top"
    );
    workspace.update_in(cx, |workspace, window, cx| workspace.new_section(None, window, cx));
    cx.run_until_parked();
    // The head moves the list on its first draw; the list draws again at its new place on the next frame.
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    let id = workspace.read_with(cx, |workspace, _| {
        workspace.groups.groups.sections().last().unwrap().id.clone()
    });
    let head = bounds(cx, &format!("section-{id}"));
    let list = bounds(cx, "sidebar-groups");
    assert!(
        head.top() >= list.top() && head.bottom() <= list.bottom(),
        "the new section's head {head:?} is in the list's sight {list:?}"
    );
    // Once: the list stays where the person scrolls it after.
    assert!(workspace.read_with(cx, |workspace, cx| workspace.sidebar.state(cx).reveal.asked().is_none()));
}

#[gpui_kit::test]
fn a_new_section_is_named_in_place_and_esc_takes_an_empty_one_away(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    let sections = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .groups
                .groups
                .sections()
                .iter()
                // Only the sections the person added.
                .filter(|section| section.id != crate::project_groups::DEFAULT_SECTION)
                .map(|section| section.name.clone())
                .collect::<Vec<_>>()
        })
    };
    // From a project's menu: its head shows the field, and Esc takes the empty section away.
    workspace.update_in(cx, |workspace, window, cx| workspace.new_section(None, window, cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("section-rename").is_some(),
        "the name is typed in the head"
    );
    assert_eq!(sections(&workspace, cx), ["New section"]);
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.finish_section_rename(true, cx))
    });
    cx.run_until_parked();
    assert!(sections(&workspace, cx).is_empty());
    assert!(cx.debug_bounds("section-rename").is_none());
    // Named, Enter keeps it under its name.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_section(None, window, cx);
        let renaming = workspace.org_scope.project_ui.section_renaming.as_ref().unwrap();
        renaming
            .input
            .clone()
            .update(cx, |input, cx| input.set_value("  Bugs  ", window, cx));
        workspace.finish_section_rename(false, cx);
    });
    cx.run_until_parked();
    assert_eq!(sections(&workspace, cx), ["Bugs"]);
    // From a session's menu, the session goes in it, so Esc keeps it, with the name it had.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_section(Some("one".into()), window, cx);
        workspace.finish_section_rename(true, cx);
    });
    cx.run_until_parked();
    assert_eq!(sections(&workspace, cx), ["Bugs", "New section"]);
    let first = workspace.read_with(cx, |workspace, _| {
        workspace.groups.groups.sections().last().unwrap().id.clone()
    });
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace
            .groups
            .groups
            .section_of("one")
            .map(|section| section.id.clone())),
        Some(first)
    );
}

#[gpui_kit::test]
fn a_section_menu_makes_a_new_section_named_in_place(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    let bugs = workspace.update_in(cx, |workspace, _, cx| {
        let bugs = workspace.groups.groups.add_section("Bugs", 1);
        workspace.groups.groups.add_section("Release week", 2);
        workspace.toggle_section_menu(&bugs, cx);
        bugs
    });
    cx.run_until_parked();
    click(cx, format!("section-new-section-{bugs}").leak());
    let names = workspace.read_with(cx, |workspace, _| {
        workspace
            .groups
            .groups
            .sections()
            .iter()
            .filter(|section| section.id != crate::project_groups::DEFAULT_SECTION)
            .map(|section| section.name.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        names,
        ["Bugs", "New section", "Release week"],
        "the new section goes just under the one whose menu made it"
    );
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.overlay.section_menu().is_none()),
        "the menu closes"
    );
    assert!(
        cx.debug_bounds("section-rename").is_some(),
        "the name is typed in the new head"
    );
}

#[gpui_kit::test]
fn a_section_head_menu_renames_reorders_and_deletes_with_undo(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(
        cx,
        vec![project(
            "gateway",
            vec![session("one", "gateway"), session("two", "gateway")],
        )],
    );
    // "week" is added last, below Bugs and the default section.
    let (bugs, week) = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let bugs = groups.add_section("Bugs", 1);
        let week = groups.add_section("Release week", 2);
        groups.file_in_section("one", Some(&week));
        groups.file_in_section("two", Some(&week));
        groups.set_session_order(
            &crate::project_groups::section_key(&week),
            vec!["two".into(), "one".into()],
        );
        workspace.toggle_section_menu(&week, cx);
        (bugs, week)
    });
    cx.run_until_parked();
    // The menu offers New section, Rename, Move up, Move down (off on the last section), and Delete section.
    assert!(cx.debug_bounds(format!("section-more-{week}").leak()).is_some());
    for item in ["new-section", "rename", "move-up", "move-down", "delete"] {
        let selector = format!("section-{item}-{week}").leak();
        assert!(cx.debug_bounds(selector).is_some(), "{item} is in the menu");
    }
    let order = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .groups
                .groups
                .sections()
                .iter()
                .filter(|section| section.id != crate::project_groups::DEFAULT_SECTION)
                .map(|section| section.id.clone())
                .collect::<Vec<_>>()
        })
    };
    // Move down on the last section does nothing; Move up takes it above Bugs.
    workspace.update_in(cx, |workspace, _, cx| workspace.move_section(&week, false, cx));
    assert_eq!(order(&workspace, cx), [bugs.clone(), week.clone()]);
    workspace.update_in(cx, |workspace, _, cx| workspace.move_section(&week, true, cx));
    assert_eq!(order(&workspace, cx), [week.clone(), bugs.clone()]);
    workspace.update_in(cx, |workspace, _, cx| workspace.move_section(&week, false, cx));
    cx.run_until_parked();
    assert_eq!(order(&workspace, cx), [bugs.clone(), week.clone()]);
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.overlay.section_menu().is_none()),
        "the menu closes"
    );
    assert!(top(cx, format!("section-{bugs}").leak()) < top(cx, format!("section-{week}").leak()));
    // Rename edits the name in the head.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.begin_section_rename(&week, false, window, cx);
        let input = workspace
            .org_scope
            .project_ui
            .section_renaming
            .as_ref()
            .unwrap()
            .input
            .clone();
        input.update(cx, |input, cx| input.set_value("Ship week", window, cx));
        workspace.finish_section_rename(false, cx);
    });
    // Delete: no session goes; they are back in their project, and Undo puts the section back as it was.
    let notice = workspace.update_in(cx, |workspace, _, cx| workspace.delete_section(&week, cx));
    cx.run_until_parked();
    assert_eq!(order(&workspace, cx), std::slice::from_ref(&bugs));
    assert!(
        top(cx, "code-one-title") > top(cx, "project-gateway"),
        "back in its project"
    );
    assert!(cx.debug_bounds("project-count-gateway").is_some());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_notice_action(notice.expect("a notice with Undo"), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(order(&workspace, cx), [bugs, week.clone()]);
    workspace.read_with(cx, |workspace, _| {
        let groups = &workspace.groups.groups;
        assert_eq!(groups.sections().last().unwrap().name, "Ship week");
        assert_eq!(groups.section_sessions(&week).len(), 2);
        assert_eq!(
            groups.session_order(&crate::project_groups::section_key(&week)),
            ["two", "one"]
        );
    });
    assert!(
        top(cx, "code-one-title") < top(cx, "project-gateway"),
        "in its section again"
    );
}

#[gpui_kit::test]
fn a_section_head_has_a_plus_beside_its_more(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("one", Some(&week));
        // With its menu open the head's actions stay out, as on hover.
        workspace.toggle_section_menu(&week, cx);
        week
    });
    cx.run_until_parked();
    let new = cx
        .debug_bounds(format!("section-new-{week}").leak())
        .expect("+ is on the head");
    let more = cx
        .debug_bounds(format!("section-more-{week}").leak())
        .expect("⋯ is on the head");
    assert!(new.origin.x < more.origin.x, "+ is before ⋯, as on a project's head");
    assert_eq!(new.origin.y, more.origin.y);
}

/// A session made `created_at` ms since 1970, started by the person (`linked` None) or by an agent.
fn made(id: &str, project: &str, created_at: i64, by_agent: bool) -> CodeSession {
    let mut made = session(id, project);
    made.created_at = created_at;
    if by_agent {
        let summary = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
            "nexusSessions": [], "contextTokens": null, "contextWindow": null,
            "createdAt": created_at, "updatedAt": created_at, "archived": false
        }))
        .unwrap();
        made.linked = Some(std::sync::Arc::new(summary));
    }
    made
}

#[gpui_kit::test]
fn a_session_listed_before_its_start_ends_shows_in_its_section_at_once(cx: &mut TestAppContext) {
    use crate::code_run::CodeEvent;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(
        cx,
        vec![
            project("desktop", vec![session("three", "desktop")]),
            project("gateway", vec![session("old", "gateway")]),
        ],
    );
    let week = workspace.update_in(cx, |workspace, window, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("three", Some(&week));
        workspace.new_session_in_section(&week, window, cx);
        workspace.hold_section_start("draft-early", Some("desktop"));
        week
    });
    // The store lists the new session before the runner says it is made. Beside it: an agent's session, one in
    // another project, and an old one that shows only now (a server that answers again). Only the new one is taken.
    workspace.update_in(cx, |workspace, _, cx| {
        let now = crate::code::now_ms();
        workspace.projects = vec![
            project(
                "desktop",
                vec![
                    made("fresh", "desktop", now, false),
                    made("agents", "desktop", now, true),
                    made("ancient", "desktop", now - 3_600_000, false),
                    session("three", "desktop"),
                ],
            ),
            project(
                "gateway",
                vec![made("elsewhere", "gateway", now, false), session("old", "gateway")],
            ),
        ];
        workspace.claim_section_starts();
        let section_of = |id: &str| workspace.groups.groups.section_of(id).map(|section| section.id.clone());
        assert_eq!(
            section_of("fresh"),
            Some(week.clone()),
            "in its section from its first listing"
        );
        for other in ["agents", "ancient", "elsewhere"] {
            assert_eq!(section_of(other), None, "{other} stays in its project");
        }
        cx.notify();
    });
    cx.run_until_parked();
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let head = format!("section-{week}").leak();
    assert!(top(cx, "code-fresh-title") > top(cx, head));
    assert!(
        top(cx, "code-fresh-title") < top(cx, "project-desktop"),
        "not in its project"
    );
    // The runner names another session: the one taken goes back to its project, and the one made goes in.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(
            vec![CodeEvent::Created {
                draft: "draft-early".into(),
                id: "real".into(),
            }],
            window,
            cx,
        );
        let groups = &workspace.groups.groups;
        assert!(groups.section_of("fresh").is_none());
        assert_eq!(groups.section_of("real").map(|section| section.id.clone()), Some(week));
        assert!(workspace.groups.section_starts.is_empty());
    });
}

#[gpui_kit::test]
fn a_starting_session_moved_elsewhere_stays_there_once_made(cx: &mut TestAppContext) {
    use crate::code_run::CodeEvent;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("desktop", vec![session("three", "desktop")])]);
    let (week, later) = workspace.update_in(cx, |workspace, window, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        let later = workspace.groups.groups.add_section("Later", 2);
        workspace.groups.groups.file_in_section("three", Some(&week));
        workspace.new_session_in_section(&week, window, cx);
        workspace.hold_section_start("draft-moved", Some("desktop"));
        (week, later)
    });
    // Its start holds it in its section, and the store lists it before the runner says it is made.
    workspace.update_in(cx, |workspace, _, cx| {
        let now = crate::code::now_ms();
        workspace.projects = vec![project(
            "desktop",
            vec![made("fresh", "desktop", now, false), session("three", "desktop")],
        )];
        workspace.claim_section_starts();
        assert_eq!(
            workspace.groups.groups.section_of("fresh").map(|s| s.id.clone()),
            Some(week.clone())
        );
        // The person moves it to another section while it is still starting.
        workspace.move_to_section("fresh", Some(later.clone()), cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(
            vec![CodeEvent::Created {
                draft: "draft-moved".into(),
                id: "fresh".into(),
            }],
            window,
            cx,
        );
        assert_eq!(
            workspace.groups.groups.section_of("fresh").map(|s| s.id.clone()),
            Some(later.clone()),
            "it stays where the person put it"
        );
    });
}

#[gpui_kit::test]
fn a_session_started_from_a_sections_plus_goes_in_it_on_top(cx: &mut TestAppContext) {
    use crate::code_run::CodeEvent;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(
        cx,
        vec![
            project("gateway", vec![session("one", "gateway")]),
            project("desktop", vec![session("three", "desktop")]),
        ],
    );
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let week = groups.add_section("Release week", 1);
        groups.file_in_section("one", Some(&week));
        groups.file_in_section("three", Some(&week));
        groups.set_session_order(
            &crate::project_groups::section_key(&week),
            vec!["three".into(), "one".into()],
        );
        cx.notify();
        week
    });
    cx.run_until_parked();
    // + opens New session on the project of the section's top session, meant for the section.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_session_in_section(&week, window, cx);
        assert!(matches!(workspace.view, crate::workspace::View::NewCode));
        assert_eq!(workspace.code_form.project.as_deref(), Some("desktop"));
        assert_eq!(workspace.groups.section_pending.as_deref(), Some(week.as_str()));
        // The person sends: the start holds the section until the session is made, wherever they go meanwhile.
        workspace.hold_section_start("draft-section", Some("desktop"));
        workspace.set_view(crate::workspace::View::Chat, cx);
        workspace.on_code_events(
            vec![CodeEvent::Created {
                draft: "draft-section".into(),
                id: "fresh".into(),
            }],
            window,
            cx,
        );
        assert_eq!(
            workspace
                .groups
                .groups
                .section_of("fresh")
                .map(|section| section.id.clone()),
            Some(week.clone())
        );
        assert!(workspace.groups.section_starts.is_empty());
    });
    cx.run_until_parked();
    // The store lists the new session in its project.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![
            project("gateway", vec![session("fresh", "gateway"), session("one", "gateway")]),
            project("desktop", vec![session("three", "desktop")]),
        ];
        cx.notify();
    });
    cx.run_until_parked();
    // Once its row has glided in (`sidebar_hold.rs`).
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let head = format!("section-{week}").leak();
    assert!(top(cx, "code-fresh-title") > top(cx, head));
    assert!(
        top(cx, "code-fresh-title") < top(cx, "code-three-title"),
        "a new session shows on top of the section"
    );
    // Opened from a section's + and left before sending: the next session goes to its project.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_session_in_section(&week, window, cx);
        workspace.set_view(crate::workspace::View::Chat, cx);
        assert_eq!(workspace.groups.section_pending, None);
        workspace.hold_section_start("draft-left", Some("desktop"));
        workspace.on_code_events(
            vec![CodeEvent::Created {
                draft: "draft-left".into(),
                id: "loose".into(),
            }],
            window,
            cx,
        );
        assert!(workspace.groups.groups.section_of("loose").is_none());
        // And New session from elsewhere drops the section too.
        workspace.new_session_in_section(&week, window, cx);
        workspace.start_new_session(window, cx);
        assert_eq!(workspace.groups.section_pending, None);
    });
}

#[gpui_kit::test]
fn new_session_shows_no_section_chip_while_the_setting_is_off(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    assert!(!crate::paths::new_session_section(), "the setting starts off");
    let (workspace, cx) = fixture(cx, vec![project("desktop", vec![session("three", "desktop")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("three", Some(&week));
        cx.notify();
        week
    });
    cx.run_until_parked();
    // The section comes from where the person started; the form has nothing to pick it with.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_session_in_section(&week, window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-project").is_some(), "New session is drawn");
    assert!(cx.debug_bounds("launch-section").is_none(), "no section chip");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.groups.section_pending.as_deref(), Some(week.as_str()));
    });
    // Turned on, the same form shows the chip at once.
    // The switch redraws every window, as `render_new_session_section` does.
    crate::paths::set_new_session_section_in_memory(true);
    cx.update(|_, cx| cx.refresh_windows());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-section").is_some(), "the chip shows");
}

#[gpui_kit::test]
fn a_picked_section_deleted_meanwhile_reads_no_section(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_new_session_section_in_memory(true);
    let (workspace, cx) = fixture(cx, vec![project("desktop", vec![session("three", "desktop")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        cx.notify();
        week
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.pick_new_session_section(Some(week.clone()), cx);
        let _ = workspace.groups.groups.remove_section(&week);
        let sections = workspace.groups.groups.sections();
        let pending = workspace.groups.section_pending.as_deref();
        assert_eq!(
            super::super::section_pick::chip_label(sections, pending),
            super::super::section_pick::NO_SECTION
        );
    });
}

#[gpui_kit::test]
fn the_composers_section_chip_picks_where_a_new_session_goes(cx: &mut TestAppContext) {
    use crate::code_run::CodeEvent;
    use crate::workspace::new_code::LaunchMenu;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_new_session_section_in_memory(true);
    let (workspace, cx) = fixture(cx, vec![project("desktop", vec![session("three", "desktop")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("three", Some(&week));
        cx.notify();
        week
    });
    cx.run_until_parked();
    // A section's +: the chip shows the section, picked.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_session_in_section(&week, window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("launch-section").is_some(),
        "a project's session has the chip"
    );
    // Its menu lists the section and the project; the project keeps the session in it.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_launch_menu(LaunchMenu::Section, window, cx)
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds(format!("launch-section-{week}").leak()).is_some());
    assert!(cx.debug_bounds("launch-section-project").is_some());
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.pick_new_session_section(None, cx);
        assert_eq!(workspace.groups.section_pending, None);
        assert_eq!(workspace.overlay.launch_menu(), None);
    });
    // New section makes one and picks it; the session sent goes in it once it is made.
    let fresh = workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_section_for_new_session(window, cx);
        let fresh = workspace
            .groups
            .section_pending
            .clone()
            .expect("the new section is picked");
        assert_ne!(fresh, week);
        assert!(
            workspace
                .groups
                .groups
                .sections()
                .iter()
                .any(|section| section.id == fresh)
        );
        workspace.finish_section_rename(false, cx);
        workspace.hold_section_start("draft-chip", Some("desktop"));
        workspace.on_code_events(
            vec![CodeEvent::Created {
                draft: "draft-chip".into(),
                id: "made".into(),
            }],
            window,
            cx,
        );
        fresh
    });
    workspace.update_in(cx, |workspace, _, _| {
        assert_eq!(
            workspace
                .groups
                .groups
                .section_of("made")
                .map(|section| section.id.clone()),
            Some(fresh)
        );
    });
    // No project: no chip, and no section.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_form.plain = true;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-section").is_none(), "no repository, no chip");
}

/// Lets a fold end and draws what it left. The fold reads the real clock (`folder_motion.rs`), and a test window runs no
/// animation frames, so the views are told to draw again.
fn settle_fold(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    std::thread::sleep(crate::motion::UI_LONG * 2);
    cx.executor().advance_clock(crate::motion::UI_LONG * 2);
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        workspace.sidebar.edit(cx, |_, cx| cx.notify());
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_click(at, gpui_kit::Modifiers::none());
    cx.run_until_parked();
}

fn folded(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, id: &str) -> bool {
    workspace.read_with(cx, |workspace, cx| {
        workspace.sidebar.state(cx).folded_sections.contains(id)
    })
}

#[gpui_kit::test]
fn a_click_on_a_section_head_folds_it_and_another_opens_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let ids: Vec<String> = (0..7).map(|at| format!("s{at}")).collect();
    let sessions = || ids.iter().map(|id| session(id, "gateway")).collect::<Vec<_>>();
    let (workspace, cx) = fixture(cx, vec![project("gateway", sessions())]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let groups = &mut workspace.groups.groups;
        let week = groups.add_section("Release week", 1);
        for id in &ids {
            groups.file_in_section(id, Some(&week));
        }
        cx.notify();
        week
    });
    cx.run_until_parked();
    let head = format!("section-{week}").leak();
    let more = format!("section-show-more-{week}").leak();
    let foot = format!("session-drop-zone-section-foot-{week}").leak();
    let head_target = format!("session-drop-zone-section-head-{week}").leak();
    let light = format!("session-drop-lit-{week}").leak();
    assert!(cx.debug_bounds("code-s0-title").is_some());
    assert!(cx.debug_bounds(more).is_some());

    click(cx, head);
    assert!(folded(&workspace, cx, &week), "the click folds it");
    settle_fold(&workspace, cx);
    assert!(cx.debug_bounds("code-s0-title").is_none(), "its rows fold away");
    assert!(cx.debug_bounds(more).is_none(), "and Show N more with them");
    assert!(cx.debug_bounds(head).is_some(), "its head stays");
    assert!(
        cx.debug_bounds(foot).is_none(),
        "the folded section has no foot drop target"
    );
    let head_bounds = cx.debug_bounds(head_target).expect("the head takes drops when folded");
    let light_bounds = cx.debug_bounds(light).expect("the folded section keeps its drop light");
    assert_eq!(light_bounds.top(), head_bounds.top(), "the light begins at the head");
    assert_eq!(
        light_bounds.bottom(),
        head_bounds.bottom(),
        "the light ends at the head"
    );
    assert!(top(cx, head) < top(cx, "project-gateway"));

    // It stays folded as a project does: while the window lives, across the store's next list.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![project("gateway", sessions())];
        cx.notify();
    });
    settle_fold(&workspace, cx);
    assert!(folded(&workspace, cx, &week));
    assert!(cx.debug_bounds("code-s0-title").is_none());

    click(cx, head);
    assert!(!folded(&workspace, cx, &week), "another click opens it");
    settle_fold(&workspace, cx);
    assert!(cx.debug_bounds("code-s0-title").is_some(), "its rows are back");
    assert!(
        cx.debug_bounds(foot).is_some(),
        "the open section has a foot drop target"
    );
    assert!(cx.debug_bounds(more).is_some());

    // Deleted folded, Undo brings it back folded.
    click(cx, head);
    let notice = workspace.update_in(cx, |workspace, _, cx| workspace.delete_section(&week, cx));
    assert!(!folded(&workspace, cx, &week), "its fold goes with it");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_notice_action(notice.expect("a notice with Undo"), window, cx)
    });
    cx.run_until_parked();
    assert!(folded(&workspace, cx, &week), "Undo folds it again");
}

#[gpui_kit::test]
fn the_heads_more_and_plus_do_not_fold_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("one", Some(&week));
        // The pointer is on the head: + and ⋯ are out.
        workspace.sidebar.edit(cx, |sidebar, cx| {
            sidebar
                .section_hover_motion
                .insert(week.clone(), super::super::folder_motion::Transition::settled(1.));
            cx.notify();
        });
        cx.notify();
        week
    });
    cx.run_until_parked();
    click(cx, format!("section-more-{week}").leak());
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.overlay.section_menu().is_some()),
        "⋯ opens the menu"
    );
    assert!(!folded(&workspace, cx, &week), "and does not fold the section");
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.overlay.close_section_menu();
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, format!("section-new-{week}").leak());
    assert!(
        workspace.read_with(cx, |workspace, _| matches!(
            workspace.view,
            crate::workspace::View::NewCode
        )),
        "+ opens New session"
    );
    assert!(!folded(&workspace, cx, &week), "and does not fold the section");
}

#[gpui_kit::test]
fn an_empty_section_says_how_to_fill_it(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx, vec![project("gateway", vec![session("one", "gateway")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        cx.notify();
        week
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(format!("section-{week}").leak()).is_some());
    assert!(
        cx.debug_bounds("project-count-gateway").is_some(),
        "its project keeps its row"
    );
}

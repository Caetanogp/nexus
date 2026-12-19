//! The new design (Settings › Appearance › New design): off, the sidebar is today's; on, a rail of tabs picks the one
//! list beside it, Archived stays at the Work list's foot, and a session filed in a section shows only there.

use crate::code::CodeSession;
use crate::workspace::{CodeProject, Workspace};
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_desktop_sidebar::rail::RailTab;

fn session(id: &str, project: &str) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 1, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn project(id: &str, sessions: Vec<CodeSession>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec!["git@example.com:acme/app.git".into()],
        machine: None,
        added_at: 0,
        empty_workspace: false,
        sessions,
    }
}

/// A signed-in window with `projects` in its sidebar.
fn fixture(cx: &mut TestAppContext, projects: Vec<CodeProject>) -> (Entity<Workspace>, &mut VisualTestContext) {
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn pick(workspace: &Entity<Workspace>, tab: RailTab, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.sidebar.edit(cx, |sidebar, cx| sidebar.pick_rail(tab, cx));
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn with_the_setting_never_touched_the_sidebar_is_todays(cx: &mut TestAppContext) {
    let (_workspace, cx) = fixture(cx, vec![project("app", vec![session("one", "app")])]);
    assert!(!crate::paths::new_design(), "the new design starts off");
    assert!(drawn(cx, "sidebar-groups"), "today's list draws");
    assert!(!drawn(cx, "sidebar-rail"), "no rail");
}

#[gpui_kit::test]
fn on_the_rail_draws_and_its_tabs_change_the_list(cx: &mut TestAppContext) {
    crate::paths::set_new_design_in_memory(true);
    let (workspace, cx) = fixture(cx, vec![project("app", vec![session("one", "app")])]);
    assert!(drawn(cx, "sidebar-rail"));
    assert!(!drawn(cx, "sidebar-groups"), "today's list is gone");
    assert!(drawn(cx, "rail-work-list"), "Work shows first");
    assert!(drawn(cx, "code-one-title"));

    pick(&workspace, RailTab::Chat, cx);
    assert!(drawn(cx, "rail-chat-list"));
    assert!(!drawn(cx, "rail-work-list"));
    assert!(!drawn(cx, "code-one-title"), "sessions stay in Work");

    pick(&workspace, RailTab::Board, cx);
    assert!(drawn(cx, "rail-board-list"));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(super::rail::showing(workspace, cx), RailTab::Board);
    });

    // Switching back off from Settings draws today's sidebar again.
    crate::paths::set_new_design_in_memory(false);
    workspace.update_in(cx, |_, _, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, "sidebar-groups"));
    assert!(!drawn(cx, "sidebar-rail"));
}

#[gpui_kit::test]
fn archived_stays_under_the_work_list(cx: &mut TestAppContext) {
    crate::paths::set_new_design_in_memory(true);
    let sessions = (0..30).map(|n| session(&format!("s{n}"), "app")).collect();
    let (_workspace, cx) = fixture(cx, vec![project("app", sessions)]);
    let list = cx.debug_bounds("rail-work-list").expect("the Work list draws");
    let archived = cx.debug_bounds("rail-archived").expect("Archived draws");
    assert!(
        archived.origin.y >= list.origin.y + list.size.height,
        "Archived sits under the list, not in it"
    );
}

#[gpui_kit::test]
fn a_session_in_a_section_shows_there_with_its_projects_letter_and_not_under_its_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_new_design_in_memory(true);
    let (workspace, cx) = fixture(
        cx,
        vec![project("app", vec![session("one", "app"), session("two", "app")])],
    );
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        workspace.groups.groups.file_in_section("one", Some(&week));
        cx.notify();
        week
    });
    cx.run_until_parked();
    let top = |cx: &mut VisualTestContext, selector: &'static str| {
        f32::from(
            cx.debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"))
                .origin
                .y,
        )
    };
    let head = format!("section-{week}").leak();
    let one = top(cx, "code-one-title");
    assert!(
        one > top(cx, head) && one < top(cx, "project-app"),
        "one shows in the section"
    );
    assert!(
        top(cx, "code-two-title") > top(cx, "project-app"),
        "two stays in its project"
    );
    assert!(
        drawn(cx, "project-letter-one"),
        "the filed session shows its project's letter"
    );
    assert!(!drawn(cx, "project-letter-two"), "a project's own rows need none");
}

#[gpui_kit::test]
fn sections_and_projects_are_one_list_starting_with_todays_order(cx: &mut TestAppContext) {
    crate::paths::set_new_design_in_memory(true);
    let (workspace, cx) = fixture(cx, vec![project("app", vec![session("one", "app")])]);
    let week = workspace.update_in(cx, |workspace, _, cx| {
        let week = workspace.groups.groups.add_section("Release week", 1);
        cx.notify();
        week
    });
    cx.run_until_parked();
    let top = |cx: &mut VisualTestContext, selector: &'static str| {
        f32::from(
            cx.debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"))
                .origin
                .y,
        )
    };
    let head = format!("section-{week}").leak();
    assert!(
        top(cx, head) < top(cx, "project-app"),
        "with no order saved, the section is over the project"
    );

    // The order a drag keeps (`project_groups::mixed`): the project over the section.
    workspace.update_in(cx, |workspace, _, cx| {
        let listed = workspace
            .projects
            .iter()
            .map(|project| (project, project.sessions.iter().collect()))
            .collect();
        let keys = workspace.mixed_keys(listed, cx);
        assert_eq!(
            keys.len(),
            3,
            "the default section, the new one and the project: {keys:?}"
        );
        let section = crate::project_groups::section_key(&week);
        let mut order: Vec<String> = keys.iter().filter(|key| **key != section).cloned().collect();
        order.push(section);
        workspace.groups.groups.set_mixed_order(order);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        top(cx, "project-app") < top(cx, head),
        "the project moved over the section"
    );
}

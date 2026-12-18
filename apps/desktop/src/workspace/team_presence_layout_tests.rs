//! The Team section in a drawn sidebar of a short window. It is hidden until Settings turns it on. On, it sits above
//! the person row, and an open section with many teammates never pushes that row off the window.

use super::*;
use crate::code::{CodeProject, CodeSession};
use crate::workspace::gateway_chat::tests::{Probe, fixture};
use core::prelude::v1::test;
use gpui_kit::{Bounds, Pixels, TestAppContext, VisualTestContext, size};
use std::time::Duration;

/// The window's height in these tests.
const HEIGHT: f32 = 700.;

fn member(id: usize) -> Member {
    Member {
        user_id: format!("u{id}"),
        name: Some(format!("Teammate {id}")),
        email: Some(format!("u{id}@example.test")),
        online: true,
        activity: None,
    }
}

fn session(project: &str, ix: usize) -> CodeSession {
    let summary = serde_json::from_value(serde_json::json!({
        "id": format!("{project}-s{ix}"), "projectId": project, "title": format!("Session {ix}"), "agent": "claude",
        "model": null, "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 1000 - ix as i64, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn project(id: &str, sessions: usize, empty_workspace: bool) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec![],
        machine: None,
        added_at: 0,
        sessions: (0..sessions).map(|ix| session(id, ix)).collect(),
        empty_workspace,
    }
}

/// Lets the sidebar draw, its scroll read its bounds, and any motion end.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(400));
    }
    cx.run_until_parked();
}

/// A window 700 px tall, nine teammates online with the Team section open, and `projects`. `shown` is Settings'
/// "Show team in sidebar".
fn drawn(
    cx: &mut TestAppContext,
    projects: Vec<CodeProject>,
    shown: bool,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    crate::paths::set_sidebar_team_in_memory(shown);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    cx.simulate_resize(size(px(1200.), px(HEIGHT)));
    workspace.update(cx, |workspace, cx| {
        workspace.view = crate::workspace::View::Chat;
        workspace.projects = projects;
        let scope = workspace.team_scope(cx);
        assert!(scope.is_some(), "an organization account has a Team section");
        workspace.org_scope.team_presence = TeamPresence {
            scope,
            members: (1..=9).map(member).collect(),
            loaded: true,
            open: true,
            show_online: Some(false),
            ..Default::default()
        }
        .settled();
        cx.notify();
    });
    settle(cx);
    (workspace, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[gpui_kit::test]
fn the_team_section_is_hidden_until_settings_turns_it_on(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (_workspace, cx) = drawn(cx, Vec::new(), false);
    assert!(cx.debug_bounds("sidebar-team-toggle").is_none());
}

/// Open with nine teammates under many sessions, the section sits between the session list and the person row. It
/// takes at most its share of the window, and the person row stays whole on screen.
#[gpui_kit::test]
fn an_open_team_section_never_pushes_the_person_row_off_the_window(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let projects = vec![
        project("general", 38, true),
        project("gateway", 12, false),
        project("desktop", 9, false),
        project("docs", 3, false),
    ];
    let (_workspace, cx) = drawn(cx, projects, true);
    let list = bounds(cx, "sidebar-groups");
    let team = bounds(cx, "sidebar-team");
    let person = bounds(cx, "person");
    assert!(
        list.bottom() <= team.top() && team.bottom() <= person.top(),
        "list, then team, then person: list {list:?}, team {team:?}, person {person:?}"
    );
    assert!(person.bottom() <= px(HEIGHT), "the person row is on screen: {person:?}");
    assert!(
        team.size.height <= px(HEIGHT * TEAM_MAX_SHARE),
        "the section keeps to its share: {team:?}"
    );
}

/// The online teammates' discs sit in the Team section's head, beside its count, while it is shut; open, its rows
/// name them and the discs go. New session keeps its shortcut, not the discs.
#[gpui_kit::test]
fn the_online_discs_sit_in_the_team_head_while_it_is_shut(cx: &mut TestAppContext) {
    let (workspace, cx) = drawn(cx, vec![], true);
    assert!(
        cx.debug_bounds("presence-online-stack").is_none(),
        "open, the rows name who is online"
    );
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.team_presence.open = false;
        workspace.org_scope.team_presence = std::mem::take(&mut workspace.org_scope.team_presence).settled();
        cx.notify();
    });
    settle(cx);
    let head = bounds(cx, "sidebar-team-toggle");
    let stack = bounds(cx, "presence-online-stack");
    assert!(
        stack.left() >= head.left()
            && stack.right() <= head.right()
            && stack.top() >= head.top()
            && stack.bottom() <= head.bottom(),
        "the discs are in the Team head: stack {stack:?}, head {head:?}"
    );
}

//! The Team section in a drawn sidebar of a short window: scrolled to its end, the list shows the section's last link
//! above the budget card at the foot, with no sessions and with a long list of them.

use super::*;
use crate::code::{CodeProject, CodeSession};
use crate::workspace::gateway_chat::tests::{Probe, fixture};
use core::prelude::v1::test;
use gpui_kit::{Bounds, Pixels, TestAppContext, VisualTestContext, size};
use std::time::Duration;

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

/// A window 700 px tall, nine teammates online with the Team section open, the budget card read, and `projects`.
fn drawn(cx: &mut TestAppContext, projects: Vec<CodeProject>) -> (Entity<Workspace>, &mut VisualTestContext) {
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    cx.simulate_resize(size(px(1200.), px(700.)));
    workspace.update(cx, |workspace, cx| {
        workspace.view = crate::workspace::View::Chat;
        workspace.projects = projects;
        workspace
            .org_scope
            .put_spend(Some(serde_json::json!({ "remainingUsd": 5 })), cx);
        let scope = workspace.team_scope(cx);
        assert!(scope.is_some(), "an organization account shows the Team section");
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

/// Scrolls the sidebar's list to its end and checks that the Team section's last link ends above the budget card,
/// inside the list.
fn last_link_reachable(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.sidebar.state(cx).filter.scroll.scroll_to_bottom();
        workspace.sidebar.view.update(cx, |_, cx| cx.notify());
    });
    settle(cx);
    // The list is shorter than what it holds: the Team section is reached by scrolling, not by luck.
    let offset = workspace.read_with(cx, |workspace, cx| workspace.sidebar.state(cx).filter.scroll.offset());
    assert!(offset.y < px(0.), "the list scrolled: {offset:?}");
    let list = bounds(cx, "sidebar-groups");
    let card = bounds(cx, "sidebar-budget");
    let link = bounds(cx, "team-presence-preference");
    let all = bounds(cx, "sidebar-team-all");
    assert!(
        list.bottom() <= card.top(),
        "the list ends at the card's top: list {list:?}, card {card:?}"
    );
    for (name, link) in [("View all", all), ("visibility link", link)] {
        assert!(
            link.bottom() <= card.top() && link.bottom() <= list.bottom() && link.top() >= list.top(),
            "{name} shows in the list above the card: link {link:?}, list {list:?}, card {card:?}"
        );
    }
}

#[gpui_kit::test]
fn with_no_sessions_the_team_sections_last_link_scrolls_above_the_budget_card(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = drawn(cx, Vec::new());
    last_link_reachable(&workspace, cx);
}

#[gpui_kit::test]
fn with_many_sessions_and_projects_the_team_sections_last_link_scrolls_above_the_budget_card(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    // General with "Show 33 more", then projects with sessions of their own.
    let projects = vec![
        project("general", 38, true),
        project("gateway", 12, false),
        project("desktop", 9, false),
        project("docs", 3, false),
    ];
    let (workspace, cx) = drawn(cx, projects);
    last_link_reachable(&workspace, cx);
}

/// The online teammates' discs sit in the Team section's head, beside its count, while it is shut; open, its rows
/// name them and the discs go. New session keeps its shortcut, not the discs.
#[gpui_kit::test]
fn the_online_discs_sit_in_the_team_head_while_it_is_shut(cx: &mut TestAppContext) {
    let (workspace, cx) = drawn(cx, vec![]);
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

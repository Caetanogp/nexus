//! Headless checks for Projects search scope, recovery, and keyboard focus.

use super::{CodeProject, CodeSession, Workspace, shows_filter_field};
use gpui_kit::{Entity, Focusable, Task, TestAppContext, VisualTestContext, point, px};

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
        workspace.chat_sessions.edit(cx, |sessions| {
            sessions.set_list(vec![crate::model::SessionSummary {
                id: "chat".into(),
                title: "Gateway release".into(),
                day: None,
                at_ms: None,
            }])
        });
        let session = |id: &str, title: &str| {
            let summary = serde_json::from_value(serde_json::json!({
                "id": id, "projectId": "p", "title": title, "agent": "claude", "model": null,
                "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
                "nexusSessions": [], "contextTokens": null, "contextWindow": null,
                "createdAt": 0, "updatedAt": 1, "archived": false
            }))
            .unwrap();
            CodeSession::of(summary)
        };
        workspace.projects = vec![CodeProject {
            id: "p".into(),
            name: "Gateway".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec![],
            machine: None,
            added_at: 0,
            sessions: vec![
                session("retries", "Fix provider retries"),
                session("picker", "Polish model picker"),
            ],
            empty_workspace: false,
        }];
        workspace
            .sidebar
            .edit(cx, |sidebar, _| sidebar.folded_projects.insert("p".into()));
    });
    (workspace, cx)
}

#[gpui_kit::test]
fn project_search_stays_local_and_escape_restores_focus_and_expansion(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.sidebar.edit(cx, |sidebar, _| {
            sidebar.filter.scroll.set_offset(point(px(0.), px(-64.)))
        });
        workspace.toggle_project_filter(window, cx);
        assert!(workspace.project_filter_open(workspace.sidebar.state(cx)));
        assert!(!shows_filter_field(workspace.sidebar.state(cx)));
        let input = workspace.sidebar.state(cx).filter.input.clone().unwrap();
        assert!(input.focus_handle(cx).is_focused(window));
        workspace.filter_typed("retries".into(), cx);
        let chats = workspace.chat_sessions.rows(cx);
        assert!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &chats)
                .chats
                .is_empty()
        );
        let kept = workspace.filter_kept(workspace.sidebar.state(cx), &chats);
        assert_eq!(kept.projects.len(), 1);
        assert_eq!(
            kept.projects[0]
                .1
                .iter()
                .map(|session| session.id.as_str())
                .collect::<Vec<_>>(),
            ["retries"]
        );
        assert_eq!(workspace.chat_sessions.state(cx).list()[0].title, "Gateway release");
        assert!(
            workspace.sidebar.state(cx).filter.pause.is_none(),
            "project search must not start message search"
        );
        assert!(workspace.filter_hits(workspace.sidebar.state(cx)).is_empty());
        assert!(workspace.sidebar.state(cx).folded_projects.contains("p"));
        assert!(workspace.filter_key("escape", window, cx));
        assert!(workspace.project_filter_open(workspace.sidebar.state(cx)));
        assert!(!workspace.filtering(workspace.sidebar.state(cx)));
        assert!(workspace.filter_key("escape", window, cx));
        assert!(!workspace.sidebar.state(cx).filter.open);
        assert!(
            workspace
                .sidebar
                .state(cx)
                .filter
                .project_trigger
                .as_ref()
                .unwrap()
                .is_focused(window)
        );
        assert_eq!(
            workspace.sidebar.state(cx).filter.scroll.offset(),
            point(px(0.), px(-64.))
        );
        assert!(workspace.sidebar.state(cx).folded_projects.contains("p"));
    });
}

#[gpui_kit::test]
fn the_field_x_clears_the_words_then_closes_the_field(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_filter(window, cx);
        assert!(shows_filter_field(workspace.sidebar.state(cx)));
        workspace.filter_typed("retries".into(), cx);
        // The X, with focus anywhere: a click on it is not a key in the field.
        workspace.dismiss_filter(window, cx);
        assert!(
            shows_filter_field(workspace.sidebar.state(cx)),
            "words typed: the X only clears"
        );
        assert!(workspace.sidebar.state(cx).filter.query.is_empty());
        let input = workspace.sidebar.state(cx).filter.input.clone().unwrap();
        assert!(
            input.focus_handle(cx).is_focused(window),
            "clearing keeps focus in the field"
        );
        workspace.dismiss_filter(window, cx);
        assert!(!workspace.sidebar.state(cx).filter.open, "an empty field closes");
    });
}

#[gpui_kit::test]
fn project_search_matches_parent_branch_and_titles_and_rejects_stale_broad_hits(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_filter(window, cx);
        workspace.filter_typed("Gateway".into(), cx);
        let stale = workspace.sidebar.state(cx).filter.seq | super::SEQ_BIT;
        assert_eq!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &workspace.chat_sessions.rows(cx))
                .chats
                .len(),
            1
        );
        workspace.toggle_project_filter(window, cx);
        assert!(workspace.sidebar.state(cx).filter.query.is_empty());
        workspace.filter_searched(stale, Ok(vec![]), cx);
        assert!(workspace.filter_hits(workspace.sidebar.state(cx)).is_empty());
        workspace.filter_typed("GATEWAY main".into(), cx);
        assert_eq!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &workspace.chat_sessions.rows(cx))
                .projects[0]
                .1
                .len(),
            2
        );
        assert!(
            workspace
                .filter_targets(workspace.sidebar.state(cx), cx)
                .iter()
                .all(|(target, _)| matches!(target, super::Open::Code(_)))
        );
        workspace.filter_typed("missing".into(), cx);
        assert!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &workspace.chat_sessions.rows(cx))
                .projects
                .is_empty()
        );
        workspace.clear_filter(window, cx);
        assert_eq!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &workspace.chat_sessions.rows(cx))
                .projects[0]
                .1
                .len(),
            2
        );
        workspace.open_filter(window, cx);
        assert!(!workspace.project_filter_open(workspace.sidebar.state(cx)));
        assert!(workspace.sidebar.state(cx).filter.query.is_empty());
        assert_eq!(
            workspace
                .filter_kept(workspace.sidebar.state(cx), &workspace.chat_sessions.rows(cx))
                .chats
                .len(),
            1
        );
    });
}

/// A session with no project on this computer runs in the empty workspace (`~/nexus`): Recent lists it with the chats,
/// and the projects, the pickers and the keys' order never show that folder as a project.
#[gpui_kit::test]
fn the_empty_workspace_sessions_are_in_recent_not_a_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let summary = serde_json::from_value(serde_json::json!({
            "id": "memo", "projectId": "home", "title": "Draft the launch memo", "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
            "nexusSessions": [], "contextTokens": null, "contextWindow": null,
            "createdAt": 0, "updatedAt": 5, "archived": false
        }))
        .unwrap();
        workspace.projects.push(CodeProject {
            id: "home".into(),
            name: "nexus".into(),
            branch: None,
            pinned: false,
            remotes: vec![],
            machine: None,
            added_at: 9,
            sessions: vec![CodeSession::of(summary)],
            empty_workspace: true,
        });
        let loose: Vec<&str> = workspace
            .loose_sessions()
            .iter()
            .map(|session| session.id.as_str())
            .collect();
        assert_eq!(loose, ["memo"]);
        // Recent is above the projects, so its session is first in the keys' order.
        assert_eq!(
            workspace
                .jump_order(workspace.sidebar.state(cx))
                .first()
                .map(String::as_str),
            Some("memo")
        );
        assert_eq!(
            workspace
                .drawn_code_ids(workspace.sidebar.state(cx))
                .first()
                .map(String::as_str),
            Some("memo")
        );
        // No picker offers it, and New session never lands on it.
        assert!(
            super::super::repo_groups::group_projects(&workspace.projects)
                .iter()
                .all(|group| group.lead.id != "home")
        );
        workspace.open_filter(window, cx);
        workspace.filter_typed("memo".into(), cx);
        let chats = workspace.chat_sessions.rows(cx);
        let kept = workspace.filter_kept(workspace.sidebar.state(cx), &chats);
        assert_eq!(kept.loose.len(), 1);
        assert!(kept.projects.is_empty());
        assert!(
            workspace
                .filter_targets(workspace.sidebar.state(cx), cx)
                .iter()
                .any(|(target, _)| matches!(target, super::Open::Code(id) if id == "memo"))
        );
    });
}

//! The place the chip names, the row "Runs on" checks and the machine a session starts on are one. Another session's
//! cloud machine is used only when the person picks it, and then in a worktree of the new session's own.
use std::sync::Arc;

use core::prelude::v1::test;
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use nexus_desktop_new_session::place::RunPlace;
use nexus_desktop_new_session::workspace_menu::WorkspacePick;
use nexus_remote::machine::Status;
use nexus_workbench::api::HostInfo;

use crate::code::CodeProject;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::new_code::{CodeForm, LaunchMenu};
use crate::workspace::overlay::Overlay;
use crate::workspace::runs::Runs;
use crate::workspace::{Auth, View, Workspace};

const SESSION: &str = "Report the hostname";

fn project(id: &str, repo: &str, machine: Option<&str>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: repo.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec![format!("https://github.com/acme/{repo}")],
        sessions: Vec::new(),
        machine: machine.map(String::from),
        added_at: 1,
        empty_workspace: false,
    }
}

fn connected() -> Status {
    Status::Connected {
        host: HostInfo {
            version: "1.0.0".into(),
            protocol: 1,
            machine: "box".into(),
            org: None,
            features: Vec::new(),
        },
        update: None,
    }
}

/// Signed in, with one server and another session's cloud machine, both answering, and `projects`, whose runners take
/// every call.
fn window(projects: Vec<CodeProject>, cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace._subscriptions.clear();
        workspace
    });
    workspace.update(cx, |workspace, _| {
        workspace.code_form = CodeForm::default();
        workspace.auth = Auth::SignedIn;
        workspace.code_list.loaded = true;
        workspace.servers = vec![crate::machines::ServerView {
            id: "srv".into(),
            name: "build-box".into(),
            ssh: "me@build-box".into(),
            status: connected(),
            busy: 0,
        }];
        let mut cloud = crate::code::cloud_children::tests::machine("cm_1", "cs_1", crate::cloud::CloudState::Ready);
        cloud.status = connected();
        cloud.info.title = Some(SESSION.into());
        workspace.set_cloud_machines(vec![cloud]);
        for project in &projects {
            let runs = Runs::deferred(
                "test-machine",
                Arc::new(|_, _| {
                    let (send, receive) = futures::channel::oneshot::channel();
                    let _ = send.send(Ok(serde_json::Value::Null));
                    receive
                }),
            );
            workspace.code_state.run_fixtures.insert(project.id.clone(), runs);
        }
        workspace.projects = projects;
    });
    (workspace, cx)
}

fn place(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> RunPlace {
    workspace.read_with(cx, super::place)
}

fn server() -> RunPlace {
    RunPlace::Server {
        id: "srv".into(),
        name: "build-box".into(),
    }
}

fn running() -> RunPlace {
    RunPlace::Running {
        machine: "cm_1".into(),
        session: SESSION.into(),
    }
}

/// Opens "Runs on" and clicks its row `selector`.
fn pick(workspace: &Entity<Workspace>, selector: &'static str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Machine));
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let row = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"));
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
}

/// The project and worktree the session starts with.
fn start(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (String, bool) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.submit_code("Fix it".into(), false, window, cx);
        let note = workspace.composer.state(cx).note.clone();
        let View::Code(view) = &workspace.view else {
            panic!("no session started: {note:?}");
        };
        let new = &view.pending.as_ref().expect("it starts").new;
        (new.project_id.clone(), new.worktree)
    })
}

/// The fault: with nothing remembered, the first project was the checkout on another session's cloud machine. The chip
/// named this computer, "Runs on" checked no row, and the session started on that machine.
#[gpui_kit::test]
fn a_new_session_opens_and_starts_on_this_computer(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let projects = vec![
        project("on-cloud", "web", Some("cm_1")),
        project("on-srv", "web", Some("srv")),
        project("local", "web", None),
    ];
    let (workspace, cx) = window(projects, cx);
    // Cloud is left from the session before.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.cloud_ui.on = true;
        workspace.start_new_session(window, cx);
    });
    assert_eq!(place(&workspace, cx), RunPlace::ThisComputer);
    assert_eq!(start(&workspace, cx).0, "local");
}

/// With projects on cloud machines only, it opens with No project here.
#[gpui_kit::test]
fn another_sessions_checkout_is_no_project_to_open_on(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = window(vec![project("on-cloud", "web", Some("cm_1"))], cx);
    workspace.update_in(cx, |workspace, window, cx| workspace.start_new_session(window, cx));
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.code_form.plain);
        assert_eq!(super::start_project_id(workspace), None);
    });
    assert_eq!(place(&workspace, cx), RunPlace::ThisComputer);
}

/// Each row picks the place the chip then names, and the start goes there.
#[gpui_kit::test]
fn each_row_is_where_the_session_starts(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    for (selector, expected, project_id) in [
        ("launch-machine-srv", server(), "on-srv"),
        ("launch-running-cm_1", running(), "on-cloud"),
        ("launch-machine-here", RunPlace::ThisComputer, "local"),
    ] {
        let projects = vec![
            project("local", "web", None),
            // The server's first project is another repository: the picked one's copy wins.
            project("other-srv", "docs", Some("srv")),
            project("on-srv", "web", Some("srv")),
            project("on-cloud", "web", Some("cm_1")),
        ];
        let (workspace, cx) = window(projects, cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_new_code_in("local".into(), window, cx);
        });
        pick(&workspace, selector, cx);
        assert_eq!(place(&workspace, cx), expected);
        assert_eq!(start(&workspace, cx).0, project_id);
    }
}

/// A running machine gives the new session its own worktree, even when the person works in project folders.
#[gpui_kit::test]
fn a_running_machine_never_shares_the_checkout(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let projects = vec![project("local", "web", None), project("on-cloud", "web", Some("cm_1"))];
    let (workspace, cx) = window(projects, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("local".into(), window, cx);
        workspace.code_form.remembered = serde_json::json!({ "workspace": "folder" });
        workspace.code_form.worktree = false;
        assert!(
            !workspace
                .new_session("local".into(), String::new(), Default::default())
                .worktree
        );
    });
    pick(&workspace, "launch-running-cm_1", cx);
    workspace.read_with(cx, |workspace, _| {
        let (picked, offered) = super::workspace_picks(workspace);
        assert_eq!(picked, WorkspacePick::Worktree);
        assert!(!offered.contains(&WorkspacePick::ProjectFolder));
        assert_eq!(
            workspace.code_form.remembered["workspace"], "folder",
            "the next session here keeps the person's own pick"
        );
    });
    assert_eq!(start(&workspace, cx), ("on-cloud".into(), true));
}

/// A repository with no commit has nothing to start a worktree from: the form offers the project folder.
#[gpui_kit::test]
fn a_repository_with_no_commit_offers_the_project_folder(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = window(vec![project("local", "web", None)], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("local".into(), window, cx);
        workspace.code_form.worktree = true;
        let (picked, offered) = super::workspace_picks(workspace);
        assert_eq!(picked, WorkspacePick::Worktree, "a repository with commits");
        assert!(offered.contains(&WorkspacePick::Worktree));
        // Its bases were read and came back empty.
        workspace.code_form.base.project = Some("local".into());
        workspace.code_form.base.bases = Some(Ok(Vec::new()));
        let (picked, offered) = super::workspace_picks(workspace);
        assert_eq!(picked, WorkspacePick::ProjectFolder);
        assert!(!offered.contains(&WorkspacePick::Worktree));
        assert!(
            !workspace
                .new_session("local".into(), String::new(), Default::default())
                .worktree
        );
    });
}

/// A project's "+" whose only copy is on another session's machine gets a machine of its own.
#[gpui_kit::test]
fn a_plus_does_not_join_another_sessions_machine(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = window(vec![project("on-cloud", "web", Some("cm_1"))], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("on-cloud".into(), window, cx);
        let repo = workspace.cloud_ui.repo.as_ref().map(|repo| repo.name.clone());
        assert_eq!(repo.as_deref(), Some("acme/web"));
    });
    assert_eq!(place(&workspace, cx), RunPlace::Cloud);
}

/// No project runs here, whatever project was picked before it.
#[gpui_kit::test]
fn no_project_forgets_the_machine_of_the_last_one(cx: &mut TestAppContext) {
    let (workspace, cx) = window(vec![project("on-srv", "web", Some("srv"))], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("on-srv".into(), window, cx);
    });
    assert_eq!(place(&workspace, cx), server());
    workspace.update(cx, |workspace, _| workspace.code_form.plain = true);
    assert_eq!(place(&workspace, cx), RunPlace::ThisComputer);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(super::start_project_id(workspace), None);
        assert_eq!(workspace.harness_machine(), None);
    });
}

/// A machine that sleeps, or has no checkout to branch from, is not offered.
#[gpui_kit::test]
fn only_a_machine_that_can_take_a_worktree_is_offered(cx: &mut TestAppContext) {
    let (workspace, cx) = window(vec![project("on-cloud", "web", Some("cm_1"))], cx);
    let offered = |workspace: &Entity<Workspace>, cx: &VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| super::running_rows(workspace, cx).len())
    };
    assert_eq!(offered(&workspace, cx), 1);
    workspace.update(cx, |workspace, _| workspace.projects[0].branch = None);
    assert_eq!(offered(&workspace, cx), 0, "no git checkout");
    workspace.update(cx, |workspace, _| {
        workspace.projects[0].branch = Some("main".into());
        workspace.edit_cloud_machines(|machines| machines[0].info.state = crate::cloud::CloudState::Sleeping);
    });
    assert_eq!(offered(&workspace, cx), 0, "asleep");
}

/// A server that has the picked repository says so.
#[gpui_kit::test]
fn a_server_says_when_it_has_a_copy(cx: &mut TestAppContext) {
    let projects = vec![
        project("local", "web", None),
        project("docs", "docs", None),
        project("on-srv", "web", Some("srv")),
    ];
    let (workspace, cx) = window(projects, cx);
    for (picked, says) in [("local", "has a copy of web"), ("docs", "me@build-box")] {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_new_code_in(picked.into(), window, cx);
            let hint = &super::server_rows(workspace, cx)[0].hint;
            assert!(hint.ends_with(says), "{picked}: {hint}");
        });
    }
}

//! The sidebar's Gateway projects in the project menu (`gateway_pick.rs`), against a scripted Backend: every one has a
//! row, the row says where it opens, the pick opens there, and "New project" does not offer a name that is taken.
#[path = "project_writes_harness.rs"]
mod harness;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_desktop_new_session::place::RunPlace;
use nexus_remote::machine::Status;
use nexus_workbench::api::HostInfo;

use super::gateway_pick::{self, Opens};
use super::new_code::LaunchMenu;
use super::overlay::Overlay;
use super::project_menu::{ProjectPick, Section};
use super::{Workspace, run_place};
use crate::code::CodeProject;
use harness::*;

const WEB: &str = "https://github.com/acme/web";

fn on(id: &str, machine: Option<&str>) -> CodeProject {
    CodeProject {
        machine: machine.map(String::from),
        ..folder(id, Some(WEB))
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

/// New session in Gateway mode (projects `web` and `pay`), with a server in `status` and these copies.
fn window(
    copies: Vec<CodeProject>,
    status: Status,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (workspace, backend, cx) = fixture(cx);
    workspace.update(cx, |workspace, _| {
        workspace.servers = vec![crate::machines::ServerView {
            id: "srv".into(),
            name: "build-box".into(),
            ssh: "me@build-box".into(),
            status,
            busy: 0,
        }];
        let mut cloud = crate::code::cloud_children::tests::machine("cm_1", "cs_1", crate::cloud::CloudState::Ready);
        cloud.status = connected();
        workspace.set_cloud_machines(vec![cloud]);
        workspace.projects = copies;
    });
    gateway(&workspace, &backend, "acme", cx);
    workspace.update_in(cx, |workspace, window, cx| workspace.start_new_session(window, cx));
    (workspace, cx)
}

fn search(workspace: &Entity<Workspace>, query: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, _| workspace.cloud_ui.query = query.into());
}

fn web(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> gateway_pick::GatewayPick {
    workspace.read_with(cx, |workspace, cx| {
        gateway_pick::rows(workspace, cx)
            .into_iter()
            .find(|row| row.id == "web")
            .expect("web has a row")
    })
}

fn pick(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> RunPlace {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_project(ProjectPick::Gateway("web".into()), window, cx);
        run_place::place(workspace, cx)
    })
}

/// The fault: a project with no copy here was in the sidebar, and the menu found no project and offered a second one of
/// the same name.
#[gpui_kit::test]
fn a_project_with_no_copy_is_found_and_not_offered_again(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = window(Vec::new(), connected(), cx);
    let name = web(&workspace, cx).name;
    search(&workspace, &name.to_uppercase(), cx);
    workspace.read_with(cx, |workspace, cx| {
        let rows = workspace.project_rows(cx);
        assert!(rows.picks().contains(&ProjectPick::Gateway("web".into())));
        assert!(!rows.new_project, "its name is taken");
    });
    search(&workspace, "something else", cx);
    workspace.read_with(cx, |workspace, cx| assert!(workspace.project_rows(cx).new_project));
}

/// The copy here, then a server's, then Cloud. Another session's machine and a server that does not answer are no copy.
#[gpui_kit::test]
fn a_pick_opens_on_the_nearest_copy(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let server = RunPlace::Server {
        id: "srv".into(),
        name: "build-box".into(),
    };
    let cases = [
        (
            vec![on("on-srv", Some("srv")), on("local", None)],
            connected(),
            RunPlace::ThisComputer,
            None,
        ),
        (
            vec![on("on-cloud", Some("cm_1")), on("on-srv", Some("srv"))],
            connected(),
            server,
            Some("No copy here · opens on build-box"),
        ),
        (
            vec![on("on-srv", Some("srv"))],
            Status::Closed,
            RunPlace::Cloud,
            Some("No copy here · opens on Cloud"),
        ),
        (
            vec![on("on-cloud", Some("cm_1"))],
            connected(),
            RunPlace::Cloud,
            Some("No copy here · opens on Cloud"),
        ),
    ];
    for (copies, status, place, note) in cases {
        let (workspace, cx) = window(copies, status, cx);
        let row = web(&workspace, cx);
        assert_eq!(row.note().map(|(_, line)| line).as_deref(), note);
        assert_eq!(pick(&workspace, cx), place, "{:?}", row.opens);
    }
}

/// A repository of the project's whose copies are all on other sessions' machines has no row of its own: the project's
/// row stands for it. A copy of the person's keeps its row, and is the current one once picked.
#[gpui_kit::test]
fn the_projects_row_stands_for_copies_on_other_sessions_machines(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let repo_rows = |workspace: &Workspace, cx: &gpui_kit::App| {
        let rows = workspace.project_rows(cx);
        let picks = rows.picks();
        assert!(picks.contains(&ProjectPick::Gateway("web".into())));
        let repos = picks.iter().filter(|pick| matches!(pick, ProjectPick::Repo(_))).count();
        (repos, rows.sections[0].0)
    };
    let (workspace, cx) = window(vec![on("on-cloud", Some("cm_1"))], connected(), cx);
    workspace.read_with(cx, |workspace, cx| assert_eq!(repo_rows(workspace, cx).0, 0));
    let (workspace, cx) = window(vec![on("local", None)], connected(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("local".into(), window, cx);
        workspace.leave_cloud(cx);
        assert_eq!(repo_rows(workspace, cx), (1, Section::Current));
    });
}

#[gpui_kit::test]
fn the_menu_draws_where_a_project_opens(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = window(vec![on("on-srv", Some("srv"))], connected(), cx);
    assert!(matches!(web(&workspace, cx).opens, Opens::Copy { .. }));
    workspace.update(cx, |workspace, cx| {
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Project));
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-opens-web").is_some());
}

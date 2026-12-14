//! Cloud by default (`cloud_default.rs`) against a scripted Backend: each state of New session in a Gateway project,
//! the default following the setup status, the pick kept only when the person changed it, a repository start left as
//! it was with projects on and off, a refused start back on this computer with the message, a cloud session placed by
//! its project, and Local mode with no project call.
#[path = "project_writes_harness.rs"]
mod harness;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::cloud_default::{InProject, RunDefault, Why};
use super::new_code::LaunchMenu;
use super::overlay::{Overlay, OverlaySlot as _};
use super::project_page::Tab;
use super::{View, Workspace};
use crate::cloud::CloudRepo;
use crate::code::CodeProject;
use crate::projects_mode::Mode;
use harness::*;
use nexus_client::projects::setup;

/// The harness's window, which also follows the projects model for the cloud default, as outside tests.
fn window(
    cx: &mut TestAppContext,
) -> (
    Entity<Workspace>,
    std::sync::Arc<BackendFixture>,
    &mut VisualTestContext,
) {
    let (workspace, backend, cx) = fixture(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let projects_mode = workspace.org_scope.projects_mode.clone();
        let follow = cx.observe_in(&projects_mode, window, |this, _, window, cx| {
            this.follow_cloud_default(window, cx)
        });
        workspace._subscriptions.push(follow);
    });
    (workspace, backend, cx)
}

fn status(value: &str) -> serde_json::Value {
    json!({"status": value, "currentVersion": 4, "verifiedVersion": 4})
}

/// Gateway mode with the seeded list (`web`, `pay`), each project's status as given, and this computer's folders: each
/// project's own folder is linked to it.
fn gateway_ready(
    workspace: &Entity<Workspace>,
    backend: &BackendFixture,
    web: &str,
    pay: &str,
    cx: &mut VisualTestContext,
) {
    workspace.update(cx, |workspace, _| {
        workspace.projects = folders();
        workspace.groups.groups.set_gateway_link("f-web", "web");
        workspace.groups.groups.set_gateway_link("f-pay", "pay");
    });
    gateway(workspace, backend, "acme", cx);
    answer(backend, &setup("web"), Ok(status(web)), cx);
    answer(backend, &setup("pay"), Ok(status(pay)), cx);
}

fn folders() -> Vec<CodeProject> {
    vec![
        folder("f-web", Some("https://github.com/acme/web")),
        folder("f-pay", Some("https://github.com/acme/payments")),
        folder("f-notes", Some("https://github.com/acme/notes")),
    ]
}

fn open_in(workspace: &Entity<Workspace>, folder: &str, cx: &mut VisualTestContext) {
    let folder = folder.to_string();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in(folder, window, cx)
    });
    cx.run_until_parked();
}

/// Answers the status read New session asks for, when one waits.
fn reread(backend: &BackendFixture, id: &str, value: &str, cx: &mut VisualTestContext) {
    if waits(backend, &setup(id)) {
        answer(backend, &setup(id), Ok(status(value)), cx);
    }
}

fn on_cloud(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| workspace.cloud_ui.on)
}

fn project_start(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.project_start(cx).map(|project| project.id)
    })
}

/// Where a new session in `project` runs when nobody picked, as the window sees it.
fn run_default(workspace: &Workspace, project: &InProject, cx: &gpui_kit::App) -> RunDefault {
    let mode = workspace.org_scope.projects_mode.read(cx);
    super::cloud_default::run_default(project, mode, &workspace.groups.groups)
}

fn chip(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.default_chip(cx).map(|chip| chip.to_string())
    })
}

/// A project whose setup is not checked: Runs on says where its new sessions run until it is, and offers the button
/// to its setup page. The button's click is the row's own action, invoked here as the click would
/// (`project_page_tests.rs`): a test frame gives the menu's anchored layer no place a synthetic click finds.
#[gpui_kit::test]
fn a_setup_not_checked_says_where_new_sessions_run_and_offers_its_setup(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "unknown", cx);
    open_in(&workspace, "f-pay", cx);
    reread(&backend, "pay", "unknown", cx);
    // The runs-on chip's menu, drawn settled: a test frame has no animation to run.
    workspace.update_in(cx, |workspace, _, cx| {
        cx.set_reduce_motion(true);
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Machine));
        cx.notify();
    });
    cx.run_until_parked();
    // A menu opens below its chip on its first frame and takes its measured side after (`menu_side.rs`).
    for _ in 0..3 {
        draw(cx);
        cx.run_until_parked();
    }
    assert!(
        cx.debug_bounds("launch-cloud-default-blocked").is_some(),
        "the line says new sessions run on this computer until the setup is checked"
    );
    assert!(
        cx.debug_bounds("launch-cloud-default-setup").is_some(),
        "the button to the project's setup"
    );
    let open = workspace
        .update(cx, |workspace, cx| {
            workspace.default_row(cx).and_then(|row| row.open_setup)
        })
        .expect("the line's button");
    cx.update(|window, cx| open(window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert!(
            workspace.overlay.launch_menu().is_none(),
            "the page takes the main area, so Runs on closes"
        );
        let page = workspace.org_scope.project_ui.page().expect("the project's page");
        assert_eq!(page.read(cx).tab, Tab::Setup, "the button opens Setup");
    });
}

#[gpui_kit::test]
fn a_cloud_ready_project_starts_in_the_cloud_with_no_choice(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "unknown", cx);
    open_in(&workspace, "f-web", cx);
    reread(&backend, "web", "ok", cx);
    assert!(on_cloud(&workspace, cx), "Cloud ready: the cloud, with no pick");
    assert_eq!(
        project_start(&workspace, cx).as_deref(),
        Some("web"),
        "Gateway starts it from the project"
    );
    assert_eq!(
        chip(&workspace, cx).as_deref(),
        Some("Web App's default"),
        "board N-READY-B"
    );
    workspace.read_with(cx, |workspace, _| {
        let repo = workspace.cloud_ui.repo.as_ref().map(|repo| repo.url.clone());
        assert_eq!(
            repo.as_deref(),
            Some("https://github.com/acme/web"),
            "the folder's own repository"
        );
    });
}

#[gpui_kit::test]
fn each_status_but_ready_runs_here(cx: &mut TestAppContext) {
    for (state, why) in [
        ("unknown", Why::NotReady),
        ("verifying", Why::NotReady),
        ("failed", Why::NotReady),
    ] {
        // A fixed agent catalog: New session reads none from the code thread.
        let _agents = crate::code_run::fixture_agents(Vec::new());
        let (workspace, backend, cx) = window(cx);
        gateway_ready(&workspace, &backend, "ok", state, cx);
        open_in(&workspace, "f-pay", cx);
        reread(&backend, "pay", state, cx);
        assert!(!on_cloud(&workspace, cx), "{state}: this computer");
        assert_eq!(project_start(&workspace, cx), None);
        workspace.read_with(cx, |workspace, cx| {
            let project = workspace.cloud_ui.project.clone().expect("in the project");
            assert_eq!(run_default(workspace, &project, cx), RunDefault::Here(why), "{state}");
            let mode = workspace.org_scope.projects_mode.read(cx);
            let row = workspace
                .cloud_ui
                .default_row(mode, &workspace.groups.groups)
                .expect("the project's row");
            assert!(row.1.is_some(), "{state}: the row is greyed with why");
            assert_eq!(row.1, Some(why), "{state}: why it runs here");
        });
    }
}

#[gpui_kit::test]
fn the_default_flips_when_the_setup_is_checked(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "verifying", "unknown", cx);
    open_in(&workspace, "f-web", cx);
    assert!(!on_cloud(&workspace, cx), "verifying: here meanwhile");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("Fix the login".to_string(), window, cx));
        workspace.sync_draft(window, cx);
    });
    // The read New session asked for answers: checked.
    answer(&backend, &setup("web"), Ok(status("ok")), cx);
    assert!(
        on_cloud(&workspace, cx),
        "the default follows the status while nobody picked"
    );
    // What a frame does first: the draft follows the place. (No draw: a frame wakes the code thread.)
    workspace.update_in(cx, |workspace, window, cx| workspace.sync_draft(window, cx));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.text.read(cx).value().to_string(),
            "Fix the login",
            "what was typed follows the session to the cloud"
        );
    });
    assert_eq!(chip(&workspace, cx).as_deref(), Some("Web App's default"));
}

/// The draft follows the view when the Workspace changes, with no frame and no call to `sync_draft`: a session
/// opened from New session shows its own (empty) draft, and New session's comes back with it.
#[gpui_kit::test]
fn the_draft_follows_the_view_without_a_frame(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "unknown", cx);
    open_in(&workspace, "f-web", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("Fix the login".to_string(), window, cx));
        cx.notify();
    });
    cx.run_until_parked();
    let text = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.composer.text.read(cx).value().to_string())
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::Code(crate::workspace::code_view::CodeView::new("s-draft".into(), window, cx));
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(text(&workspace, cx), "", "the session shows its own draft");
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.view = View::NewCode;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(text(&workspace, cx), "Fix the login", "New session's draft comes back");
}

#[gpui_kit::test]
fn a_pick_is_kept_only_when_it_changes_the_default(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "unknown", cx);
    // "This computer" in a project whose default is already here: nothing kept.
    open_in(&workspace, "f-pay", cx);
    reread(&backend, "pay", "unknown", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_picked(false, cx);
        workspace.run_on(None, window, cx);
    });
    workspace.read_with(cx, |workspace, _| {
        assert!(
            !workspace.groups.groups.runs_here("pay"),
            "the same as the default: not kept"
        );
    });
    // "This computer" in a Cloud ready project: kept for it.
    open_in(&workspace, "f-web", cx);
    reread(&backend, "web", "ok", cx);
    assert!(on_cloud(&workspace, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_picked(false, cx);
        workspace.run_on(None, window, cx);
    });
    assert!(!on_cloud(&workspace, cx));
    workspace.read_with(cx, |workspace, _| assert!(workspace.groups.groups.runs_here("web")));
    // The next new session there runs here, and says why.
    open_in(&workspace, "f-web", cx);
    reread(&backend, "web", "ok", cx);
    assert!(!on_cloud(&workspace, cx), "the kept pick holds");
    workspace.read_with(cx, |workspace, cx| {
        let project = workspace.cloud_ui.project.clone().expect("in the project");
        assert_eq!(run_default(workspace, &project, cx), RunDefault::Here(Why::Kept));
    });
    // The project's row brings the default back, and the kept pick goes.
    workspace.update_in(cx, |workspace, window, cx| workspace.pick_project_default(window, cx));
    cx.run_until_parked();
    assert!(on_cloud(&workspace, cx));
    assert_eq!(project_start(&workspace, cx).as_deref(), Some("web"));
    workspace.read_with(cx, |workspace, _| assert!(!workspace.groups.groups.runs_here("web")));
}

#[gpui_kit::test]
fn a_repository_start_stays_as_it_was_with_projects_on(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "ok", cx);
    // acme/notes is in no project: Cloud runs the repository alone, through Gateway's sessions.
    open_in(&workspace, "f-notes", cx);
    assert!(!on_cloud(&workspace, cx), "no project: this computer, as before");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_picked(true, cx);
        workspace.pick_cloud(window, cx);
    });
    assert!(on_cloud(&workspace, cx));
    assert_eq!(
        project_start(&workspace, cx),
        None,
        "a repository alone never starts from a project"
    );
    // Another repository picked from the menu inside a ready project starts from that repository alone.
    open_in(&workspace, "f-web", cx);
    reread(&backend, "web", "ok", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let repo = CloudRepo {
            name: "acme/notes".into(),
            url: "https://github.com/acme/notes".into(),
            private: false,
            pushed_at: None,
        };
        workspace.pick_repo(repo, window, cx);
    });
    assert_eq!(project_start(&workspace, cx), None);
}

#[gpui_kit::test]
fn local_mode_makes_no_project_start_and_no_project_call(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    workspace.update(cx, |workspace, _| workspace.projects = folders());
    crate::projects_mode::save(&scope("solo", "p1"), Mode::Local).unwrap();
    read(&workspace, account("solo", "p1"), cx);
    answer(&backend, PROBE_PATH, refused(404, "not_found"), cx);
    let from = backend.waiting().len();
    open_in(&workspace, "f-web", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_picked(true, cx);
        workspace.pick_cloud(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        project_start(&workspace, cx),
        None,
        "Local mode: a repository start, as before"
    );
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.cloud_ui.project.is_none(), "no Gateway project in Local mode");
        assert!(!workspace.groups.groups.runs_here("web"), "no write");
    });
    let calls: Vec<String> = backend.waiting().into_iter().skip(from).collect();
    assert!(
        calls.iter().all(|path| !path.starts_with(PROBE_PATH)),
        "no /v1/projects call: {calls:?}"
    );
}

#[gpui_kit::test]
fn a_refused_start_comes_back_here_with_the_message(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "unknown", cx);
    open_in(&workspace, "f-web", cx);
    reread(&backend, "web", "ok", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("Fix the login".to_string(), window, cx));
        let line = crate::cloud::project_start::refusal(&nexus_cloud::Error::Api {
            status: 409,
            code: "github_connection_required".into(),
            message: "raw".into(),
        });
        workspace.project_start_refused("draft-1", None, line, window, cx);
    });
    // What a frame does first: the draft follows the place.
    workspace.update_in(cx, |workspace, window, cx| workspace.sync_draft(window, cx));
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.cloud_ui.on, "this computer");
        assert_eq!(workspace.code_form.project.as_deref(), Some("f-web"), "the folder here");
        assert_eq!(
            workspace.composer.text.read(cx).value().to_string(),
            "Fix the login",
            "the message is kept"
        );
        let note = workspace
            .composer
            .state(cx)
            .note
            .clone()
            .map(|note| note.to_string())
            .unwrap_or_default();
        assert!(note.contains("Connect GitHub"), "{note}");
        assert!(
            !workspace.groups.groups.runs_here("web"),
            "a refusal is not the person's pick"
        );
    });
}

#[gpui_kit::test]
fn a_project_session_shows_in_its_project_and_is_not_local(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = window(cx);
    gateway_ready(&workspace, &backend, "ok", "ok", cx);
    // acme/shared-ui is in both projects: by its repository the machine has no group.
    let mut machine = folder("cloud-1", Some("https://github.com/acme/shared-ui"));
    machine.machine = Some("cm_1".into());
    machine.sessions = vec![super::session_keys::tests::session("th_1")];
    workspace.update(cx, |workspace, _| workspace.projects.push(machine.clone()));
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.gateway_view(cx).expect("Gateway mode");
        assert_eq!(view.owner(&machine), None, "two projects list its repository");
    });
    // Started from Payments API here: placed by the project.
    workspace.update(cx, |workspace, _| {
        workspace.groups.groups.set_gateway_machine("cm_1", "pay");
    });
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.gateway_view(cx).expect("Gateway mode");
        assert_eq!(view.owner(&machine).as_deref(), Some("pay"));
        assert_eq!(
            view.session_here("th_1"),
            Some(false),
            "no \"local\" tag on a cloud session"
        );
    });
}

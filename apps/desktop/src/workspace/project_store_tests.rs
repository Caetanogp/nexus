//! The window's Gateway projects (`models/gateway_projects.rs`) against a scripted Backend, drawn: GPUI only checks a
//! view's parts (one hover style per element, for one) when they draw.
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use std::sync::Arc;

use futures::channel::mpsc;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_client::projects::{LIST as PROBE_PATH, one};
use serde_json::{Value, json};
use test_backend::BackendFixture;

use super::super::gateway_project_delete::GatewayDelete;
use super::super::overlay::{Overlay, OverlaySlot as _};
use super::super::{Auth, Workspace, machine_source::MachineSource};
use crate::code::CodeProject;
use crate::gateway::{Account, Verb};
use crate::models::gateway_projects::{REFRESH, RETRY, refresh_after};
use crate::projects_mode::Mode;

fn account(org: &str, person: &str) -> Account {
    let mut account = Account::from_json(&json!({
        "tenant": {"id": org, "slug": org, "name": "Acme", "kind": "organization"},
        "user": {"id": person, "email": "reader@example.test"}
    }))
    .expect("account");
    account.person_id = Some(person.into());
    account
}

fn scope(org: &str, person: &str) -> String {
    format!("https://gateway.example.test|{person}|{org}")
}

fn list(names: &[(&str, &str, &[&str])]) -> Value {
    json!({
        "data": names.iter().map(|(id, name, repos)| json!({
            "id": id, "name": name, "role": "admin", "ownerKind": "org",
            "repos": repos.iter().map(|full| json!({"repoKey": "github:1", "fullName": full})).collect::<Vec<_>>()
        })).collect::<Vec<_>>()
    })
}

fn seeded() -> Value {
    list(&[
        ("web", "Web App", &["acme/web", "acme/web-e2e"]),
        ("pay", "Payments API", &["acme/payments"]),
    ])
}

fn folder(id: &str, remote: Option<&str>, pinned: bool) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned,
        remotes: remote.map(String::from).into_iter().collect(),
        sessions: Vec::new(),
        machine: None,
        added_at: 1,
        empty_workspace: false,
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, Arc<BackendFixture>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let gate = backend.clone();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(gate, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = Task::ready(());
        workspace._subscriptions.clear();
        // The window follows its projects model, as it does outside tests.
        let projects_mode = workspace.org_scope.projects_mode.clone();
        workspace
            ._subscriptions
            .extend(Workspace::follow_projects(&projects_mode, cx));
        // And what its sidebar asks of it (`SidebarEvent`).
        let sidebar = workspace.sidebar.view.clone();
        workspace._subscriptions.push(cx.subscribe_in(
            &sidebar,
            window,
            |this, _, event: &super::super::sidebar::SidebarEvent, window, cx| this.on_sidebar_event(event, window, cx),
        ));
        workspace.auth = Auth::SignedIn;
        workspace
    });
    (workspace, backend, cx)
}

fn read(workspace: &Entity<Workspace>, account: Account, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects_account_read(&account, cx);
        workspace.org_scope.put_account(Some(account), cx);
        cx.notify();
    });
    cx.run_until_parked();
}

fn answer(backend: &BackendFixture, value: nexus_client::Result<Value>, cx: &mut VisualTestContext) {
    let pending = backend.take(PROBE_PATH);
    let _ = pending.answer.send(value);
    cx.run_until_parked();
}

fn offline() -> nexus_client::Result<Value> {
    Err(nexus_client::Error::Transport(nexus_client::Transport::Unreachable(
        "offline".into(),
    )))
}

fn status(code: u16) -> nexus_client::Result<Value> {
    Err(nexus_client::error::failed_answer(code, r#"{"error":{"code":"x","message":"x"}}"#).into())
}

fn names(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        let mode = workspace.org_scope.projects_mode.read(cx);
        mode.gateway_projects()
            .map(|listed| listed.projects.iter().map(|project| mode.name_of(project)).collect())
            .unwrap_or_default()
    })
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}

fn probes(backend: &BackendFixture) -> usize {
    backend
        .pending
        .lock()
        .unwrap()
        .iter()
        .filter(|pending| pending.path == PROBE_PATH && !pending.answer.is_canceled())
        .count()
}

#[gpui_kit::test]
fn the_saved_list_draws_at_once_then_the_read_replaces_it(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("snap", "p1"), Mode::Gateway).unwrap();
    backend.save(PROBE_PATH, list(&[("web", "Web App", &["acme/web"])]), 1_000);
    read(&workspace, account("snap", "p1"), cx);
    assert_eq!(
        names(&workspace, cx),
        ["Web App"],
        "the saved list, before the read answers"
    );
    assert!(drawn(cx, "project-gw:web"));
    answer(&backend, Ok(seeded()), cx);
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.projects_offline(cx));
        let mode = workspace.org_scope.projects_mode.read(cx);
        assert!(mode.gateway_projects().unwrap().read_at_ms > 1_000);
        // A good read is read again a few minutes later; one that could not reach the Gateway, soon.
        assert!(mode.refresh_scheduled());
    });
    assert_eq!(refresh_after(false), REFRESH);
    assert_eq!(refresh_after(true), RETRY);
    assert!(RETRY < REFRESH);
    assert_eq!(probes(&backend), 0);
}

#[gpui_kit::test]
fn an_answer_for_another_account_is_dropped(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("drop-a", "p1"), Mode::Gateway).unwrap();
    crate::projects_mode::save(&scope("drop-b", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("drop-a", "p1"), cx);
    let left = backend.take(PROBE_PATH);
    // Another organization, with a saved list of its own.
    *backend.marker.lock().unwrap() = Some("account-b".into());
    backend.save(PROBE_PATH, list(&[("b1", "B only", &[])]), 2_000);
    read(&workspace, account("drop-b", "p1"), cx);
    assert_eq!(names(&workspace, cx), ["B only"]);
    let _ = left.answer.send(Ok(seeded()));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B only"], "A's answer changes nothing in B");
    // A's saved read is never B's either.
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.account_gateway().unwrap().saved(PROBE_PATH).is_some());
    });
    *backend.marker.lock().unwrap() = Some("account-a".into());
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.account_gateway().unwrap().saved(PROBE_PATH).is_none());
    });
}

#[gpui_kit::test]
fn offline_the_saved_list_shows_with_its_line_and_writes_are_off(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("off", "p1"), Mode::Gateway).unwrap();
    backend.save(PROBE_PATH, seeded(), 1_000);
    read(&workspace, account("off", "p1"), cx);
    answer(&backend, offline(), cx);
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.projects_offline(cx));
        assert_eq!(
            workspace.org_scope.projects_mode.read(cx).mode(),
            Mode::Gateway,
            "the mode stays"
        );
    });
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
    assert!(drawn(cx, "projects-offline"));
    // A rename offline sends nothing, and nothing is queued.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.rename_gateway_project("web", "Web".into(), cx)
    });
    cx.run_until_parked();
    assert!(
        !backend
            .pending
            .lock()
            .unwrap()
            .iter()
            .any(|pending| pending.path.starts_with(&one("")))
    );
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
    // The menu still opens the project page, which says what it cannot load offline.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(Overlay::ProjectMenu("gw:web".into()));
        cx.notify();
    });
    assert!(drawn(cx, "project-settings"));
    assert!(!drawn(cx, "projects:off"), "no note: the row opens the page");
    // It tries again (`refresh_after`, soon offline), and the line goes when the Gateway answers.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, Ok(seeded()), cx);
    assert!(!drawn(cx, "projects-offline"));
}

#[gpui_kit::test]
fn an_offline_start_with_no_account_read_draws_the_last_account_s_list(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    // An earlier run read this sign-in's account: Gateway mode, with a saved list.
    *backend.marker.lock().unwrap() = Some("account-offline".into());
    crate::projects_mode::save(&scope("cold-off", "p1"), Mode::Gateway).unwrap();
    crate::projects_mode::remember(
        "https://gateway.example.test",
        "account-offline",
        &scope("cold-off", "p1"),
    )
    .unwrap();
    backend.save(PROBE_PATH, seeded(), 1_000);
    // This run: signed in, and the account read never answers.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_signed_in(cx));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
    answer(&backend, offline(), cx);
    assert!(drawn(cx, "projects-offline"));
    assert!(drawn(cx, "project-gw:web"));
    // Its menu has the Gateway's parts, with no account read; they open the page.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(Overlay::ProjectMenu("gw:web".into()));
        cx.notify();
    });
    assert!(drawn(cx, "project-settings"));
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.overlay.close_project_menu();
        cx.notify();
    });
    // The account read, when it comes, keeps all of it: the same scope.
    read(&workspace, account("cold-off", "p1"), cx);
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
}

#[gpui_kit::test]
fn a_first_start_with_nothing_saved_shows_skeleton_rows(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("cold", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("cold", "p1"), cx);
    assert!(drawn(cx, "projects-loading"));
    answer(&backend, Ok(seeded()), cx);
    assert!(!drawn(cx, "projects-loading"));
    assert!(drawn(cx, "project-gw:pay"));
}

#[gpui_kit::test]
fn the_rows_wait_for_this_computers_first_read_and_then_arrive_together(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("cold", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("cold", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    // The Gateway list is in, but this computer's projects and sessions are still being read: one skeleton, no rows
    // that show empty and then fill.
    workspace.update(cx, |workspace, cx| {
        workspace.code_scope = Some("scope".into());
        workspace.code_list.loaded = false;
        cx.notify();
    });
    assert!(drawn(cx, "projects-loading"));
    assert!(!drawn(cx, "project-gw:pay"));
    workspace.update(cx, |workspace, cx| {
        workspace.code_list.loaded = true;
        cx.notify();
    });
    assert!(!drawn(cx, "projects-loading"));
    assert!(drawn(cx, "project-gw:pay"));
}

fn machine(id: &str, repo: &str, status: nexus_remote::machine::Status) -> crate::machines::CloudView {
    crate::machines::CloudView {
        id: id.into(),
        info: crate::cloud::CloudInfo {
            provider: "nexus".into(),
            size: "small".into(),
            vcpu: None,
            memory_gb: None,
            state: crate::cloud::CloudState::Ready,
            error: None,
            sleeping_since: None,
            session_id: Some(format!("s-{id}")),
            title: Some("Fix login redirect".into()),
            queued_until: None,
            stop_reason: None,
            repo: Some(format!("https://github.com/{repo}")),
            thread_id: None,
        },
        status,
        progress: None,
        read: false,
    }
}

#[gpui_kit::test]
fn one_group_s_cloud_sessions_load_or_fail_alone(cx: &mut TestAppContext) {
    use nexus_remote::machine::Status;
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("slow", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("slow", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    let unnamed = |status| {
        let mut machine = machine("m1", "acme/web", status);
        machine.info.title = None;
        machine
    };
    // Web App's one cloud session has no name yet and connects: one grey row; Payments API draws as it is.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-pay", Some("https://github.com/acme/payments"), false)];
        workspace.set_cloud_machines(vec![unnamed(Status::Connecting { attempt: 1 })]);
        cx.notify();
    });
    assert!(drawn(cx, "cloud-skeleton"));
    assert!(drawn(cx, "project-gw:pay"));
    assert!(!drawn(cx, "cloud-failed"));
    // A second one with a name has its row, and no grey row stands beside it.
    workspace.update_in(cx, |workspace, _, cx| {
        let named = machine("m2", "acme/web", Status::Connecting { attempt: 1 });
        workspace.edit_cloud_machines(|machines| machines.push(named));
        cx.notify();
    });
    assert!(drawn(cx, "code-s-m2-title"));
    assert!(drawn(cx, "code-s-m1-title"));
    assert!(!drawn(cx, "cloud-skeleton"));
    // Its link tries again on its own: still loading, not lost.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.set_cloud_machines(vec![unnamed(Status::Unreachable {
            error: "refused".into(),
            retry_in_secs: 30,
        })]);
        cx.notify();
    });
    assert!(drawn(cx, "cloud-skeleton"));
    assert!(!drawn(cx, "cloud-failed"));
    // Its link gave up: one line with Retry, in that group only. A named one keeps its row.
    let lost = || Status::Unreachable {
        error: "refused".into(),
        retry_in_secs: 0,
    };
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.set_cloud_machines(vec![unnamed(lost()), machine("m2", "acme/web", lost())]);
        cx.notify();
    });
    assert!(!drawn(cx, "cloud-skeleton"));
    assert!(drawn(cx, "cloud-failed"));
    assert!(drawn(cx, "code-s-m2-title"));
    assert!(drawn(cx, "project-gw:pay"));
}

#[gpui_kit::test]
fn a_synced_machine_s_session_files_by_gateway_s_repository(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("sync", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("sync", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    // Gateway's sync added the machine: this device saved no repository, and Gateway's row names it.
    let mut synced = machine(
        "m1",
        "acme/web",
        nexus_remote::machine::Status::Connecting { attempt: 1 },
    );
    synced.info.repo = None;
    let row = nexus_client::sessions::Session {
        id: "s-m1".into(),
        repo: Some("acme/web".into()),
        ..Default::default()
    };
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.code_state.gateway_tree.answered(Some(vec![row]));
        workspace.set_cloud_machines(vec![synced]);
        cx.notify();
    });
    assert!(drawn(cx, "code-s-m1-title"));
    let inside = workspace.read_with(cx, |workspace, cx| {
        workspace.unread_in(&["github.com/acme/web".into()], false, cx).sessions
    });
    assert_eq!(inside.len(), 1, "the row draws in Web App's group");
    assert!(!drawn(cx, "cloud-project"), "no Cloud project");
}

#[gpui_kit::test]
fn a_refused_rename_comes_back_with_its_line(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("rename", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("rename", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.rename_gateway_project("pay", "Payments".into(), cx)
    });
    assert_eq!(names(&workspace, cx), ["Web App", "Payments"], "it shows at once");
    let write = backend.take(&one("pay"));
    assert_eq!(write.verb, Verb::Patch);
    assert_eq!(write.body, Some(json!({"name": "Payments"})));
    let _ = write.answer.send(status(409));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"], "rolled back");
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.org_scope.projects_mode.read(cx).error_of("pay").as_deref(),
            Some("Couldn't rename to Payments. That name is taken in Acme.")
        );
    });
    assert!(drawn(cx, "project-error"));
    // The next action on the sidebar clears it.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace
            .sidebar
            .edit(cx, |sidebar, cx| sidebar.fold_project("gw:web", true, cx))
    });
    cx.run_until_parked();
    assert!(!drawn(cx, "project-error"));
    // A rename the Gateway takes keeps its name.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.rename_gateway_project("pay", "Payments".into(), cx)
    });
    let write = backend.take(&one("pay"));
    let _ = write
        .answer
        .send(Ok(json!({"id": "pay", "name": "Payments", "repos": []})));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["Web App", "Payments"]);
}

/// An agent's link whose save failed answers the failure, and its retry writes the link, though the window shows it.
#[gpui_kit::test]
fn an_agent_link_retried_after_a_failed_save_reaches_the_file(cx: &mut TestAppContext) {
    use nexus_workbench::app_actions::WindowCommand;
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("agent-retry", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("agent-retry", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.load_groups("agent-retry", None);
        workspace.projects = vec![folder("l-mine", Some("https://github.com/me/notes"), false)];
        let link = WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: "web".into(),
            restore: false,
            if_rev: None,
        };
        crate::workspace::sidebar_groups::FAIL_NEXT_SAVE.with(|fail| fail.set(true));
        assert!(workspace.on_window_command(&link, window, cx).is_err());
        assert_eq!(
            crate::project_groups::load("agent-retry")
                .unwrap()
                .gateway_link("l-mine"),
            None
        );
        let retry = workspace.on_window_command(&link, window, cx).expect("the retry");
        assert_eq!(retry["changed"], true, "the retry wrote the link");
        assert_eq!(
            retry["was"],
            Value::Null,
            "the folder was in no project on disk, so the retry's undo takes it out"
        );
        assert_eq!(
            crate::project_groups::load("agent-retry")
                .unwrap()
                .gateway_link("l-mine"),
            Some("web")
        );
    });
}

/// An undo carries the revision the change left the folder at (`if_rev`): after a newer move made in another window it
/// changes nothing, though this window still shows the folder as the undone change left it. The move's own undo runs.
#[gpui_kit::test]
fn an_undo_after_a_newer_move_changes_nothing(cx: &mut TestAppContext) {
    use nexus_workbench::app_actions::WindowCommand;
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("agent-undo", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("agent-undo", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.load_groups("agent-undo", None);
        workspace.projects = vec![folder("l-mine", Some("https://github.com/me/notes"), false)];
        let link = WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: "web".into(),
            restore: false,
            if_rev: None,
        };
        let first = workspace.on_window_command(&link, window, cx).expect("linked");
        let first_rev = first["rev"].as_u64().expect("a revision");
        // Another window moves the folder on: this one still shows it in web, at the first link's revision.
        let mut other = crate::project_groups::load("agent-undo").unwrap();
        other.set_gateway_link("l-mine", "pay");
        let moved_rev = crate::project_groups::save("agent-undo", &other)
            .unwrap()
            .gateway_link_rev("l-mine")
            .expect("a revision");
        assert_eq!(workspace.groups.groups.gateway_link_rev("l-mine"), Some(first_rev));
        // The first link's undo (out of every project) would undo the move too.
        let undo_first = WindowCommand::UnlinkFolder {
            project_id: "l-mine".into(),
            if_rev: Some(first_rev),
        };
        assert!(workspace.on_window_command(&undo_first, window, cx).is_err());
        assert_eq!(
            crate::project_groups::load("agent-undo")
                .unwrap()
                .gateway_link("l-mine"),
            Some("pay"),
            "the newer move stays"
        );
        // The move's undo puts the folder back in web.
        let undo_move = WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: "web".into(),
            restore: true,
            if_rev: Some(moved_rev),
        };
        let out = workspace
            .on_window_command(&undo_move, window, cx)
            .expect("the folder is as the move left it");
        assert_eq!(
            (out["was"].as_str(), out["changed"].as_bool()),
            (Some("pay"), Some(true))
        );
        assert_eq!(
            crate::project_groups::load("agent-undo")
                .unwrap()
                .gateway_link("l-mine"),
            Some("web")
        );
    });
}

/// D167 (#2093 blocker): an undo whose save fails leaves no pick behind, so a later change in this window cannot save
/// it over a newer pick another window made.
#[gpui_kit::test]
fn a_failed_undo_leaves_nothing_to_save_later(cx: &mut TestAppContext) {
    use nexus_workbench::app_actions::WindowCommand;
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("agent-undo-fail", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("agent-undo-fail", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.load_groups("agent-undo-fail", None);
        workspace.projects = vec![
            folder("l-mine", Some("https://github.com/me/notes"), false),
            folder("l-two", Some("https://github.com/me/two"), false),
        ];
        let link = |local: &str, gateway: &str| WindowCommand::LinkFolder {
            project_id: local.into(),
            gateway_project_id: gateway.into(),
            restore: false,
            if_rev: None,
        };
        workspace
            .on_window_command(&link("l-mine", "web"), window, cx)
            .expect("linked");
        let moved = workspace
            .on_window_command(&link("l-mine", "pay"), window, cx)
            .expect("moved");
        let undo_move = WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: "web".into(),
            restore: true,
            if_rev: moved["rev"].as_u64(),
        };
        crate::workspace::sidebar_groups::FAIL_NEXT_SAVE.with(|fail| fail.set(true));
        assert!(workspace.on_window_command(&undo_move, window, cx).is_err());
        assert_eq!(workspace.groups.groups.gateway_link("l-mine"), Some("pay"));
        assert!(!workspace.groups.groups.pick_unsaved("l-mine"));
        // Another window moves the folder on; then this one links another folder.
        let mut other = crate::project_groups::load("agent-undo-fail").unwrap();
        other.set_gateway_link("l-mine", "ci");
        crate::project_groups::save("agent-undo-fail", &other).unwrap();
        workspace
            .on_window_command(&link("l-two", "web"), window, cx)
            .expect("linked");
        assert_eq!(
            crate::project_groups::load("agent-undo-fail")
                .unwrap()
                .gateway_link("l-mine"),
            Some("ci"),
            "the failed undo's pick did not come back over the newer one"
        );
    });
}

/// An agent's `project.link_folder` puts a folder in a listed project as Import's Link does, and its unlink takes it
/// out; each answers the project it was in, which the undo goes back to.
#[gpui_kit::test]
fn an_agent_links_a_folder_to_a_listed_project_and_unlinks_it(cx: &mut TestAppContext) {
    use nexus_workbench::app_actions::WindowCommand;
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("agent-links", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("agent-links", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        // This fixture reads no account into the window, so its organization's groups are read here.
        workspace.load_groups("agent-links", None);
        workspace.projects = vec![folder("l-mine", Some("https://github.com/me/notes"), false)];
        let link = |gateway: &str| WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: gateway.into(),
            restore: false,
            if_rev: None,
        };
        let first = workspace.on_window_command(&link("web"), window, cx).expect("linked");
        assert_eq!(first["was"], Value::Null);
        assert_eq!(first["changed"], true);
        assert_eq!(first["scope"], json!(scope("agent-links", "p1")));
        assert_eq!(
            first["repo_key"], "github.com/me/notes",
            "the answer names the link's repository, which the action's keep() writes to the store"
        );
        assert_eq!(workspace.groups.groups.gateway_link("l-mine"), Some("web"));
        // This window read its picks before another one linked the folder: the next change starts from the file.
        workspace.groups.groups = crate::project_groups::Groups::default();
        let moved = workspace.on_window_command(&link("pay"), window, cx).expect("moved");
        assert_eq!(moved["was"], "web");
        let again = workspace.on_window_command(&link("pay"), window, cx).expect("the same");
        assert_eq!(again["changed"], false);
        let refused = workspace.on_window_command(&link("nope"), window, cx);
        assert!(refused.is_err(), "an unlisted project");
        let unlink = WindowCommand::UnlinkFolder {
            project_id: "l-mine".into(),
            if_rev: None,
        };
        let out = workspace.on_window_command(&unlink, window, cx).expect("unlinked");
        assert_eq!(
            (out["was"].as_str(), out["changed"].as_bool()),
            (Some("pay"), Some(true))
        );
        assert_eq!(workspace.groups.groups.gateway_link("l-mine"), None);
        // The undo of an unlink puts back a pick whose project the window no longer lists.
        let restore = WindowCommand::LinkFolder {
            project_id: "l-mine".into(),
            gateway_project_id: "gone".into(),
            restore: true,
            if_rev: None,
        };
        let back = workspace.on_window_command(&restore, window, cx).expect("restored");
        assert_eq!(back["changed"], true);
        assert_eq!(
            back["repo_key"], "github.com/me/notes",
            "an unlisted project's link still names its repository, so the store gets it back"
        );
        assert_eq!(workspace.groups.groups.gateway_link("l-mine"), Some("gone"));
        let out = workspace
            .on_window_command(&unlink, window, cx)
            .expect("unlinked again");
        assert_eq!(out["was"], "gone");
    });
    workspace.read_with(cx, |workspace, cx| {
        let gateway = workspace.gateway_view(cx).expect("Gateway mode, listed");
        let leads = gateway.leads();
        let listed: Vec<_> = workspace.projects.iter().map(|project| (project, Vec::new())).collect();
        let (_, rest) = gateway.groups(&leads, listed);
        assert_eq!(rest.len(), 1, "back on this computer");
    });
}

/// D145 blocker: a window that still holds a pick from before an agent's unlink sends it with the pick's revision, so
/// the unlink's newer drop keeps it out of the store. A pick saved after the unlink has a newer revision, and goes in.
#[test]
fn a_pick_keeps_its_revision_so_a_stale_window_cannot_outrun_an_unlink() {
    use crate::models::project_store::AutoLink;
    use crate::project_groups::{load_at, save_at};
    let link = |manual: bool| AutoLink {
        gateway_project_id: "web".into(),
        repo_key: "github.com/me/notes".into(),
        local_project_id: "l-mine".into(),
        manual,
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("project-groups.json");
    let mut first = crate::project_groups::Groups::default();
    first.set_gateway_link("l-mine", "web");
    save_at(&file, "org", &first).unwrap();
    let stale = load_at(&file, "org").unwrap();
    // The agent's unlink, in another window, drops the pick at the next revision.
    let mut other = load_at(&file, "org").unwrap();
    other.remove_gateway_link("l-mine");
    let dropped = save_at(&file, "org", &other)
        .unwrap()
        .gateway_link_rev("l-mine")
        .unwrap();
    let sent = super::link_rows(vec![link(true), link(false)], &stale, 99);
    assert!(
        sent[0].rev < i64::try_from(dropped).unwrap(),
        "the old pick is older than the drop"
    );
    assert_eq!(
        (sent[1].rev, sent[1].linked_at),
        (0, 99),
        "an automatic link has no revision, and is made now"
    );
    let mut fresh = load_at(&file, "org").unwrap();
    fresh.set_gateway_link("l-mine", "web");
    let fresh = save_at(&file, "org", &fresh).unwrap();
    let sent = super::link_rows(vec![link(true)], &fresh, 99);
    assert!(
        sent[0].rev > i64::try_from(dropped).unwrap(),
        "a pick saved after the drop goes in"
    );
}

/// Import's links found while no runner holds the store (the window is read-only) are kept for the runner: the next
/// call once one holds it writes them, though they didn't change since.
#[gpui_kit::test]
fn links_found_before_the_runner_are_written_once_it_holds_the_store(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("unwritten", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("unwritten", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.runner.is_none(), "this fixture holds no runner");
        workspace.projects = vec![folder("l-mine", Some("https://github.com/me/notes"), false)];
        workspace.groups.groups.set_gateway_link("l-mine", "web");
        workspace.link_project_folders(cx);
        // A list read again finds the same links: nothing new, and they still wait.
        workspace.link_project_folders(cx);
        // The runner arrives (`adopt_runner` sends with it): the links are written, once.
        let sink = std::rc::Rc::new(Sink::default());
        workspace.send_links(None, Some(sink.clone()), cx);
        workspace.send_links(None, Some(sink.clone()), cx);
        let writes = sink.writes.borrow();
        assert_eq!(writes.len(), 1, "written once");
        assert_eq!(writes[0].0, scope("unwritten", "p1"));
        let manual: Vec<_> = writes[0]
            .1
            .iter()
            .map(|link| {
                (
                    link.local_project_id.as_str(),
                    link.gateway_project_id.as_str(),
                    link.manual,
                )
            })
            .collect();
        assert_eq!(manual, [("l-mine", "web", true)]);
    });
}

/// The runner's side of the window's links, for a test.
#[derive(Default)]
struct Sink {
    writes: std::cell::RefCell<Vec<(String, Vec<nexus_workbench::project_links::ProjectLink>)>>,
}

impl super::LinkSink for Sink {
    fn set_project_links(&self, scope: String, rows: Vec<nexus_workbench::project_links::ProjectLink>) {
        self.writes.borrow_mut().push((scope, rows));
    }
}

#[gpui_kit::test]
fn linked_folders_join_their_project_and_the_rest_stay_on_this_computer(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("links", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("links", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![
            folder("l-web", Some("git@github.com:Acme/Web.git"), true),
            folder("l-pay", Some("https://github.com/acme/payments"), false),
            folder("l-notes", Some("https://github.com/me/notes"), false),
            folder("l-plain", None, false),
        ];
        workspace.groups.groups.set_gateway_link("l-web", "web");
        workspace.groups.groups.set_gateway_link("l-pay", "pay");
        cx.notify();
    });
    workspace.read_with(cx, |workspace, cx| {
        let gateway = workspace.gateway_view(cx).expect("Gateway mode, listed");
        let leads = gateway.leads();
        let listed: Vec<_> = workspace.projects.iter().map(|project| (project, Vec::new())).collect();
        let (groups, rest) = gateway.groups(&leads, listed);
        let members = |at: usize| groups[at].members.iter().map(|p| p.id.as_str()).collect::<Vec<_>>();
        assert_eq!(members(0), ["l-web"]);
        assert_eq!(members(1), ["l-pay"]);
        let rest: Vec<_> = rest.iter().map(|(project, _)| project.id.as_str()).collect();
        assert_eq!(rest, ["l-notes", "l-plain"]);
        // The pinned folder's project starts pinned; Local mode's pin stays on the folder.
        assert!(leads[0].pinned && !leads[1].pinned);
    });
    assert!(drawn(cx, "projects-on-this-computer"));
    assert!(drawn(cx, "project-l-notes"));
    assert!(!drawn(cx, "project-l-web"), "a linked folder is in its project's group");
}

#[gpui_kit::test]
fn a_new_project_does_not_take_the_folders_that_share_its_repositories(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("no-take", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("no-take", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    // Folders that were here before Web App and Payments API listed their repositories.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![
            folder("l-web", Some("git@github.com:acme/web.git"), false),
            folder("l-pay", Some("https://github.com/acme/payments"), false),
        ];
        cx.notify();
    });
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.gateway_view(cx).unwrap();
        assert!(workspace.projects.iter().all(|project| view.owner(project).is_none()));
        assert!(view.unplaced(), "Import can still offer them");
    });
    assert!(drawn(cx, "project-l-web"), "its sessions stay on this computer");
    assert!(drawn(cx, "project-l-pay"));
}

#[gpui_kit::test]
fn a_clone_that_only_shares_a_repository_is_not_the_project_s_copy(cx: &mut TestAppContext) {
    // The set-up dialog reads the agents; a fixture answers here instead of waking the test from a runtime thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("own", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("own", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    // A clone of acme/web made for something else: it stays on this computer and isn't Web App's copy.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-web", Some("https://github.com/acme/web"), false)];
        cx.notify();
    });
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.gateway_view(cx).unwrap();
        assert_eq!(view.owner(&workspace.projects[0]), None);
        assert!(!view.own_copy(&workspace.projects[0], "web"));
    });
    // The "+" starts in the cloud: a Gateway project runs there by default, setup or not.
    workspace.update_in(cx, |workspace, window, cx| {
        let lead = workspace.gateway_view(cx).unwrap().leads().remove(0);
        workspace.open_new_in_gateway(&lead, None, window, cx);
    });
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.cloud_ui.on, "the cloud, with no set-up dialog");
        assert!(workspace.groups.clone_here.is_none());
    });
    // Kept on this computer, the "+" asks to set the project up, with every repository, not the first one.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.groups.groups.set_runs_here("web", true);
        let lead = workspace.gateway_view(cx).unwrap().leads().remove(0);
        workspace.open_new_in_gateway(&lead, None, window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        let here = workspace.groups.clone_here.as_ref().expect("the set-up dialog");
        let repos: Vec<_> = here
            .dialog
            .read(cx)
            .repos
            .iter()
            .map(|(_, name)| name.clone())
            .collect();
        assert_eq!(repos, ["acme/web", "acme/web-e2e"]);
    });
    assert!(drawn(cx, "clone-here"));
    // A folder the dialog made, once added, is the project's copy.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.groups.clone_here = None;
        workspace.groups.link_next_added = Some("web".into());
        crate::workspace::project_clone_here::CloneHere::link(workspace, "l-made", cx);
        workspace.projects.push(folder("l-made", None, false));
        cx.notify();
    });
    workspace.read_with(cx, |workspace, cx| {
        let view = workspace.gateway_view(cx).unwrap();
        assert!(view.own_copy(&workspace.projects[1], "web"));
        assert_eq!(view.owner(&workspace.projects[1]).as_deref(), Some("web"));
    });
}

#[gpui_kit::test]
fn esc_minimizes_the_set_up_to_a_chip_on_the_project_s_row(cx: &mut TestAppContext) {
    use crate::workspace::project_clone_here::CloneHere;
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("chip", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("chip", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.groups.groups.set_runs_here("web", true);
        let lead = workspace.gateway_view(cx).unwrap().leads().remove(0);
        workspace.open_new_in_gateway(&lead, None, window, cx);
        let here = workspace.groups.clone_here.as_ref().expect("the set-up dialog");
        assert!(here.from_new_session, "a session waits on it");
        // Esc while it clones minimizes it; the clones go on.
        assert!(CloneHere::escape(workspace, cx));
        let dialog = workspace.groups.clone_here.as_ref().unwrap().dialog.read(cx);
        assert!(dialog.minimized.is_some());
        assert!(dialog.clones.is_some());
    });
    cx.executor().advance_clock(crate::motion::UI_EXIT);
    cx.run_until_parked();
    // Tests have no git, so the clone fails: the chip says so, and the dialog is out of the window.
    assert!(drawn(cx, "clone-here-chip-failed"));
    assert!(!drawn(cx, "clone-here"));
    // Esc no longer reaches it.
    workspace.update_in(cx, |workspace, _, cx| assert!(!CloneHere::escape(workspace, cx)));
    // A click on the chip brings it back, on the failure.
    workspace.update_in(cx, |workspace, window, cx| {
        CloneHere::chip_clicked(workspace, window, cx)
    });
    cx.run_until_parked();
    assert!(drawn(cx, "clone-here"));
    assert!(!drawn(cx, "clone-here-chip-failed"));
}

#[gpui_kit::test]
fn local_mode_and_back_lose_nothing(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("switch", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("switch", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-web", Some("https://github.com/acme/web"), false)];
        workspace
            .groups
            .groups
            .set_project_order(vec!["repo:github.com/acme/web".into()]);
        workspace
            .groups
            .groups
            .set_gateway_order(vec!["gw:pay".into(), "gw:web".into()]);
        cx.notify();
    });
    assert!(drawn(cx, "project-gw:web"));
    // The organization turns projects off: Local mode, as it was.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, status(404), cx);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.org_scope.projects_mode.read(cx).mode(), Mode::Local)
    });
    assert!(!drawn(cx, "project-gw:web"));
    assert!(drawn(cx, "project-l-web"));
    assert!(!drawn(cx, "projects-on-this-computer"));
    // And on again: the groups and both orders are as they were.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, Ok(seeded()), cx);
    assert!(drawn(cx, "project-gw:web"));
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.groups.groups.project_order(), ["repo:github.com/acme/web"]);
        assert_eq!(workspace.groups.groups.gateway_order(), ["gw:pay", "gw:web"]);
        assert_eq!(workspace.projects.len(), 1);
    });
}

#[gpui_kit::test]
fn a_hidden_project_waits_under_archived_and_comes_back(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("hide", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("hide", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-pay", Some("https://github.com/acme/payments"), false)];
        workspace.hide_gateway_project("pay", true, cx);
        workspace.sidebar.edit(cx, |sidebar, _| {
            sidebar.archived_open = true;
            sidebar.archived_fold_motion = super::super::folder_motion::Transition::settled(1.);
        });
        workspace
            .chat_sessions
            .edit(cx, |sessions| sessions.set_archived(Ok(Vec::new())));
    });
    assert!(!drawn(cx, "project-gw:pay"));
    assert!(drawn(cx, "project-l-pay"), "its folder's sessions stay in sight");
    assert!(drawn(cx, "hidden-project"));
    workspace.update_in(cx, |workspace, _, cx| workspace.hide_gateway_project("pay", false, cx));
    assert!(drawn(cx, "project-gw:pay"));
    assert!(!drawn(cx, "hidden-project"));
}

/// Every part Gateway mode adds, drawn in both modes: a part that sets a second hover style panics only when drawn.
#[gpui_kit::test]
fn every_new_part_draws_in_both_modes(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let open_everything = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, _, cx| {
            workspace.projects = vec![
                folder("l-web", Some("https://github.com/acme/web"), false),
                folder("l-notes", None, false),
            ];
            workspace.sidebar.edit(cx, |sidebar, _| {
                sidebar.archived_open = true;
                sidebar.archived_fold_motion = super::super::folder_motion::Transition::settled(1.);
            });
            workspace
                .chat_sessions
                .edit(cx, |sessions| sessions.set_archived(Ok(Vec::new())));
            cx.notify();
        });
        for menu in ["gw:web", "l-web"] {
            workspace.update_in(cx, |workspace, _, cx| {
                workspace.open_overlay(Overlay::ProjectMenu(menu.into()));
                cx.notify();
            });
            draw(cx);
        }
    };
    // Local mode.
    // Its own organization: the saved modes share one file per test process.
    read(&workspace, account("parts-gateway", "p1"), cx);
    answer(&backend, status(404), cx);
    open_everything(&workspace, cx);
    // Gateway mode: loading, listed, a refused write, offline, a hidden project, a rename being typed.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, Ok(seeded()), cx);
    open_everything(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.rename_gateway_project("web", "Web".into(), cx);
        workspace.begin_project_rename("gw:pay", "Payments API", window, cx);
    });
    let write = backend.take(&one("web"));
    let _ = write.answer.send(status(403));
    cx.run_until_parked();
    draw(cx);
    workspace.update_in(cx, |workspace, _, cx| workspace.hide_gateway_project("pay", true, cx));
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, offline(), cx);
    open_everything(&workspace, cx);
}

fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.notices.read(cx).current().map(|notice| notice.text.clone())
    })
}

fn open_menu(workspace: &Entity<Workspace>, lead: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(Overlay::ProjectMenu(lead.into()));
        cx.notify();
    });
}

#[gpui_kit::test]
fn a_deleted_project_s_folder_moves_to_this_computer_tagged(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("delete", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("delete", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-pay", Some("https://github.com/acme/payments"), false)];
        workspace.groups.groups.set_gateway_link("l-pay", "pay");
        cx.notify();
    });
    assert!(!drawn(cx, "project-l-pay"), "in its project's group");
    // The menu's last row, in the danger hue, asks first.
    open_menu(&workspace, "gw:pay", cx);
    assert!(drawn(cx, "project-delete-gateway"));
    workspace.update_in(cx, |workspace, _, cx| GatewayDelete::ask(workspace, "pay", cx));
    assert!(drawn(cx, "gateway-delete"));
    // A refusal stays in the dialog, with why and Try again.
    workspace.update_in(cx, |workspace, _, cx| GatewayDelete::confirm(workspace, cx));
    let write = backend.take(&one("pay"));
    assert_eq!(write.verb, Verb::Delete);
    let _ = write.answer.send(offline());
    cx.run_until_parked();
    assert!(drawn(cx, "gateway-delete-error"));
    assert_eq!(names(&workspace, cx), ["Web App", "Payments API"]);
    // Try again: the Gateway deletes it.
    workspace.update_in(cx, |workspace, _, cx| GatewayDelete::confirm(workspace, cx));
    let write = backend.take(&one("pay"));
    let _ = write.answer.send(Ok(json!({"id": "pay", "name": "Payments API"})));
    cx.run_until_parked();
    assert!(!drawn(cx, "gateway-delete"), "the dialog closes");
    assert_eq!(names(&workspace, cx), ["Web App"]);
    assert!(drawn(cx, "projects-on-this-computer"));
    assert!(drawn(cx, "project-l-pay"), "its folder shows on this computer");
    assert!(drawn(cx, "project-left-tag"));
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("Payments API was deleted from Acme.")
    );
    workspace.read_with(cx, |workspace, cx| {
        let project = &workspace.projects[0];
        assert_eq!(
            GatewayDelete::tag(workspace, project, cx).as_deref(),
            Some("Deleted from Acme")
        );
    });
    // The next read doesn't list it either: nothing more is said.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.notices.update(cx, |notices, cx| notices.dismiss(None, cx))
    });
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, Ok(list(&[("web", "Web App", &["acme/web"])])), cx);
    assert_eq!(notice(&workspace, cx), None);
}

#[gpui_kit::test]
fn a_project_deleted_elsewhere_is_said_once_with_its_tag(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("gone", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("gone", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-pay", Some("https://github.com/acme/payments"), false)];
        workspace.groups.groups.set_gateway_link("l-pay", "pay");
        cx.notify();
    });
    // Web App leaves too, but no folder here was in it: nothing to say about it.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, Ok(json!({"data": []})), cx);
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("Payments API is no longer in Acme.")
    );
    assert!(drawn(cx, "project-l-pay"));
    workspace.read_with(cx, |workspace, cx| {
        let project = &workspace.projects[0];
        assert_eq!(
            GatewayDelete::tag(workspace, project, cx).as_deref(),
            Some("No longer in Acme")
        );
    });
}

#[gpui_kit::test]
fn only_an_admin_online_can_delete(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("member", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("member", "p1"), cx);
    answer(
        &backend,
        Ok(json!({"data": [{"id": "pay", "name": "Payments API", "role": "member", "ownerKind": "org", "repos": []}]})),
        cx,
    );
    open_menu(&workspace, "gw:pay", cx);
    assert!(drawn(cx, "project-delete-gateway-off"));
    workspace.update_in(cx, |workspace, _, cx| GatewayDelete::ask(workspace, "pay", cx));
    assert!(!drawn(cx, "gateway-delete"), "nothing opens");
    assert!(
        !backend
            .pending
            .lock()
            .unwrap()
            .iter()
            .any(|pending| pending.path == one("pay"))
    );
}

#[test]
fn the_notice_says_what_stayed() {
    use super::super::gateway_project_delete::notice_text;
    assert_eq!(
        notice_text("Checkout", "Acme", true, 2),
        "Checkout was deleted from Acme. Your 2 sessions stay on this computer."
    );
    assert_eq!(
        notice_text("Checkout", "Acme", false, 1),
        "Checkout is no longer in Acme. Your session stays on this computer."
    );
    assert_eq!(
        notice_text("Checkout", "Acme", true, 0),
        "Checkout was deleted from Acme."
    );
}

/// A Gateway project's menu has the trust row too: a folder never answered offers Trust project, which writes to it.
/// Without it, a session there is refused with `project_untrusted` and nothing in the app fixes it.
#[gpui_kit::test]
fn a_gateway_project_s_menu_offers_trust_for_a_never_answered_folder(cx: &mut TestAppContext) {
    use crate::workspace::runs::{Runs, Source};
    use nexus_workbench::claude_trust::ClaudeTrust;
    use std::sync::Mutex;

    let (workspace, backend, cx) = fixture(cx);
    crate::projects_mode::save(&scope("trust", "p1"), Mode::Gateway).unwrap();
    read(&workspace, account("trust", "p1"), cx);
    answer(&backend, Ok(seeded()), cx);
    let writes: Arc<Mutex<Vec<Value>>> = Arc::default();
    let runs = {
        let writes = writes.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (reply, receive) = futures::channel::oneshot::channel();
                let answer = match name {
                    "wb_project_claude_trust" => json!(ClaudeTrust::default()),
                    "wb_project_claude_trust_set" => {
                        writes.lock().unwrap().push(args.clone());
                        json!(ClaudeTrust {
                            trusted: args["trusted"].as_bool(),
                            ..Default::default()
                        })
                    }
                    _ => json!("shared"),
                };
                reply.send(Ok(answer)).ok();
                receive
            }),
        )
    };
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = vec![folder("l-pay", Some("https://github.com/acme/payments"), false)];
        workspace.groups.groups.set_gateway_link("l-pay", "pay");
        workspace.code_state.run_fixtures.insert("l-pay".into(), runs);
        workspace.toggle_project_menu("gw:pay", &["l-pay".into()], cx);
    });
    cx.run_until_parked();
    assert!(drawn(cx, "project-delete-gateway"), "the Gateway menu is open");
    assert!(drawn(cx, "Trust project"));

    let row = cx.debug_bounds("project-trust").expect("the trust row");
    cx.simulate_click(row.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        *writes.lock().unwrap(),
        [json!({ "projectId": "l-pay", "trusted": true })]
    );
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.claude_trust.read["l-pay"].trusted, Some(true));
    });
}

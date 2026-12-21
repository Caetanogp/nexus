//! Import local projects against a scripted Backend, drawn: the offer, the sheet's rows, a run with a link, a new
//! project, a row that stays and one that fails, and Retry.
#[path = "project_writes_harness.rs"]
mod harness;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use harness::*;
use serde_json::json;

use super::Workspace;
use super::project_import_run::{ImportSheet, Phase};
use crate::models::project_create::Owner;
use crate::models::project_writes::StepState;
use crate::projects_mode::Mode;

/// Gateway mode for `org` with this computer's folders known before the list arrives, as on a real start.
fn start(
    workspace: &Entity<Workspace>,
    backend: &BackendFixture,
    org: &str,
    folders: Vec<crate::code::CodeProject>,
    cx: &mut VisualTestContext,
) {
    crate::projects_mode::save(&scope(org, "p1"), Mode::Gateway).unwrap();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects = folders;
        cx.notify();
    });
    read(workspace, account(org, "p1"), cx);
    answer(backend, PROBE_PATH, Ok(seeded()), cx);
}

fn computer() -> Vec<crate::code::CodeProject> {
    vec![
        folder("web", Some("https://github.com/acme/web")),
        folder("shared-ui", Some("git@github.com:acme/shared-ui.git")),
        folder("checkout", Some("https://github.com/acme/checkout")),
        folder("notes", Some("https://github.com/acme/notes")),
        folder("dotfiles", Some("https://github.com/alice/dotfiles")),
    ]
}

fn open_sheet(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| workspace.open_import_sheet(window, cx));
    cx.run_until_parked();
}

/// The open sheet.
fn sheet(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ImportSheet> {
    workspace.read_with(cx, |workspace, _| {
        workspace.groups.import_sheet.as_ref().expect("the sheet").0.clone()
    })
}

fn run(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let sheet = sheet(workspace, cx);
    sheet.update_in(cx, |sheet, _, cx| sheet.run(cx));
    cx.run_until_parked();
}

fn state(workspace: &Entity<Workspace>, local: &str, cx: &mut VisualTestContext) -> Option<StepState> {
    let sheet = sheet(workspace, cx);
    sheet.read_with(cx, |sheet, _| sheet.runs.get(local).map(|run| run.state.clone()))
}

#[gpui_kit::test]
fn import_links_makes_keeps_and_retries_only_the_failed_row(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(&workspace, &backend, "import-run", computer(), cx);
    // web is Web App's own copy here (its set-up dialog made it).
    workspace.update_in(cx, |workspace, _, _| {
        workspace.groups.groups.set_gateway_link("web", "web")
    });
    // The offer's read of the linked repositories, once.
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    open_sheet(&workspace, cx);
    assert!(drawn(cx, "import-sheet"));
    assert!(drawn(cx, "import-joined"), "web is in Web App already");
    sheet(&workspace, cx).read_with(cx, |sheet, _| {
        let rows: Vec<&str> = sheet.plan.rows.iter().map(|row| row.local.as_str()).collect();
        assert_eq!(rows, ["shared-ui", "checkout", "notes", "dotfiles"]);
        assert_eq!(sheet.checked.len(), 3, "what moves starts checked; dotfiles stays");
    });
    // D142: shared-ui is in two projects, so nothing is picked for it, and Import waits for the person.
    run(&workspace, cx);
    assert!(!writes(&backend, PROBE_PATH));
    sheet(&workspace, cx).read_with(cx, |sheet, _| {
        assert_eq!(
            (sheet.phase, sheet.pick("shared-ui"), sheet.unpicked()),
            (Phase::Review, None, 1)
        );
    });
    // The person picks Payments API, the second of the two. notes is only theirs.
    sheet(&workspace, cx).update_in(cx, |sheet, _, cx| {
        sheet.cycle_pick("shared-ui", cx);
        sheet.cycle_pick("shared-ui", cx);
        sheet.set_owner("notes", Owner::Personal, cx);
    });
    assert!(drawn(cx, "import-pick"));
    run(&workspace, cx);
    assert_eq!(
        state(&workspace, "shared-ui", cx),
        Some(StepState::Done),
        "a link sends nothing"
    );
    let create = write(
        &backend,
        PROBE_PATH,
        Ok(json!({"id": "chk", "name": "checkout", "ownerKind": "org", "repos": []})),
        cx,
    );
    assert_eq!(create.body, Some(json!({"name": "checkout"})));
    let added = write(&backend, &repo("chk", "github:7"), Ok(json!({})), cx);
    assert!(added.key.is_some() && added.key != create.key);
    // notes' name is taken: its row fails alone, with why; nothing was made for it.
    let refused_create = write(&backend, PROBE_PATH, refused(409, "project_slug_taken"), cx);
    assert_eq!(
        refused_create.body,
        Some(json!({"name": "notes", "ownerKind": "person"}))
    );
    assert!(matches!(state(&workspace, "notes", cx), Some(StepState::Failed(_))));
    sheet(&workspace, cx).read_with(cx, |sheet, _| {
        assert_eq!(sheet.phase, Phase::Finished);
        assert_eq!(sheet.failed(), 1);
        assert!(sheet.runs.get("notes").unwrap().name_refused);
    });
    workspace.read_with(cx, |workspace, _| {
        // Each folder made or linked is this computer's link now.
        assert_eq!(workspace.groups.groups.gateway_link("shared-ui"), Some("pay"));
        assert_eq!(workspace.groups.groups.gateway_link("checkout"), Some("chk"));
        assert_eq!(workspace.groups.groups.gateway_link("notes"), None);
    });
    assert!(drawn(cx, "import-retry"));
    // A new name, then Retry: only notes goes, with a fresh create key (its body changed).
    sheet(&workspace, cx).update_in(cx, |sheet, window, cx| {
        let input = sheet.names.get("notes").unwrap().clone();
        input.update(cx, |state, cx| state.set_value("notes-2", window, cx));
    });
    run(&workspace, cx);
    assert_eq!(project_writes(&backend), [PROBE_PATH]);
    let again = write(
        &backend,
        PROBE_PATH,
        Ok(json!({"id": "n2", "name": "notes-2", "ownerKind": "person", "repos": []})),
        cx,
    );
    assert_eq!(again.body, Some(json!({"name": "notes-2", "ownerKind": "person"})));
    assert_ne!(again.key, refused_create.key);
    write(&backend, &repo("n2", "github:8"), Ok(json!({})), cx);
    assert!(drawn(cx, "import-summary"));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.groups.groups.gateway_link("notes"), Some("n2"));
        // The imported folders now sit in their projects' groups; dotfiles stays on this computer.
        let view = workspace.gateway_view(cx).unwrap();
        let placed = |id: &str| {
            let folder = workspace.projects.iter().find(|project| project.id == id).unwrap();
            view.owner(folder)
        };
        assert_eq!(placed("shared-ui").as_deref(), Some("pay"));
        assert_eq!(placed("checkout").as_deref(), Some("chk"));
        assert_eq!(placed("dotfiles"), None);
    });
    assert!(waits(&backend, PROBE_PATH), "the list is read again");
}

#[gpui_kit::test]
fn a_failed_repo_step_is_retried_with_its_first_key(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(
        &workspace,
        &backend,
        "import-repo",
        vec![folder("checkout", Some("https://github.com/acme/checkout"))],
        cx,
    );
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    open_sheet(&workspace, cx);
    run(&workspace, cx);
    write(
        &backend,
        PROBE_PATH,
        Ok(json!({"id": "chk", "name": "checkout", "repos": []})),
        cx,
    );
    let first = write(&backend, &repo("chk", "github:7"), offline(), cx);
    assert!(matches!(state(&workspace, "checkout", cx), Some(StepState::Failed(_))));
    run(&workspace, cx);
    assert_eq!(
        project_writes(&backend),
        [repo("chk", "github:7")],
        "the project is not made twice"
    );
    let again = write(&backend, &repo("chk", "github:7"), Ok(json!({})), cx);
    assert_eq!(again.key, first.key);
    assert_eq!(state(&workspace, "checkout", cx), Some(StepState::Done));
}

#[gpui_kit::test]
fn the_offer_shows_once_and_not_now_keeps_it_away(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(&workspace, &backend, "import-offer", computer(), cx);
    assert!(
        !drawn(cx, "import-offer"),
        "not before the linked repositories are read"
    );
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    assert!(drawn(cx, "import-offer"));
    workspace.update_in(cx, |workspace, _, cx| workspace.dismiss_import_offer(cx));
    assert!(!drawn(cx, "import-offer"));
    assert!(drawn(cx, "import-hint"), "it says where Import went");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.groups.groups.import_dismissed(&scope("import-offer", "p1")));
    });
    // Read again: it stays away, and no read is spent on it.
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, PROBE_PATH, Ok(seeded()), cx);
    assert!(!waits(&backend, LINKED_REPOS));
    assert!(!drawn(cx, "import-offer"));
    // The head's ⋯ still opens the sheet.
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.open_overlay(super::overlay::Overlay::LocalHeadMenu);
        cx.notify();
    });
    assert!(drawn(cx, "local-head-menu"));
    open_sheet(&workspace, cx);
    assert!(drawn(cx, "import-sheet"));
}

#[gpui_kit::test]
fn nothing_to_import_says_why(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(
        &workspace,
        &backend,
        "import-none",
        vec![folder("dotfiles", Some("https://github.com/alice/dotfiles"))],
        cx,
    );
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    assert!(!drawn(cx, "import-offer"), "nothing here can join");
    open_sheet(&workspace, cx);
    assert!(drawn(cx, "import-empty"));
}

#[gpui_kit::test]
fn an_import_answer_for_another_account_is_dropped(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(
        &workspace,
        &backend,
        "import-a",
        vec![folder("checkout", Some("https://github.com/acme/checkout"))],
        cx,
    );
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    open_sheet(&workspace, cx);
    run(&workspace, cx);
    let left = backend.take_verb(crate::gateway::Verb::Post, PROBE_PATH);
    crate::projects_mode::save(&scope("import-b", "p1"), Mode::Gateway).unwrap();
    *backend.marker.lock().unwrap() = Some("account-b".into());
    read(&workspace, account("import-b", "p1"), cx);
    answer(&backend, PROBE_PATH, Ok(json!({"data": []})), cx);
    let _ = left
        .answer
        .send(Ok(json!({"id": "chk", "name": "checkout", "repos": []})));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.groups.import_sheet.is_none());
        assert_eq!(workspace.groups.groups.gateway_link("checkout"), None);
    });
    assert!(names(&workspace, cx).is_empty());
    assert!(!writes(&backend, &repo("chk", "github:7")));
}

#[gpui_kit::test]
fn offline_import_is_off(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    start(&workspace, &backend, "import-off", computer(), cx);
    answer(&backend, LINKED_REPOS, Ok(linked()), cx);
    open_sheet(&workspace, cx);
    workspace.update_in(cx, |workspace, _, cx| workspace.projects_refresh(cx));
    answer(&backend, PROBE_PATH, offline(), cx);
    run(&workspace, cx);
    assert!(!writes(&backend, PROBE_PATH));
    sheet(&workspace, cx).read_with(cx, |sheet, _| assert_eq!(sheet.phase, Phase::Review));
    assert!(drawn(cx, "import-note"));
}

//! The project page against a scripted Backend, drawn: each tab's load, empty, error and offline states; an admin's
//! and a member's view; adding, changing and removing members; adding, replacing and deleting secrets; each setup
//! state, and the Nexus default with no saved script; the two chips; a 403 rolled back; an answer for another account dropped.
#[path = "project_writes_harness.rs"]
mod harness;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::Workspace;
use super::project_page::{Dialog, ProjectPage, Tab};
use super::project_settings_here::Here;
use crate::gateway::Verb;
use crate::models::project_create::{Candidate, MemberRole, Subject};
use crate::models::project_parts_parse::{MemberRow, Setup};
use crate::models::project_store::SetupStatus;
use crate::projects_mode::Mode;
use harness::*;
use nexus_client::projects::{ORG_SECRETS, members, secret, secrets, setup, setup_check, setup_versions};

fn people() -> Value {
    json!({"members": [
        {"userId": "p1", "name": "Alice Admin", "email": "alice@acme.test", "role": "owner"},
        {"userId": "bob", "name": "Bob Ortiz", "email": "bob@acme.test", "role": "member"},
        {"userId": "carol", "name": "Carol Chen", "email": "carol@acme.test", "role": "member"},
        {"userId": "dana", "name": "Dana Kim", "email": "dana@acme.test", "role": "member"}
    ]})
}

fn teams() -> Value {
    json!({"teams": [{"id": "t1", "slug": "platform", "name": "platform", "members": 2}]})
}

fn member_rows() -> Value {
    json!({"data": [
        {"subjectKind": "user", "subjectId": "bob", "role": "admin"},
        {"subjectKind": "user", "subjectId": "carol", "role": "member"}
    ]})
}

fn carol() -> MemberRow {
    MemberRow {
        subject: Subject::Person,
        id: "carol".into(),
        role: MemberRole::Member,
        team_slug: None,
    }
}

/// Gateway mode for `org` with `list` read (the person is p1).
fn gateway_with(
    workspace: &Entity<Workspace>,
    backend: &BackendFixture,
    org: &str,
    list: Value,
    cx: &mut VisualTestContext,
) {
    crate::projects_mode::save(&scope(org, "p1"), Mode::Gateway).unwrap();
    read(workspace, account(org, "p1"), cx);
    answer(backend, PROBE_PATH, Ok(list), cx);
}

fn open(workspace: &Entity<Workspace>, row: &str, tab: Tab, cx: &mut VisualTestContext) -> Entity<ProjectPage> {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_project_page(row, tab, window, cx)
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        workspace.org_scope.project_ui.page().expect("the page").clone()
    })
}

fn names(backend: &BackendFixture, cx: &mut VisualTestContext) {
    answer(backend, ORG_MEMBERS, Ok(people()), cx);
    answer(backend, TEAMS, Ok(teams()), cx);
}

/// Answer the pending DELETE of `path`.
fn delete(backend: &BackendFixture, path: &str, value: nexus_client::Result<Value>, cx: &mut VisualTestContext) {
    let pending = backend.take_verb(Verb::Delete, path);
    let _ = pending.answer.send(value);
    cx.run_until_parked();
}

fn setup_answer(status: &str, version: Option<u64>) -> Value {
    json!({"projectId": "web", "status": status, "currentVersion": version, "verifiedVersion": 4,
        "verifiedCommit": "3f9c2a1abcdef", "failedStep": "pnpm db:migrate",
        "script": "corepack enable\npnpm install\npnpm db:migrate"})
}

fn versions() -> Value {
    json!({"data": [{"version": 4, "createdBy": "p1", "createdAt": "2026-11-30T10:00:00Z"},
                    {"version": 5, "createdBy": "p1", "createdAt": "2026-12-01T10:00:00Z"}]})
}

#[gpui_kit::test]
fn members_load_when_the_tab_opens_and_name_each_row(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    assert!(waits(&backend, &members("web")), "Members reads its rows");
    assert!(!waits(&backend, &secrets("web")), "Secrets waits until opened");
    assert!(!waits(&backend, &setup_versions("web")), "Setup waits until opened");
    assert!(drawn(cx, "project-page"));
    assert!(drawn(cx, "project-page-loading"), "skeleton rows while it loads");
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    assert!(!drawn(cx, "project-page-loading"));
    // Alice owns Acme: an admin with no row, first. Then Bob and Carol, each with a role control for an admin.
    assert!(drawn(cx, "project-member-role-1") && drawn(cx, "project-member-role-2"));
    assert!(
        !drawn(cx, "project-member-role-0"),
        "an organization admin has no control"
    );
    assert!(drawn(cx, "project-members-add"));
    // Esc closes the page.
    page.update_in(cx, |page, window, cx| page.escape(window, cx));
    cx.run_until_parked();
    assert!(!drawn(cx, "project-page"));
}

/// The page fills the main area over a session. The closed Workbench's overview sits in a conversation's right gutter,
/// so it goes while the page is open, rather than lie over the page's head.
#[gpui_kit::test]
fn the_page_over_a_session_hides_the_workbench_overview(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let mut view = crate::workspace::code_view::new_code_view("s1".into(), window, cx);
        view.loaded = true;
        workspace.view = super::View::Code(view);
        workspace.side.fixture_session("s1");
        workspace.side.open = false;
    });
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1920.), gpui_kit::px(1080.)));
    cx.run_until_parked();
    assert!(
        drawn(cx, "workbench-overview-terminal"),
        "the session shows the overview"
    );
    let page = open(&workspace, "gw:web", Tab::Setup, cx);
    assert!(drawn(cx, "project-page"));
    assert!(!drawn(cx, "workbench-overview-terminal"), "the page hides it");
    page.update_in(cx, |page, window, cx| page.escape(window, cx));
    cx.run_until_parked();
    assert!(
        drawn(cx, "workbench-overview-terminal"),
        "closing the page brings it back"
    );
}

#[gpui_kit::test]
fn an_organization_admin_with_a_row_gets_a_tag_and_no_control(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    // Alice owns Acme and created the project, so she has an admin row too.
    let rows = json!({"data": [
        {"subjectKind": "user", "subjectId": "p1", "role": "admin"},
        {"subjectKind": "user", "subjectId": "carol", "role": "member"}
    ]});
    answer(&backend, &members("web"), Ok(rows), cx);
    assert!(
        !drawn(cx, "project-member-role-0"),
        "Acme's owner is removed in Acme's Members"
    );
    assert!(drawn(cx, "project-member-role-1"), "Carol has a control");
}

#[gpui_kit::test]
fn a_local_page_closes_when_projects_come_on(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    workspace.update(cx, |workspace, _| workspace.projects = vec![folder("web", None)]);
    read(&workspace, account("acme", "p1"), cx);
    answer(&backend, PROBE_PATH, refused(404, "not_found"), cx);
    open(&workspace, "web", Tab::Setup, cx);
    assert!(drawn(cx, "project-page-unavailable"));
    workspace.update(cx, |workspace, cx| workspace.projects_refresh(cx));
    cx.run_until_parked();
    answer(&backend, PROBE_PATH, Ok(seeded()), cx);
    assert!(!drawn(cx, "project-page"), "the Local page's line no longer holds");
    let open = workspace.read_with(cx, |workspace, _| workspace.org_scope.project_ui.page().is_some());
    assert!(!open);
}

#[gpui_kit::test]
fn members_fail_alone_and_retry(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    answer(&backend, &members("web"), refused(500, "internal"), cx);
    assert!(drawn(cx, "project-members-error"));
    page.update(cx, |page, cx| page.retry(cx));
    cx.run_until_parked();
    answer(&backend, &members("web"), offline(), cx);
    assert!(
        drawn(cx, "project-members-error"),
        "offline, it still says it didn't load"
    );
    let offline = workspace.read_with(cx, |workspace, cx| {
        workspace
            .org_scope
            .projects_mode
            .read(cx)
            .page("web")
            .unwrap()
            .members
            .offline
    });
    assert!(offline);
}

#[gpui_kit::test]
fn a_member_reads_the_list_and_is_told_whom_to_ask(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "web", "name": "Web App", "role": "member", "ownerKind": "org"}]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    assert!(drawn(cx, "project-members-ask"));
    assert!(!drawn(cx, "project-members-add"), "no Add for a member");
    assert!(!drawn(cx, "project-member-role-1"), "no role menus for a member");
}

#[gpui_kit::test]
fn a_personal_project_has_no_members_to_read(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "me", "name": "Scratch", "role": "admin", "ownerKind": "person"}]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    open(&workspace, "gw:me", Tab::Members, cx);
    assert!(!waits(&backend, &members("me")));
    assert!(drawn(cx, "project-members-personal"));
}

#[gpui_kit::test]
fn add_change_and_remove_wait_for_the_gateway(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    // Add Dana and the platform team as members: one keyed PUT each, one at a time.
    page.update_in(cx, |page, window, cx| page.open_picker(window, cx));
    assert!(drawn(cx, "project-picker"));
    let dana = Candidate {
        subject: Subject::Person,
        id: "dana".into(),
        name: "Dana Kim".into(),
        detail: String::new(),
        org_admin: false,
    };
    let team = Candidate {
        subject: Subject::Team,
        id: "t1".into(),
        name: "platform".into(),
        detail: String::new(),
        org_admin: false,
    };
    page.update(cx, |page, cx| {
        page.toggle_pick(dana, cx);
        page.toggle_pick(team, cx);
        page.add_picked(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        project_writes(&backend),
        vec![member("web", "user", "dana")],
        "one at a time"
    );
    let first = write(&backend, &member("web", "user", "dana"), Ok(json!({})), cx);
    assert_eq!(first.body, Some(json!({"role": "member"})));
    assert!(first.key.is_some(), "each write carries an idempotency key");
    let second = write(&backend, &member("web", "team", "t1"), Ok(json!({})), cx);
    assert_ne!(first.key, second.key);
    assert!(waits(&backend, &members("web")), "the list is read again after");
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    // Change Carol to admin: the row shows the save, and nothing else changes before the answer.
    page.update(cx, |page, cx| {
        page.change_member(carol(), Some(MemberRole::Admin), "Carol Chen".into(), cx)
    });
    cx.run_until_parked();
    assert!(drawn(cx, "project-member-saving"));
    let change = write(&backend, &member("web", "user", "carol"), Ok(json!({})), cx);
    assert_eq!(change.body, Some(json!({"role": "admin"})));
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    // Remove Carol, after the confirm.
    page.update(cx, |page, cx| {
        page.open_dialog(
            Dialog::Remove {
                row: carol(),
                name: "Carol Chen".into(),
            },
            cx,
        )
    });
    assert!(drawn(cx, "project-dialog"));
    page.update(cx, |page, cx| {
        page.change_member(carol(), None, "Carol Chen".into(), cx)
    });
    cx.run_until_parked();
    assert!(!drawn(cx, "project-dialog"));
    delete(&backend, &member("web", "user", "carol"), Ok(json!({})), cx);
    assert!(waits(&backend, &members("web")));
}

#[gpui_kit::test]
fn one_failed_add_keeps_its_key_for_retry(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    let dana = Candidate {
        subject: Subject::Person,
        id: "dana".into(),
        name: "Dana Kim".into(),
        detail: String::new(),
        org_admin: false,
    };
    let team = Candidate {
        subject: Subject::Team,
        id: "t1".into(),
        name: "platform".into(),
        detail: String::new(),
        org_admin: false,
    };
    page.update_in(cx, |page, window, cx| {
        page.open_picker(window, cx);
        page.toggle_pick(dana, cx);
        page.toggle_pick(team, cx);
        page.add_picked(cx);
    });
    cx.run_until_parked();
    let failed = write(
        &backend,
        &member("web", "user", "dana"),
        refused(409, "unknown_member"),
        cx,
    );
    write(&backend, &member("web", "team", "t1"), Ok(json!({})), cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    assert!(drawn(cx, "project-members-failed-add"));
    page.update(cx, |page, cx| page.retry_adds(cx));
    cx.run_until_parked();
    assert_eq!(
        project_writes(&backend),
        vec![member("web", "user", "dana")],
        "Retry sends only Dana's"
    );
    let retried = write(&backend, &member("web", "user", "dana"), Ok(json!({})), cx);
    assert_eq!(retried.key, failed.key, "with her first key");
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    assert!(!drawn(cx, "project-members-failed-add"));
}

#[gpui_kit::test]
fn a_403_rolls_back_with_one_line_and_the_controls_go(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    page.update(cx, |page, cx| {
        page.change_member(carol(), None, "Carol Chen".into(), cx)
    });
    cx.run_until_parked();
    delete(&backend, &member("web", "user", "carol"), refused(403, "forbidden"), cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    assert!(drawn(cx, "project-members-refused"));
    assert!(!drawn(cx, "project-member-role-2"), "the controls go");
    assert!(!drawn(cx, "project-members-add"));
    assert!(page.read_with(cx, |page, cx| !page.admin(cx)));
}

#[gpui_kit::test]
fn an_answer_for_another_account_is_dropped(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    open(&workspace, "gw:web", Tab::Members, cx);
    assert!(waits(&backend, &members("web")));
    // Another organization: the read for Acme's project is dropped with everything of Acme's.
    read(&workspace, account("globex", "p1"), cx);
    assert!(
        !waits(&backend, &members("web")),
        "the old read is dropped, so its answer changes nothing"
    );
    let page = workspace.read_with(cx, |workspace, cx| {
        workspace.org_scope.projects_mode.read(cx).page("web").is_some()
    });
    assert!(!page, "nothing of Acme's project shows for Globex");
}

#[gpui_kit::test]
fn secrets_list_add_replace_and_delete(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    // The chips' first reads answer, so a change reads the status again.
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    answer(&backend, &setup("pay"), Ok(setup_answer("ok", Some(4))), cx);
    let page = open(&workspace, "gw:web", Tab::Secrets, cx);
    names(&backend, cx);
    answer(
        &backend,
        ORG_SECRETS,
        Ok(json!({"data": [{"name": "A"}, {"name": "B"}]})),
        cx,
    );
    answer(
        &backend,
        &secrets("web"),
        Ok(json!({"data": [
            {"name": "REDIS_URL", "updatedBy": "bob", "updatedAt": "2026-11-28T10:00:00Z"},
            {"name": "DATABASE_URL", "updatedBy": "p1", "updatedAt": "2026-12-01T10:00:00Z"}
        ]})),
        cx,
    );
    assert!(drawn(cx, "project-secret-0") && drawn(cx, "project-secret-more-0"));
    // Add: the value goes into the call and the field is cleared at once.
    page.update_in(cx, |page, window, cx| page.add_secret(window, cx));
    page.update_in(cx, |page, window, cx| {
        if let Some(Dialog::AddSecret { name, value }) = &page.dialog {
            name.update(cx, |state, cx| state.set_value("SENTRY_DSN", window, cx));
            value.update(cx, |state, cx| state.set_value("s3cret", window, cx));
        }
        page.save_secret(window, cx);
    });
    cx.run_until_parked();
    let value_left = page.read_with(cx, |page, cx| match &page.dialog {
        Some(Dialog::AddSecret { value, .. }) => value.read(cx).value().to_string(),
        _ => "closed".into(),
    });
    assert_eq!(value_left, "");
    let saved = write(&backend, &secret("web", "SENTRY_DSN"), Ok(json!({})), cx);
    assert_eq!(saved.body, Some(json!({"value": "s3cret"})));
    assert!(saved.key.is_some());
    assert!(!drawn(cx, "project-dialog"), "a saved secret closes its dialog");
    assert!(waits(&backend, &secrets("web")), "the list is read again");
    assert!(waits(&backend, &setup("web")), "and the project's status");
    answer(
        &backend,
        &secrets("web"),
        Ok(json!({"data": [{"name": "REDIS_URL"}]})),
        cx,
    );
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    // Replace keeps the name.
    page.update_in(cx, |page, window, cx| {
        page.replace_secret("REDIS_URL".into(), window, cx);
        if let Some(Dialog::Replace { value, .. }) = &page.dialog {
            value.update(cx, |state, cx| state.set_value("redis://new", window, cx));
        }
        page.save_secret(window, cx);
    });
    cx.run_until_parked();
    write(&backend, &secret("web", "REDIS_URL"), Ok(json!({})), cx);
    answer(
        &backend,
        &secrets("web"),
        Ok(json!({"data": [{"name": "REDIS_URL"}]})),
        cx,
    );
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    // Delete, after the confirm.
    page.update(cx, |page, cx| page.delete_secret("REDIS_URL".into(), cx));
    cx.run_until_parked();
    delete(&backend, &secret("web", "REDIS_URL"), Ok(json!({})), cx);
    assert!(waits(&backend, &secrets("web")));
}

#[gpui_kit::test]
fn a_failed_secret_save_keeps_the_dialog_and_not_the_value(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Secrets, cx);
    answer(&backend, &secrets("web"), Ok(json!({"data": []})), cx);
    assert!(drawn(cx, "project-secrets-empty"));
    page.update_in(cx, |page, window, cx| {
        page.add_secret(window, cx);
        if let Some(Dialog::AddSecret { name, value }) = &page.dialog {
            name.update(cx, |state, cx| state.set_value("SENTRY_DSN", window, cx));
            value.update(cx, |state, cx| state.set_value("s3cret", window, cx));
        }
        page.save_secret(window, cx);
    });
    cx.run_until_parked();
    write(&backend, &secret("web", "SENTRY_DSN"), offline(), cx);
    assert!(drawn(cx, "project-dialog"), "the dialog stays");
    assert!(drawn(cx, "project-secret-failed"));
    let value = page.read_with(cx, |page, cx| match &page.dialog {
        Some(Dialog::AddSecret { value, .. }) => value.read(cx).value().to_string(),
        _ => "closed".into(),
    });
    assert_eq!(value, "", "Nexus didn't keep the value");
    assert!(
        !waits(&backend, &secrets("web")),
        "nothing changed, so nothing is read again"
    );
}

#[gpui_kit::test]
fn secrets_fail_to_load_alone(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    open(&workspace, "gw:web", Tab::Secrets, cx);
    answer(&backend, &secrets("web"), offline(), cx);
    assert!(drawn(cx, "project-secrets-error"));
    assert!(!waits(&backend, &members("web")));
}

#[gpui_kit::test]
fn each_setup_state_draws(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    let page = open(&workspace, "gw:web", Tab::Setup, cx);
    assert!(drawn(cx, "project-page-loading"));
    let cases: [(Value, &str); 5] = [
        (json!({"status": "unknown"}), "project-setup-default"),
        (setup_answer("verifying", Some(5)), "project-setup-status"),
        (setup_answer("ok", Some(4)), "project-setup-status"),
        (setup_answer("failed", Some(5)), "project-setup-failed"),
        (setup_answer("unknown", Some(5)), "project-setup-status"),
    ];
    for (ix, (value, selector)) in cases.into_iter().enumerate() {
        if ix > 0 {
            page.update(cx, |page, cx| page.retry(cx));
            cx.run_until_parked();
        }
        answer(&backend, &setup("web"), Ok(value), cx);
        answer(&backend, &setup_versions("web"), Ok(versions()), cx);
        assert!(drawn(cx, selector), "case {ix} draws {selector}");
    }
    assert!(drawn(cx, "project-setup-versions"));
    // An error, alone.
    page.update(cx, |page, cx| page.retry(cx));
    cx.run_until_parked();
    answer(&backend, &setup("web"), refused(500, "internal"), cx);
    answer(&backend, &setup_versions("web"), refused(500, "internal"), cx);
    assert!(drawn(cx, "project-setup-status"), "what it showed stays");
}

/// SU1: a project with no saved script explains the script and shows the Nexus default, which runs. An old project's
/// stale "No setup script" failure shows no failure.
#[gpui_kit::test]
fn a_project_with_no_saved_script_shows_the_default_and_no_failure(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    let page = open(&workspace, "gw:web", Tab::Setup, cx);
    let stale = json!({"projectId": "web", "status": "failed", "failedStep": "No setup script"});
    answer(&backend, &setup("web"), Ok(stale), cx);
    answer(&backend, &setup_versions("web"), Ok(json!({"data": []})), cx);
    for selector in [
        "project-setup-when",
        "project-setup-fact-default-never-fails",
        "project-setup-runs-saved",
        "project-setup-runs-default-on",
        "project-setup-default",
        "project-setup-write",
        "project-setup-agent-tip",
        "project-setup-write-session",
    ] {
        assert!(drawn(cx, selector), "{selector} draws");
    }
    for selector in ["project-setup-failed", "project-setup-status", "project-setup-none"] {
        assert!(!drawn(cx, selector), "{selector} stays hidden");
    }
    // Write your own: the editor starts from the default, with the quieter tip.
    let write = cx.debug_bounds("project-setup-write").expect("the button");
    cx.simulate_click(write.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    let seeded = page.read_with(cx, |page, cx| {
        page.editor.as_ref().map(|editor| editor.read(cx).value().to_string())
    });
    assert_eq!(seeded.as_deref(), Some(nexus_workbench::default_setup::SCRIPT));
    assert!(drawn(cx, "project-setup-editor") && drawn(cx, "project-setup-stuck"));
    // Write it in a session opens a session in the project: the page closes for it.
    let session = cx
        .debug_bounds("project-setup-write-session")
        .expect("the tip's button");
    cx.simulate_click(session.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    let open = workspace.read_with(cx, |workspace, _| workspace.org_scope.project_ui.page().is_some());
    assert!(!open, "the session takes the main area");
}

/// SU3: a saved script that passed runs, marked in Which script runs.
#[gpui_kit::test]
fn a_saved_script_that_passed_is_the_one_that_runs(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    open(&workspace, "gw:web", Tab::Setup, cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    answer(&backend, &setup_versions("web"), Ok(versions()), cx);
    for selector in [
        "project-setup-runs-saved-on",
        "project-setup-status",
        "project-setup-script",
    ] {
        assert!(drawn(cx, selector), "{selector} draws");
    }
    assert!(!drawn(cx, "project-setup-when"), "the explainer folds to its line");
    assert!(!drawn(cx, "project-setup-runs-default-on"));
}

#[gpui_kit::test]
fn a_new_setup_version_starts_a_check_and_the_status_follows(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    let page = open(&workspace, "gw:web", Tab::Setup, cx);
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(4))), cx);
    answer(&backend, &setup_versions("web"), Ok(versions()), cx);
    page.update_in(cx, |page, window, cx| page.edit_setup("pnpm i".into(), window, cx));
    assert!(drawn(cx, "project-setup-editor"));
    page.update(cx, |page, cx| page.save_setup(Some("pnpm i\npnpm test".into()), cx));
    cx.run_until_parked();
    let saved = write(
        &backend,
        &setup_versions("web"),
        Ok(setup_answer("verifying", Some(5))),
        cx,
    );
    assert_eq!(saved.body, Some(json!({"script": "pnpm i\npnpm test"})));
    let status = workspace.read_with(cx, |workspace, cx| {
        workspace.org_scope.projects_mode.read(cx).setup_status("web")
    });
    assert_eq!(status, Some(SetupStatus::Verifying));
    assert!(waits(&backend, &setup("web")), "the status is read again");
    // Check again.
    answer(&backend, &setup("web"), Ok(setup_answer("verifying", Some(5))), cx);
    answer(&backend, &setup_versions("web"), Ok(versions()), cx);
    page.update(cx, |page, cx| page.save_setup(None, cx));
    cx.run_until_parked();
    assert!(backend.waits(Verb::Post, &setup_check("web")));
}

#[gpui_kit::test]
fn writes_are_off_offline_and_nothing_is_queued(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Members, cx);
    names(&backend, cx);
    answer(&backend, &members("web"), Ok(member_rows()), cx);
    // The list's next read cannot reach the Gateway.
    workspace.update(cx, |workspace, cx| workspace.projects_refresh(cx));
    cx.run_until_parked();
    answer(&backend, PROBE_PATH, offline(), cx);
    assert!(drawn(cx, "project-page-offline"));
    page.update(cx, |page, cx| {
        page.change_member(carol(), Some(MemberRole::Admin), "Carol Chen".into(), cx);
        page.save_setup(None, cx);
        page.delete_secret("X".into(), cx);
    });
    cx.run_until_parked();
    assert!(
        project_writes(&backend).is_empty(),
        "no write is sent or queued offline"
    );
}

/// The Verifying chip's arc turns: it is a running mark over the sidebar's list, as a running session's. It was a
/// still icon.
#[gpui_kit::test]
fn the_verifying_chips_arc_turns(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("verifying", Some(5))), cx);
    assert!(drawn(cx, "project-status-verifying"));
    let shown = workspace.read_with(cx, |workspace, cx| workspace.sidebar.state(cx).marks.shown());
    assert!(
        shown
            .iter()
            .any(|(id, status)| id.starts_with("project-setup-") && *status == crate::code::Status::Running),
        "the chip's arc moves over the list: {shown:?}"
    );
}

/// A status read that fails while a check runs keeps the poll: the next one reads again, and the chip follows the
/// check to its end. A failed read stopped the poll, and the chip stayed on Verifying.
#[gpui_kit::test]
fn a_failed_status_read_keeps_polling_a_running_check(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    answer(&backend, &setup("web"), Ok(setup_answer("verifying", Some(5))), cx);
    let mode = workspace.read_with(cx, |workspace, _| workspace.org_scope.projects_mode.clone());
    // The poll's timer fires (the clock is not moved: other polls would fire too).
    mode.update(cx, |mode, cx| mode.poll_now_for_test(cx));
    cx.run_until_parked();
    assert!(waits(&backend, &setup("web")), "the poll reads a running check again");
    answer(&backend, &setup("web"), offline(), cx);
    assert!(
        mode.read_with(cx, |mode, _| mode.polling_for_test()),
        "a failed read keeps the poll"
    );
    mode.update(cx, |mode, cx| mode.poll_now_for_test(cx));
    cx.run_until_parked();
    answer(&backend, &setup("web"), Ok(setup_answer("ok", Some(5))), cx);
    let status = workspace.read_with(cx, |workspace, cx| {
        workspace.org_scope.projects_mode.read(cx).setup_status("web")
    });
    assert_eq!(status, Some(SetupStatus::Ok));
    // A passed script needs nothing from the person: the chip goes.
    assert!(!drawn(cx, "project-status-verifying"));
}

#[gpui_kit::test]
fn only_a_saved_script_checking_or_failed_shows_a_chip_and_folding_keeps_it(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [
        {"id": "web", "name": "Web App", "role": "admin"},
        {"id": "pay", "name": "Payments API", "role": "admin"},
        {"id": "docs", "name": "Docs", "role": "admin"},
        {"id": "checkout", "name": "Checkout", "role": "admin"}
    ]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    assert!(!drawn(cx, "project-status-failed"), "no chip before its status is read");
    for (id, status) in [
        ("web", "ok"),
        ("pay", "unknown"),
        ("docs", "verifying"),
        ("checkout", "failed"),
    ] {
        answer(
            &backend,
            &setup(id),
            Ok(json!({"status": status, "currentVersion": 5, "failedStep": "pnpm db:migrate"})),
            cx,
        );
    }
    for selector in ["project-status-verifying", "project-status-failed"] {
        assert!(drawn(cx, selector), "{selector} draws");
    }
    for selector in [
        "project-status-ready",
        "project-status-not-checked",
        "project-status-needs-setup",
    ] {
        assert!(!drawn(cx, selector), "{selector} stays hidden: nothing to do");
    }
    workspace.update(cx, |workspace, cx| {
        workspace
            .sidebar
            .edit(cx, |sidebar, cx| sidebar.fold_project("gw:checkout", true, cx))
    });
    assert!(
        drawn(cx, "project-status-failed"),
        "the chip sits on the head, so folding keeps it"
    );
    // A click on a chip opens the page on Setup.
    let link = workspace.update(cx, |workspace, cx| {
        workspace.project_link("gw:checkout", cx).expect("a link")
    });
    cx.update(|window, cx| (link.open)(Tab::Setup, window, cx));
    cx.run_until_parked();
    let tab = workspace.read_with(cx, |workspace, cx| {
        workspace.org_scope.project_ui.page().map(|page| page.read(cx).tab)
    });
    assert_eq!(tab, Some(Tab::Setup));
    let tip = super::projects_mode::chip_tip(&Setup {
        status: Some(SetupStatus::Failed),
        current_version: Some(5),
        verified_version: Some(4),
        failed_step: Some("pnpm db:migrate".into()),
        ..Default::default()
    });
    assert_eq!(
        tip.as_ref(),
        "Setup version 5 failed at pnpm db:migrate. New cloud sessions run it, so their setup fails too. Click to open Setup."
    );
}

/// The project's answer after a repository change: `web` with `repos`.
fn web_with(repos: &[(&str, &str)]) -> Value {
    let repos: Vec<Value> = repos
        .iter()
        .map(|(key, name)| json!({"repoKey": key, "fullName": name}))
        .collect();
    json!({"id": "web", "name": "Web App", "role": "admin", "ownerKind": "org", "repos": repos})
}

#[gpui_kit::test]
fn the_menu_row_opens_settings_on_general(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let link = workspace.update(cx, |workspace, cx| {
        workspace.project_link("gw:web", cx).expect("a link")
    });
    cx.update(|window, cx| (link.open)(Tab::General, window, cx));
    cx.run_until_parked();
    for selector in [
        "project-tab-general",
        "project-tab-members",
        "project-tab-setup",
        "project-tab-secrets",
        "project-tab-instructions",
        "project-tab-computer",
        "project-general-name",
        "project-repo-0",
        "project-repo-1",
        "project-repos-add",
        "project-general-belongs",
        "project-general-danger",
    ] {
        assert!(drawn(cx, selector), "{selector} draws");
    }
    assert!(
        !drawn(cx, "project-general-lock"),
        "an admin's General has no lock line"
    );
}

#[gpui_kit::test]
fn an_admin_adds_and_removes_a_repository_and_the_list_follows(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::General, cx);
    let checkout = crate::models::project_create::LinkedRepo {
        key: "github:7".into(),
        full_name: "acme/checkout".into(),
        private: true,
    };
    page.update(cx, |page, cx| page.add_repo(checkout, cx));
    cx.run_until_parked();
    assert!(drawn(cx, "project-repo-adding"), "the row says it is being added");
    let added = nexus_client::projects::repo("web", "github:7");
    write(
        &backend,
        &added,
        Ok(web_with(&[
            ("github:1", "acme/web"),
            ("github:5", "acme/shared-ui"),
            ("github:7", "acme/checkout"),
        ])),
        cx,
    );
    assert!(drawn(cx, "project-repo-2"), "the project's answer is the list now");
    // Remove asks first, then sends the DELETE.
    let shared = page.read_with(cx, |page, cx| page.project(cx).unwrap().repos[1].clone());
    page.update(cx, |page, cx| page.open_dialog(Dialog::RemoveRepo(shared.clone()), cx));
    assert!(project_writes(&backend).is_empty(), "nothing sent before the confirm");
    page.update(cx, |page, cx| page.remove_repo(shared, cx));
    cx.run_until_parked();
    delete(
        &backend,
        &nexus_client::projects::repo("web", "github:5"),
        Ok(web_with(&[("github:1", "acme/web"), ("github:7", "acme/checkout")])),
        cx,
    );
    let repos = page.read_with(cx, |page, cx| {
        page.project(cx)
            .unwrap()
            .repos
            .into_iter()
            .map(|repo| repo.full_name)
            .collect::<Vec<_>>()
    });
    assert_eq!(repos, ["acme/web", "acme/checkout"]);
}

#[gpui_kit::test]
fn a_refused_repository_change_says_why_and_a_403_demotes(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::General, cx);
    let web = page.read_with(cx, |page, cx| page.project(cx).unwrap().repos[0].clone());
    page.update(cx, |page, cx| page.remove_repo(web, cx));
    cx.run_until_parked();
    delete(
        &backend,
        &nexus_client::projects::repo("web", "github:1"),
        refused(403, "forbidden"),
        cx,
    );
    assert!(drawn(cx, "project-repos-refused"));
    assert!(
        drawn(cx, "project-general-lock"),
        "no longer an admin: the lock line, controls off"
    );
    assert!(drawn(cx, "project-repo-1"), "nothing left the list");
}

#[gpui_kit::test]
fn a_member_reads_general_with_the_lock_line_and_no_delete(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "web", "name": "Web App", "role": "member", "ownerKind": "org",
        "repos": [{"repoKey": "github:1", "fullName": "acme/web"}]}]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    open(&workspace, "gw:web", Tab::General, cx);
    assert!(drawn(cx, "project-general-lock"));
    assert!(drawn(cx, "project-general-name-read"));
    assert!(!drawn(cx, "project-general-name"));
    assert!(!drawn(cx, "project-repos-add"));
    assert!(!drawn(cx, "project-general-danger"));
}

#[gpui_kit::test]
fn this_computer_offers_to_set_up_a_project_with_no_copy_here(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    // A folder here only shares a repository: it is not this project's copy.
    workspace.update(cx, |workspace, _| {
        workspace.projects = vec![folder("other", Some("git@github.com:acme/web.git"))]
    });
    gateway(&workspace, &backend, "acme", cx);
    workspace.update(cx, |workspace, cx| {
        workspace.open_overlay(super::overlay::Overlay::ProjectMenu("gw:web".into()));
        cx.notify();
    });
    assert!(drawn(cx, "project-folder-trust"));
    let action = cx.debug_bounds("project-folder-trust").unwrap();
    cx.simulate_click(action.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "project-here-none"));
    assert!(drawn(cx, "project-here-set-up"));
    assert!(
        drawn(cx, "project-here-existing"),
        "an existing clone can become this project's folder"
    );
    workspace.read_with(cx, |workspace, _| {
        assert!(
            workspace.claude_trust.saving.is_empty(),
            "association does not grant trust"
        );
        assert_eq!(workspace.groups.groups.gateway_link("other"), None);
    });
    assert!(drawn(cx, "project-here-pin-row") && drawn(cx, "project-here-hide-row"));
    assert!(!drawn(cx, "project-here-trust-row"), "no folder: nothing to trust");
}

/// Board F1: Clone it here names the folder Set up clones into, before the click.
#[gpui_kit::test]
fn this_computer_names_the_folder_set_up_clones_into(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    let page = open(&workspace, "gw:web", Tab::Computer, cx);
    assert!(drawn(cx, "project-here-clone-row") && drawn(cx, "project-here-existing-row"));
    let here = page.read_with(cx, |page, cx| page.here(cx).unwrap());
    let to = here
        .clone_to
        .expect("a project with no folder here has one to clone into");
    assert!(to.parent().unwrap().ends_with("projects"), "{to:?}");
}

/// Board F2: a project with no repositories has nothing to clone. Set up is off; Choose… still links a folder.
#[gpui_kit::test]
fn this_computer_turns_set_up_off_for_a_project_with_no_repositories(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "web", "name": "Web App", "role": "admin", "ownerKind": "org", "repos": []}]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    open(&workspace, "gw:web", Tab::Computer, cx);
    assert!(drawn(cx, "project-here-existing"));
    let set_up = cx.debug_bounds("project-here-set-up").unwrap();
    cx.simulate_click(set_up.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "clone-here-folder"), "nothing to clone: no set-up dialog");
}

/// Board C3: while the set-up dialog is minimized, Folder shows its row with Open and Cancel instead of the choices.
#[gpui_kit::test]
fn this_computer_shows_a_minimized_set_up_with_open_and_cancel(cx: &mut TestAppContext) {
    // The set-up dialog reads the agents; a fixture answers here instead of waking the test from a runtime thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    open(&workspace, "gw:web", Tab::Computer, cx);
    let set_up = cx.debug_bounds("project-here-set-up").unwrap();
    cx.simulate_click(set_up.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "clone-here"));
    // Minimized: tests have no git, so its clone failed, and the row says so.
    let minimize = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let dialog = workspace.groups.clone_here.as_ref().unwrap().dialog.clone();
            dialog.update(cx, |dialog, cx| {
                dialog.minimized = Some(cx.background_executor().now());
                cx.notify();
            });
            cx.notify();
        });
        cx.executor().advance_clock(crate::motion::UI_EXIT);
        cx.run_until_parked();
    };
    minimize(&workspace, cx);
    assert!(drawn(cx, "project-here-setting-up"));
    assert!(!drawn(cx, "project-here-none"), "the row takes the choices' place");
    assert!(!drawn(cx, "clone-here"));
    // Open brings the dialog back.
    let open_button = cx.debug_bounds("project-here-setting-up-open").unwrap();
    cx.simulate_click(open_button.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "clone-here"));
    // Cancel stops it, with no confirm: the choices come back.
    minimize(&workspace, cx);
    let cancel = cx.debug_bounds("project-here-setting-up-cancel").unwrap();
    cx.simulate_click(cancel.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| assert!(workspace.groups.clone_here.is_none()));
    assert!(drawn(cx, "project-here-none"));
    assert!(!drawn(cx, "project-here-setting-up"));
}

#[test]
fn the_setting_up_line_counts_what_is_in() {
    use super::project_settings_here::SettingUp;
    let mut at = SettingUp {
        now: "Cloning acme/web".into(),
        done: 1,
        total: 2,
        failed: false,
    };
    assert_eq!(at.line(), "1 of 2 repositories in, then its setup runs.");
    assert_eq!(at.fraction(), 0.5);
    at.total = 1;
    at.done = 0;
    assert_eq!(at.line(), "0 of 1 repository in, then its setup runs.");
    at.failed = true;
    assert!(at.line().contains("stopped"));
}

#[gpui_kit::test]
fn this_computer_shows_the_own_copy_and_its_run_place(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "acme", cx);
    // After the organization's groups read: they would replace the link.
    workspace.update(cx, |workspace, _| {
        workspace.projects = vec![folder("mine", Some("git@github.com:acme/web.git"))];
        workspace.groups.groups.set_gateway_link("mine", "web");
        workspace.save_groups();
    });
    let linked = workspace.read_with(cx, |workspace, _| {
        workspace.groups.groups.gateway_link("mine").map(str::to_string)
    });
    assert_eq!(linked.as_deref(), Some("web"), "the link holds before the page opens");
    let page = open(&workspace, "gw:web", Tab::Computer, cx);
    let projects = workspace.read_with(cx, |workspace, _| {
        let ids: Vec<String> = workspace.projects.iter().map(|project| project.id.clone()).collect();
        (ids, workspace.groups.groups.gateway_link("mine").map(str::to_string))
    });
    assert_eq!(
        projects,
        (vec!["mine".to_string()], Some("web".to_string())),
        "projects and link after opening"
    );
    let here = page.read_with(cx, |page, cx| page.here(cx).unwrap());
    assert_eq!(here.locals, ["mine"], "the linked folder is the project's copy here");
    assert!(drawn(cx, "project-here-runs"));
    // No checked setup yet: new sessions still run in the cloud, and nothing blocks it.
    assert_eq!(here.runs.map(|runs| (runs.cloud, runs.blocked)), Some((true, None)));
    // Pinning goes to this computer's groups.
    page.update_in(cx, |page, window, cx| {
        page.here_do(window, cx, |workspace, row, gateway, _, cx| {
            Here::set_pinned(workspace, row, gateway, true, cx)
        })
    });
    let pinned = workspace.read_with(cx, |workspace, _| workspace.groups.groups.gateway_pin("web"));
    assert_eq!(pinned, Some(true));
}

#[gpui_kit::test]
fn a_project_with_no_setup_shows_no_chip(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    let list = json!({"data": [{"id": "fresh", "name": "Fresh", "role": "admin"}]});
    gateway_with(&workspace, &backend, "acme", list, cx);
    // Made before the Nexus default: nothing saved, and the Gateway's old check said "No setup script" failed. The
    // default runs, so nothing asks for setup.
    answer(
        &backend,
        &setup("fresh"),
        Ok(json!({"status": "failed", "failedStep": "No setup script"})),
        cx,
    );
    for selector in [
        "project-status-ready",
        "project-status-not-checked",
        "project-status-needs-setup",
        "project-status-verifying",
        "project-status-failed",
    ] {
        assert!(!drawn(cx, selector), "{selector} stays hidden");
    }
    let none = Setup {
        status: Some(SetupStatus::Failed),
        ..Default::default()
    };
    assert_eq!(super::projects_mode::chip_of(&none), None);
}

#[gpui_kit::test]
fn local_mode_shows_the_page_with_no_project_call_and_no_write(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    workspace.update(cx, |workspace, _| {
        workspace.projects = vec![folder("web", Some("git@github.com:acme/web.git"))]
    });
    read(&workspace, account("acme", "p1"), cx);
    answer(&backend, PROBE_PATH, refused(404, "not_found"), cx);
    let from = backend.sent().len();
    let page = open(&workspace, "web", Tab::Members, cx);
    assert!(drawn(cx, "project-page-unavailable"));
    names(&backend, cx);
    assert!(
        drawn(cx, "project-org-person-0"),
        "the organization's people, read-only"
    );
    for tab in [Tab::Setup, Tab::Secrets, Tab::Members] {
        page.update(cx, |page, cx| page.open_tab(tab, cx));
        assert!(drawn(cx, "project-page-unavailable"));
    }
    page.update_in(cx, |page, window, cx| {
        page.change_member(carol(), None, "Carol Chen".into(), cx);
        page.save_setup(Some("x".into()), cx);
        page.delete_secret("X".into(), cx);
        page.save_secret(window, cx);
    });
    cx.run_until_parked();
    let project_calls = backend
        .sent()
        .iter()
        .filter(|(_, path)| path.starts_with(PROBE_PATH))
        .count();
    assert_eq!(project_calls, 1, "only the probe: no /v1/projects call from the page");
    assert!(project_writes(&backend).is_empty());
    // From the page's opening on: nothing but reads of the organization's lists.
    for (verb, path) in &backend.sent()[from..] {
        assert!(!path.starts_with(PROBE_PATH), "the page sent {verb:?} {path}");
        assert_eq!(*verb, Verb::Get, "the page sent a write: {verb:?} {path}");
    }
}

#[gpui_kit::test]
fn folder_trust_can_be_retried_granted_and_revoked_later(cx: &mut TestAppContext) {
    use super::runs::{Runs, Source};
    use futures::channel::oneshot;
    use nexus_workbench::claude_trust::ClaudeTrust;
    use std::sync::{Arc, Mutex};
    let (workspace, backend, cx) = fixture(cx);
    workspace.update(cx, |workspace, _| workspace.projects = vec![folder("web", None)]);
    read(&workspace, account("acme", "p1"), cx);
    answer(&backend, PROBE_PATH, refused(404, "not_found"), cx);
    let state = Arc::new(Mutex::new((None::<bool>, true)));
    let calls = state.clone();
    let runs = Runs::deferred_source(
        Source::Local {
            data: "fixture-store".into(),
            scope: "fixture-org".into(),
        },
        Arc::new(move |name, args| {
            let (reply, receive) = oneshot::channel();
            let mut state = calls.lock().unwrap();
            let result = match name {
                "wb_project_claude_trust" if state.1 => {
                    state.1 = false;
                    Err("Unavailable".into())
                }
                "wb_project_claude_trust" => Ok(json!(ClaudeTrust {
                    trusted: state.0,
                    ..Default::default()
                })),
                "wb_project_claude_trust_set" => {
                    assert_eq!(args["projectId"], "web");
                    state.0 = Some(args["trusted"].as_bool().unwrap());
                    Ok(json!(ClaudeTrust {
                        trusted: state.0,
                        ..Default::default()
                    }))
                }
                "wb_project_memory_sharing" => Ok(json!("shared")),
                _ => panic!("unexpected request: {name}"),
            };
            reply.send(result).unwrap();
            receive
        }),
    );
    workspace.update(cx, |workspace, _| {
        workspace.code_state.run_fixtures.insert("web".into(), runs);
    });
    let page = open(&workspace, "web", Tab::Computer, cx);
    assert!(drawn(cx, "project-here-trust-row"));
    assert!(drawn(cx, "project-here-trust-retry"));
    let retry = cx.debug_bounds("project-here-trust-retry").unwrap();
    cx.simulate_click(retry.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(state.lock().unwrap().0, None);
    assert!(!drawn(cx, "project-here-trust-retry"));
    for trusted in [true, false] {
        let toggle = cx.debug_bounds("project-here-trust").unwrap();
        cx.simulate_click(toggle.center(), gpui_kit::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(state.lock().unwrap().0, Some(trusted));
        assert_eq!(
            page.read_with(cx, |page, cx| page.here(cx).unwrap().trusted),
            Some(trusted)
        );
        assert!(drawn(cx, "project-here-trust-row"));
    }
}

//! The projects mode against a scripted Backend: each probe waits until the test answers it.
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use super::super::{Auth, Workspace, machine_source::MachineSource};
use super::{Cloud, cloud_default_row, cloud_parts, status_slot};
use crate::gateway::Account;
use crate::models::projects_mode::{Mode, PROBE_DEADLINE};
use futures::channel::mpsc;
use gpui_kit::{AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use nexus_client::projects::LIST as PROBE_PATH;
use serde_json::{Value, json};
use std::sync::Arc;
use test_backend::BackendFixture;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// An account in organization `org`, as person `person`. Each test uses its own organizations: the saved modes share
/// one file per test process.
fn account(org: &str, person: &str) -> Account {
    let mut account = Account::from_json(&json!({
        "tenant": {"id": org, "slug": org, "name": format!("Org {org}"), "kind": "organization"},
        "user": {"id": person, "email": "reader@example.test"}
    }))
    .expect("account");
    account.person_id = Some(person.into());
    account
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, Arc<BackendFixture>) {
    cx.update(gpui_kit::init);
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let mut entity = None;
    cx.add_window(|window, cx| {
        entity = Some(cx.new(|cx| {
            let mut workspace = Workspace::with_machine_source(
                backend.clone(),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = Task::ready(());
            workspace._subscriptions.clear();
            workspace.auth = Auth::SignedIn;
            workspace
        }));
        Empty
    });
    (entity.unwrap(), backend)
}

/// The account is read: the window takes it and probes.
fn read(workspace: &Entity<Workspace>, account: Account, cx: &mut TestAppContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.projects_account_read(&account, cx);
        workspace.org_scope.put_account(Some(account), cx);
    });
    cx.run_until_parked();
}

fn answer(backend: &BackendFixture, value: nexus_client::Result<Value>, cx: &mut TestAppContext) {
    let pending = backend.take(PROBE_PATH);
    assert_eq!(pending.verb, crate::gateway::Verb::Get);
    let _ = pending.answer.send(value);
    cx.run_until_parked();
}

fn status(code: u16) -> nexus_client::Result<Value> {
    Err(nexus_client::error::failed_answer(code, r#"{"error":{"code":"x","message":"x"}}"#).into())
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

fn mode(workspace: &Entity<Workspace>, cx: &TestAppContext) -> Mode {
    workspace.read_with(cx, |workspace, cx| workspace.org_scope.projects_mode.read(cx).mode())
}

fn saved(org: &str, person: &str) -> Option<Mode> {
    crate::models::projects_mode::load(&format!("https://gateway.example.test|{person}|{org}"))
}

#[gpui_kit::test]
fn a_200_turns_gateway_mode_on_and_saves_it(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    read(&workspace, account("ok-200", "p1"), cx);
    assert_eq!(
        mode(&workspace, cx),
        Mode::Local,
        "no saved mode yet: Local until the probe answers"
    );
    answer(&backend, Ok(json!({"projects": []})), cx);
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    assert_eq!(saved("ok-200", "p1"), Some(Mode::Gateway));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.project_cloud(cx), Some(Cloud::Available))
    });
}

#[gpui_kit::test]
fn a_404_is_local_mode_with_the_line_and_is_never_asked_again(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    crate::models::projects_mode::save("https://gateway.example.test|p1|off-404", Mode::Gateway).unwrap();
    read(&workspace, account("off-404", "p1"), cx);
    answer(&backend, status(404), cx);
    assert_eq!(mode(&workspace, cx), Mode::Local);
    assert_eq!(saved("off-404", "p1"), Some(Mode::Local));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.project_cloud(cx),
            Some(Cloud::Unavailable(
                "Cloud projects aren't on for Org off-404 yet.".into()
            ))
        );
    });
    // The same account read again (a refresh) does not probe again.
    read(&workspace, account("off-404", "p1"), cx);
    cx.executor().advance_clock(PROBE_DEADLINE * 2);
    cx.run_until_parked();
    assert_eq!(probes(&backend), 0);
}

#[gpui_kit::test]
fn a_500_keeps_the_saved_mode_or_local_without_one(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    crate::models::projects_mode::save("https://gateway.example.test|p1|kept-500", Mode::Gateway).unwrap();
    read(&workspace, account("kept-500", "p1"), cx);
    answer(&backend, status(500), cx);
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    assert_eq!(saved("kept-500", "p1"), Some(Mode::Gateway));

    let (workspace, backend) = fixture(cx);
    read(&workspace, account("none-500", "p1"), cx);
    answer(&backend, status(503), cx);
    assert_eq!(mode(&workspace, cx), Mode::Local);
    assert_eq!(saved("none-500", "p1"), None, "a failure saves nothing");
}

#[gpui_kit::test]
fn a_probe_past_its_deadline_keeps_the_saved_mode(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    crate::models::projects_mode::save("https://gateway.example.test|p1|slow", Mode::Gateway).unwrap();
    read(&workspace, account("slow", "p1"), cx);
    assert_eq!(probes(&backend), 1);
    cx.executor()
        .advance_clock(PROBE_DEADLINE + std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.org_scope.projects_mode.read(cx).probing())
    });
    // The call is dropped at the deadline, so no late answer can change the mode.
    assert_eq!(probes(&backend), 0);
    assert_eq!(saved("slow", "p1"), Some(Mode::Gateway));
}

#[gpui_kit::test]
fn an_organization_switch_draws_its_own_saved_mode_and_drops_the_old_answer(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    crate::models::projects_mode::save("https://gateway.example.test|p1|switch-b", Mode::Gateway).unwrap();
    read(&workspace, account("switch-a", "p1"), cx);
    let left = backend.take(PROBE_PATH);
    read(&workspace, account("switch-b", "p1"), cx);
    assert_eq!(mode(&workspace, cx), Mode::Gateway, "B's saved mode, at once");
    // A's answer arrives after the switch: it changes nothing, for either organization.
    let _ = left.answer.send(status(404));
    cx.run_until_parked();
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    assert_eq!(saved("switch-a", "p1"), None);
    answer(&backend, status(404), cx);
    assert_eq!(mode(&workspace, cx), Mode::Local);
    assert_eq!(saved("switch-b", "p1"), Some(Mode::Local));
}

#[gpui_kit::test]
fn another_person_in_the_same_organization_has_their_own_mode(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    read(&workspace, account("people", "p1"), cx);
    answer(&backend, Ok(json!({"projects": []})), cx);
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    // A sign-out forgets the window's account; the next one probes for itself.
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.projects_mode.update(cx, |mode, _| mode.forget())
    });
    read(&workspace, account("people", "p2"), cx);
    assert_eq!(mode(&workspace, cx), Mode::Local, "p2 has no saved mode");
    answer(&backend, status(404), cx);
    assert_eq!(saved("people", "p1"), Some(Mode::Gateway));
    assert_eq!(saved("people", "p2"), Some(Mode::Local));
}

/// Each part is built in both modes. A greyed row once set a second hover style, and GPUI panicked when the menu
/// opened.
#[gpui_kit::test]
fn every_part_builds_in_both_modes(cx: &mut TestAppContext) {
    let (workspace, backend) = fixture(cx);
    read(&workspace, account("parts", "p1"), cx);
    let palette =
        crate::palette::Palette::for_choice(crate::palette::ThemeChoice::Dark, gpui_kit::WindowAppearance::Dark);
    let build = |workspace: &Entity<Workspace>, row: &str, chip: bool, cx: &mut TestAppContext| {
        workspace.update(cx, |workspace, cx| {
            assert!(cloud_parts(workspace.project_link(row, cx), palette).is_some());
            // In Gateway mode the row shows inside a Gateway project (`cloud_default.rs`).
            let default = super::DefaultRow {
                checked: false,
                blocked: None,
                pick: std::rc::Rc::new(|_, _| {}),
            };
            assert!(cloud_default_row(workspace.project_cloud(cx), Some(default), palette).is_some());
            assert_eq!(status_slot(workspace.project_link(row, cx), palette).is_some(), chip);
        });
    };
    assert_eq!(mode(&workspace, cx), Mode::Local);
    // Local mode draws no chip (#364): no greyed cloud, no tooltip.
    build(&workspace, "p", false, cx);
    answer(
        &backend,
        Ok(json!({"data": [{"id": "p", "name": "P", "role": "admin"}]})),
        cx,
    );
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    // A Gateway project with no saved script shows no chip, even when an old check says it failed.
    let set = |workspace: &Entity<Workspace>, version: Option<u64>, cx: &mut TestAppContext| {
        workspace.update(cx, |workspace, cx| {
            workspace.org_scope.projects_mode.update(cx, |mode, _| {
                mode.set_setup_for_test(
                    "p",
                    crate::models::project_parts_parse::Setup {
                        status: Some(crate::models::project_store::SetupStatus::Failed),
                        current_version: version,
                        ..Default::default()
                    },
                )
            })
        })
    };
    set(&workspace, None, cx);
    build(&workspace, "gw:p", false, cx);
    // Its saved script's failed check shows once its status is read.
    set(&workspace, Some(2), cx);
    build(&workspace, "gw:p", true, cx);
    // A folder in no Gateway project has nothing to open in Gateway mode.
    workspace.update(cx, |workspace, cx| assert!(workspace.project_link("p", cx).is_none()));
}

/// A check that Nexus's own GitHub connection failed names that connection, not the machine's `gh`, and its click
/// opens Settings instead of Setup.
#[test]
fn a_missing_github_connection_names_nexuss_connection_and_opens_settings() {
    use super::{chip_opens_github, chip_tip};
    use crate::models::project_parts_parse::Setup;
    use crate::models::project_store::SetupStatus;
    let failed = |step: &str, code: Option<&str>| Setup {
        status: Some(SetupStatus::Failed),
        current_version: Some(3),
        failed_step: Some(step.into()),
        failed_code: code.map(str::to_string),
        ..Default::default()
    };
    let gateway = failed(
        "Connect your GitHub account so Nexus can read this project's repositories",
        None,
    );
    assert!(chip_opens_github(&gateway));
    assert!(chip_opens_github(&failed("x", Some("github_connection_required"))));
    let tip = chip_tip(&gateway);
    assert!(
        tip.starts_with("Setup version 3 wasn't checked. Nexus's GitHub connection"),
        "{tip}"
    );
    assert!(tip.contains("Settings › Cloud"), "{tip}");
    assert!(
        tip.contains("gh sign-in on your machines is a separate connection"),
        "{tip}"
    );
    assert!(tip.ends_with("Click to open Settings."), "{tip}");
    assert!(
        !tip.contains("New cloud sessions run it"),
        "the script did not fail: {tip}"
    );
    // A failed step of the script still opens Setup.
    assert!(!chip_opens_github(&failed("make db-up", None)));
}

/// Only a saved script shows a chip, and only while it is checked or after it failed.
#[test]
fn the_chip_shows_only_a_saved_script_being_checked_or_failed() {
    use super::{Chip, chip_of, chip_tip};
    use crate::models::project_parts_parse::Setup;
    use crate::models::project_store::SetupStatus;
    let setup = |status: Option<SetupStatus>, version: Option<u64>| Setup {
        status,
        current_version: version,
        verified_version: Some(4),
        failed_step: Some("make db-up".into()),
        ..Default::default()
    };
    for status in [
        None,
        Some(SetupStatus::Unknown),
        Some(SetupStatus::Ok),
        Some(SetupStatus::Verifying),
        Some(SetupStatus::Failed),
    ] {
        assert_eq!(chip_of(&setup(status, None)), None, "no saved script: {status:?}");
    }
    assert_eq!(chip_of(&setup(Some(SetupStatus::Ok), Some(5))), None);
    assert_eq!(chip_of(&setup(Some(SetupStatus::Unknown), Some(5))), None);
    assert_eq!(chip_of(&setup(None, Some(5))), None, "not read yet");
    assert_eq!(
        chip_of(&setup(Some(SetupStatus::Verifying), Some(5))),
        Some(Chip::Verifying)
    );
    assert_eq!(chip_of(&setup(Some(SetupStatus::Failed), Some(5))), Some(Chip::Failed));
    assert_eq!(
        chip_tip(&setup(Some(SetupStatus::Failed), Some(5))).as_ref(),
        "Setup version 5 failed at make db-up. New cloud sessions run it, so their setup fails too. Click to open Setup."
    );
    assert_eq!(
        chip_tip(&setup(Some(SetupStatus::Verifying), Some(5))).as_ref(),
        "Setup version 5 is being checked on a clean cloud machine. Click to open Setup."
    );
}

#[gpui_kit::test]
fn a_cold_start_draws_the_saved_mode_before_the_probe_answers(cx: &mut TestAppContext) {
    let (first, backend) = fixture(cx);
    read(&first, account("cold", "p1"), cx);
    answer(&backend, Ok(json!({"projects": []})), cx);
    drop(first);
    // The next launch: a new window reads the same account and is in Gateway mode on its first frame.
    let (workspace, backend) = fixture(cx);
    read(&workspace, account("cold", "p1"), cx);
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
    assert_eq!(probes(&backend), 1, "it still checks once");
    // Offline: the probe fails, and the mode stays.
    answer(
        &backend,
        Err(nexus_client::Error::Transport(nexus_client::Transport::Unreachable(
            "offline".into(),
        ))),
        cx,
    );
    assert_eq!(mode(&workspace, cx), Mode::Gateway);
}

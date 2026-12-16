//! An agent's `project.create` against a scripted Backend: New project is filled and pressed as the person would, the
//! answer waits for the made project, and nothing opens Setup after.
#[path = "project_writes_harness.rs"]
mod harness;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use harness::*;
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::Workspace;
use crate::gateway::Verb;

type Answered = Rc<RefCell<Option<Result<Value, OrchError>>>>;

/// Ask the window to make `name` with `repos`, as `windows/agent.rs` does; the answer lands in what this returns.
fn ask(workspace: &Entity<Workspace>, name: &str, repos: &[&str], cx: &mut VisualTestContext) -> Answered {
    let answered: Answered = Rc::default();
    let into = answered.clone();
    let (name, repos) = (name.to_string(), repos.iter().map(|repo| repo.to_string()).collect());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.agent_create_project(
            name,
            repos,
            false,
            Box::new(move |answer| *into.borrow_mut() = Some(answer)),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    answered
}

/// Answer the dialog's three reads.
fn lists(backend: &BackendFixture, cx: &mut VisualTestContext) {
    answer(backend, LINKED_REPOS, Ok(linked()), cx);
    answer(backend, ORG_MEMBERS, Ok(json!({"members": []})), cx);
    answer(backend, TEAMS, Ok(json!({"teams": []})), cx);
}

fn made(id: &str, name: &str) -> nexus_client::Result<Value> {
    Ok(json!({"id": id, "name": name, "role": "admin", "ownerKind": "org", "repos": []}))
}

fn is_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| workspace.groups.new_project.is_some())
}

fn code(answered: &Answered) -> Option<OrchCode> {
    answered
        .borrow()
        .as_ref()
        .and_then(|answer| answer.as_ref().err().map(|error| error.code))
}

#[gpui_kit::test]
fn an_agent_makes_a_project_with_its_repo_and_no_setup_opens(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "agent-create", cx);
    let answered = ask(&workspace, "Checkout", &["ACME/checkout"], cx);
    assert!(is_open(&workspace, cx), "the person sees New project filled in");
    assert!(
        answered.borrow().is_none(),
        "no answer before the repositories are listed"
    );
    lists(&backend, cx);
    let create = write(&backend, PROBE_PATH, made("chk", "Checkout"), cx);
    assert_eq!(create.verb, Verb::Post);
    assert_eq!(create.body, Some(json!({"name": "Checkout"})));
    assert!(answered.borrow().is_none(), "no answer while a step runs");
    write(&backend, &repo("chk", "github:7"), Ok(json!({"id": "chk"})), cx);
    assert_eq!(
        answered.borrow().clone(),
        Some(Ok(
            json!({"project_id": "chk", "name": "Checkout", "repos": ["ACME/checkout"]})
        ))
    );
    // Made and ready: the dialog closed, the project is picked in the sidebar, and no page asks for a setup.
    assert!(!is_open(&workspace, cx));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.org_scope.projects_mode.read(cx).made(), Some("gw:chk"));
        assert!(workspace.org_scope.project_ui.page().is_none(), "nothing opens Setup");
        assert!(workspace.groups.agent_create.is_none());
    });
}

#[gpui_kit::test]
fn a_repo_the_organization_does_not_link_is_refused_and_nothing_is_sent(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "agent-unlinked", cx);
    let answered = ask(&workspace, "Checkout", &["acme/nope"], cx);
    lists(&backend, cx);
    assert_eq!(code(&answered), Some(OrchCode::BadInput));
    let message = answered
        .borrow()
        .clone()
        .and_then(Result::err)
        .map(|error| error.message);
    assert!(
        message.is_some_and(|message| message.contains("acme/checkout")),
        "it lists the linked ones"
    );
    assert!(!is_open(&workspace, cx), "the agent's dialog closes");
    assert!(project_writes(&backend).is_empty());
}

#[gpui_kit::test]
fn a_taken_name_answers_why_and_closes_the_dialog(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "agent-taken", cx);
    let answered = ask(&workspace, "Web App", &[], cx);
    lists(&backend, cx);
    write(&backend, PROBE_PATH, refused(409, "project_slug_taken"), cx);
    assert_eq!(code(&answered), Some(OrchCode::Failed));
    assert!(!is_open(&workspace, cx));
    workspace.read_with(cx, |workspace, _| assert!(workspace.groups.agent_create.is_none()));
}

#[gpui_kit::test]
fn the_persons_open_dialog_is_left_alone(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "agent-busy", cx);
    workspace.update_in(cx, |workspace, window, cx| workspace.open_new_project(window, cx));
    cx.run_until_parked();
    let answered = ask(&workspace, "Checkout", &[], cx);
    assert_eq!(code(&answered), Some(OrchCode::Failed));
    assert!(is_open(&workspace, cx), "the person's dialog stays");
    assert!(project_writes(&backend).is_empty());
}

#[gpui_kit::test]
fn closing_new_project_before_it_is_made_answers_the_agent(cx: &mut TestAppContext) {
    let (workspace, backend, cx) = fixture(cx);
    gateway(&workspace, &backend, "agent-closed", cx);
    let answered = ask(&workspace, "Checkout", &["acme/checkout"], cx);
    let dialog = workspace.read_with(cx, |workspace, _| {
        workspace.groups.new_project.as_ref().unwrap().0.clone()
    });
    dialog.update_in(cx, |dialog, window, cx| dialog.close(window, cx));
    cx.run_until_parked();
    assert_eq!(code(&answered), Some(OrchCode::Failed));
    assert!(project_writes(&backend).is_empty());
}

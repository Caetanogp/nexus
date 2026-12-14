//! What New project's and Import's view tests share: a Workspace against a scripted Backend, in Gateway mode with a
//! seeded list, and helpers to answer its requests.
#![allow(dead_code)]

use std::sync::Arc;

use futures::channel::mpsc;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::super::{Auth, Workspace, machine_source::MachineSource};
pub(super) use super::test_backend::{BackendFixture, Pending};
use crate::code::CodeProject;
use crate::gateway::Account;
use crate::projects_mode::Mode;
#[allow(unused_imports)]
pub(super) use nexus_client::projects::{LINKED_REPOS, LIST as PROBE_PATH, ORG_MEMBERS, TEAMS, member, repo};

pub(super) fn account(org: &str, person: &str) -> Account {
    let mut account = Account::from_json(&json!({
        "tenant": {"id": org, "slug": org, "name": "Acme", "kind": "organization"},
        "user": {"id": person, "email": "alice@acme.test", "name": "Alice Admin"}
    }))
    .expect("account");
    account.person_id = Some(person.into());
    account.role = "owner".into();
    account
}

pub(super) fn scope(org: &str, person: &str) -> String {
    format!("https://gateway.example.test|{person}|{org}")
}

pub(super) fn seeded() -> Value {
    json!({"data": [
        {"id": "web", "name": "Web App", "role": "admin", "ownerKind": "org",
         "repos": [{"repoKey": "github:1", "fullName": "acme/web"}, {"repoKey": "github:5", "fullName": "acme/shared-ui"}]},
        {"id": "pay", "name": "Payments API", "role": "admin", "ownerKind": "org",
         "repos": [{"repoKey": "github:3", "fullName": "acme/payments"}, {"repoKey": "github:5", "fullName": "acme/shared-ui"}]}
    ]})
}

pub(super) fn linked() -> Value {
    json!({"repositories": [
        {"id": "bench:1", "fullName": "acme/web", "private": true},
        {"id": "bench:7", "fullName": "acme/checkout", "private": true},
        {"id": "bench:8", "fullName": "acme/notes", "private": false},
        {"id": "bench:9", "fullName": "acme/infra-secrets", "private": true}
    ]})
}

pub(super) fn folder(id: &str, remote: Option<&str>) -> CodeProject {
    CodeProject {
        id: id.into(),
        name: id.into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: remote.map(String::from).into_iter().collect(),
        sessions: Vec::new(),
        machine: None,
        added_at: 1,
        empty_workspace: false,
    }
}

pub(super) fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, Arc<BackendFixture>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // The page's dialogs read the agents (`code_run::read_agents`). Without the fixture, that read runs on the
    // `nexus-code` runtime thread, and its answer wakes a task outside the test scheduler, which then panics
    // ("Your test is not deterministic"; seen on Windows). The catalog is thread-local, and each test has its own
    // thread, so the fixture lasts the whole test.
    std::mem::forget(crate::code_run::fixture_agents(Vec::new()));
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let gate = backend.clone();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(gate, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace.fixture_terminal_views();
        workspace._code_poll = Task::ready(());
        workspace._subscriptions.clear();
        // The window follows its projects model, as it does outside tests.
        let projects_mode = workspace.org_scope.projects_mode.clone();
        workspace
            ._subscriptions
            .extend(Workspace::follow_projects(&projects_mode, cx));
        workspace.auth = Auth::SignedIn;
        workspace
    });
    (workspace, backend, cx)
}

pub(super) fn read(workspace: &Entity<Workspace>, account: Account, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.projects_account_read(&account, cx);
        workspace.org_scope.put_account(Some(account), cx);
        cx.notify();
    });
    cx.run_until_parked();
}

/// Answer the pending read of `path`.
pub(super) fn answer(
    backend: &BackendFixture,
    path: &str,
    value: nexus_client::Result<Value>,
    cx: &mut VisualTestContext,
) -> Pending {
    reply(backend.take_verb(crate::gateway::Verb::Get, path), value, cx)
}

/// Answer the pending write to `path` (a POST, PUT or PATCH), with what it sent.
pub(super) fn write(
    backend: &BackendFixture,
    path: &str,
    value: nexus_client::Result<Value>,
    cx: &mut VisualTestContext,
) -> Pending {
    let verb = [
        crate::gateway::Verb::Post,
        crate::gateway::Verb::Put,
        crate::gateway::Verb::Patch,
    ]
    .into_iter()
    .find(|verb| backend.waits(*verb, path))
    .unwrap_or_else(|| panic!("No pending write to {path}"));
    reply(backend.take_verb(verb, path), value, cx)
}

fn reply(pending: Pending, value: nexus_client::Result<Value>, cx: &mut VisualTestContext) -> Pending {
    let seen = Pending {
        verb: pending.verb,
        path: pending.path.clone(),
        body: pending.body.clone(),
        key: pending.key.clone(),
        answer: futures::channel::oneshot::channel().0,
        consumed: pending.consumed.clone(),
    };
    let _ = pending.answer.send(value);
    cx.run_until_parked();
    seen
}

/// Gateway mode for `org`, with the seeded list read.
pub(super) fn gateway(workspace: &Entity<Workspace>, backend: &BackendFixture, org: &str, cx: &mut VisualTestContext) {
    crate::projects_mode::save(&scope(org, "p1"), Mode::Gateway).unwrap();
    read(workspace, account(org, "p1"), cx);
    answer(backend, PROBE_PATH, Ok(seeded()), cx);
}

pub(super) fn offline() -> nexus_client::Result<Value> {
    Err(nexus_client::Error::Transport(nexus_client::Transport::Unreachable(
        "offline".into(),
    )))
}

pub(super) fn refused(status: u16, code: &str) -> nexus_client::Result<Value> {
    let body = json!({"error": {"code": code, "message": code}}).to_string();
    Err(nexus_client::error::failed_answer(status, &body).into())
}

pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

pub(super) fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}

pub(super) fn names(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .org_scope
            .projects_mode
            .read(cx)
            .gateway_projects()
            .map(|listed| listed.projects.iter().map(|project| project.name.clone()).collect())
            .unwrap_or_default()
    })
}

/// Whether a read of `path` waits.
pub(super) fn waits(backend: &BackendFixture, path: &str) -> bool {
    backend.waits(crate::gateway::Verb::Get, path)
}

/// The writes to projects still waiting, in the order sent (presence and the like are left out).
pub(super) fn project_writes(backend: &BackendFixture) -> Vec<String> {
    backend
        .waiting()
        .into_iter()
        .filter(|path| path.starts_with(PROBE_PATH))
        .collect()
}

/// Whether a write to `path` waits.
pub(super) fn writes(backend: &BackendFixture, path: &str) -> bool {
    backend.waiting().iter().any(|waiting| waiting == path)
}

//! Connect uses the current person's Gateway. The browser and the clock belong to the test platform.
use super::*;
use crate::gateway::Verb;
use nexus_client::connectors::{CONNECTIONS, oauth};
use serde_json::{Value, json};

const URL: &str = "https://github.example.test/oauth";

fn connect(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |w, window, cx| w.open_github_connection(window, cx));
    cx.run_until_parked();
}

fn answer(backend: &BackendFixture, path: &str, value: Value, cx: &mut VisualTestContext) {
    let request = backend.take(path);
    if path == oauth("github") {
        assert_eq!(request.verb, Verb::Post);
        assert_eq!(request.body, Some(json!({"scope":"user"})));
    } else {
        assert_eq!(request.verb, Verb::Get);
    }
    request.answer.send(Ok(value)).unwrap();
    cx.run_until_parked();
}

fn personal(account: &str) -> Value {
    json!({"connector":"github", "scope":"user", "status":"active", "account":account})
}

#[gpui_kit::test]
fn connect_starts_one_personal_sign_in_only_after_a_click(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    assert!(drawn(cx, "cloud-setup-steps-GitHub"));
    assert!(!backend.waits(Verb::Post, &oauth("github")));
    assert!(cx.opened_url().is_none());
    let action = cx.debug_bounds("cloud-setup-action").expect("Connect GitHub");
    cx.simulate_click(action.center(), gpui_kit::Modifiers::none());
    cx.run_until_parked();
    assert!(backend.waits(Verb::Get, CONNECTIONS));
    connect(&w, cx);
    assert_eq!(backend.sent().iter().filter(|(_, path)| path == CONNECTIONS).count(), 1);
    answer(&backend, CONNECTIONS, json!({"connections": [personal("a")]}), cx);
    answer(&backend, &oauth("github"), json!({"authorizeUrl":URL}), cx);
    assert_eq!(cx.opened_url().as_deref(), Some(URL));
    connect(&w, cx);
    assert!(!backend.waits(Verb::Get, CONNECTIONS));
    tick(cx);
    answer(
        &backend,
        CONNECTIONS,
        json!({"connections": [personal("a"),personal("a"),
            {"connector":"github","scope":"org","status":"active","account":"org"},
            {"connector":"github","scope":"user","status":"active","account":"b","suspended":true},
            {"connector":"github","scope":"user","status":"active","name":"renamed"}
        ]}),
        cx,
    );
    assert!(waiting(&w, cx));
    tick(cx);
    answer(&backend, CONNECTIONS, json!({"connections": []}), cx);
    assert!(waiting(&w, cx), "a removal cannot complete sign-in");
    tick(cx);
    answer(&backend, CONNECTIONS, json!({"connections": [personal("b")]}), cx);
    assert!(!waiting(&w, cx));
    // This fixture has no cloud service. A fresh setup read replaces the earlier account with Not Here.
    assert!(w.read_with(cx, |w, _| matches!(w.cloud_ui.account, Some(Err(_)))));
}

fn tick(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(crate::wakeups::UNFOCUSED);
    cx.run_until_parked();
}

fn waiting(workspace: &Entity<Workspace>, cx: &VisualTestContext) -> bool {
    workspace.read_with(cx, |w, _| w.cloud_ui.github_wait.is_some())
}

#[gpui_kit::test]
fn a_failed_or_missing_baseline_never_starts_oauth(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    connect(&w, cx);
    backend
        .take(CONNECTIONS)
        .answer
        .send(Err(nexus_client::Transport::Other("offline".into()).into()))
        .unwrap();
    cx.run_until_parked();
    assert!(!waiting(&w, cx));
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({}), cx);
    assert!(!waiting(&w, cx));
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[null]}), cx);
    tick(cx);
    assert!(!waiting(&w, cx));
    assert!(!backend.waits(Verb::Post, &oauth("github")));
    assert!(!backend.waits(Verb::Get, CONNECTIONS));
    assert!(cx.opened_url().is_none());
}

#[gpui_kit::test]
fn a_refusal_opens_connections_without_a_project_modal_or_a_poll(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    w.update_in(cx, |w, window, cx| w.open_new_project(window, cx));
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[]}), cx);
    answer(
        &backend,
        &oauth("github"),
        json!({"authorizeUrl":"file:///invalid"}),
        cx,
    );
    assert!(!waiting(&w, cx));
    assert!(cx.opened_url().is_none());
    w.read_with(cx, |w, _| {
        use crate::workspace::{SettingsSection, View};
        assert!(w.groups.new_project.is_none());
        assert!(matches!(
            w.view,
            View::Settings(SettingsSection::Page(crate::pages::PageId::Connectors))
        ));
    });
    // Settings may fetch its own list once. It must not start the browser poll.
    let sent = || backend.sent().iter().filter(|(_, path)| path == CONNECTIONS).count();
    let count = sent();
    tick(cx);
    assert_eq!(sent(), count);
}

#[gpui_kit::test]
fn a_late_refusal_leaves_a_replacement_project_open(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    w.update_in(cx, |w, window, cx| w.open_new_project(window, cx));
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[]}), cx);
    let replacement = w.update_in(cx, |w, window, cx| {
        w.open_new_project(window, cx);
        w.groups.new_project.as_ref().unwrap().0.clone()
    });
    answer(&backend, &oauth("github"), json!({}), cx);
    w.read_with(cx, |w, cx| {
        assert_eq!(w.groups.new_project.as_ref().unwrap().0, replacement);
        assert!(!replacement.read(cx).github_waiting);
        assert!(!matches!(w.view, crate::workspace::View::Settings(_)));
    });
}

#[gpui_kit::test]
fn a_same_org_switch_cancels_a_delayed_link_and_sign_out_cancels_a_poll(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[]}), cx);
    let link = backend.take(&oauth("github"));
    w.update_in(cx, |w, window, cx| {
        w.account_view_fixture = true;
        w.handle(crate::gateway::Event::Account(identity("acme", "bob")), window, cx);
    });
    let _ = link.answer.send(Ok(json!({"authorizeUrl":URL})));
    cx.run_until_parked();
    assert!(cx.opened_url().is_none());
    assert!(!waiting(&w, cx));
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[]}), cx);
    answer(&backend, &oauth("github"), json!({"authorizeUrl":URL}), cx);
    tick(cx);
    let poll = backend.take(CONNECTIONS);
    w.update(cx, |w, cx| w.clear_session(cx));
    let _ = poll.answer.send(Ok(json!({"connections":[personal("late")]})));
    tick(cx);
    assert!(!waiting(&w, cx));
    assert!(!backend.waits(Verb::Get, CONNECTIONS));
    assert!(w.read_with(cx, |w, _| w.cloud_ui.account.is_none()));
}

#[gpui_kit::test]
fn five_minutes_includes_a_stalled_poll_and_its_reply_cannot_finish_a_retry(cx: &mut TestAppContext) {
    let backend = BackendFixture::new();
    let (w, cx) = session_with_backend(account(true, false), backend.clone(), cx);
    connect(&w, cx);
    answer(&backend, CONNECTIONS, json!({"connections":[]}), cx);
    answer(&backend, &oauth("github"), json!({"authorizeUrl":URL}), cx);
    tick(cx);
    let poll = backend.take(CONNECTIONS);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(300) - crate::wakeups::UNFOCUSED);
    cx.run_until_parked();
    assert!(!waiting(&w, cx));
    connect(&w, cx);
    let _ = poll.answer.send(Ok(json!({"connections":[personal("late")]})));
    cx.run_until_parked();
    assert!(waiting(&w, cx));
    assert!(backend.waits(Verb::Get, CONNECTIONS));
    assert_eq!(
        w.read_with(cx, |w, _| w.cloud_ui.account.clone()),
        Some(Ok(account(true, false)))
    );
}

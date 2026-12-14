//! The chat's skill list is read on the changes that can show it, not when the window draws. The Workspace here is
//! never drawn: its window's root is an empty view.

#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use crate::gateway::Account;
use crate::workspace::{Auth, View, Workspace, machine_source::MachineSource};
use gpui_kit::{AppContext, Context, Entity, IntoElement, Render, Task, TestAppContext, Window, div};
use serde_json::json;
use test_backend::BackendFixture;

struct Empty;
impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn account(org: &str) -> Option<Account> {
    Account::from_json(&json!({
        "tenant": {"id": org, "slug": org, "kind": "organization"},
        "user": {"id": "reader", "email": "reader@example.test"},
    }))
}

/// A signed-in Workspace, never drawn, whose composer holds `/`, on `view`; `with_account` puts the account in first.
fn fixture(cx: &mut TestAppContext, view: View, with_account: bool) -> Entity<Workspace> {
    cx.update(gpui_kit::init);
    let backend = BackendFixture::new();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let mut entity = None;
    cx.add_window(|window, cx| {
        entity = Some(cx.new(|cx| {
            let mut workspace =
                Workspace::with_machine_source(backend, events, arrivals, false, MachineSource::isolated(), window, cx);
            workspace._code_poll = Task::ready(());
            workspace.auth = Auth::SignedIn;
            workspace.view = view;
            if with_account {
                workspace.org_scope.put_account(account("org-a"), cx);
            }
            workspace.composer.text.update(cx, |state, cx| {
                state.set_value("/", window, cx);
                let end = gpui_kit::component::input::Position { line: 0, character: 1 };
                state.set_cursor_position(end, window, cx);
            });
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    entity.unwrap()
}

/// Opening the chat on a `/` already typed reads the list, with no frame drawn.
#[gpui_kit::test]
fn opening_the_chat_reads_the_skills(cx: &mut TestAppContext) {
    let workspace = fixture(cx, View::NewCode, true);
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.chat_skills.loading, "New session has no skill list");
    });
    workspace.update(cx, |workspace, cx| workspace.set_view(View::Chat, cx));
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.chat_skills.loading, "set_view read it")
    });
}

/// The account arriving reads the list for its organization, with no frame drawn.
#[gpui_kit::test]
fn the_account_arriving_reads_the_skills(cx: &mut TestAppContext) {
    let workspace = fixture(cx, View::Chat, false);
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.chat_skills.loading, "no account yet")
    });
    workspace.update(cx, |workspace, cx| {
        workspace.org_scope.put_account(account("org-a"), cx)
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.chat_skills.scope.contains("org-a"));
        assert!(workspace.chat_skills.loading, "the account read it");
    });
}

/// Another organization forgets the list the last one read, with no frame drawn.
#[gpui_kit::test]
fn another_organization_forgets_the_old_list(cx: &mut TestAppContext) {
    let workspace = fixture(cx, View::Chat, true);
    workspace.update(cx, |workspace, cx| {
        workspace.chat_skills.loading = false;
        workspace.chat_skills.rows = Some(Vec::new());
        workspace.org_scope.put_account(account("org-b"), cx);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.chat_skills.scope.contains("org-b"));
        assert!(workspace.chat_skills.rows.is_none(), "org-a's list is gone");
    });
}

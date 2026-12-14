//! The team presence follows the events that change its scope and activity, not drawing. The Workspace here is never
//! drawn: its window's root is an empty view.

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

fn account() -> Option<Account> {
    Account::from_json(&json!({
        "tenant": {"id": "org-a", "slug": "org-a", "kind": "organization"},
        "user": {"id": "reader", "email": "reader@example.test"},
    }))
}

/// A signed-in Workspace, never drawn, with its subscriptions; `with_account` puts the account in before they start.
fn fixture(cx: &mut TestAppContext, with_account: bool) -> Entity<Workspace> {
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
            if with_account {
                workspace.org_scope.put_account(account(), cx);
            }
            workspace
        }));
        Empty
    });
    cx.run_until_parked();
    entity.unwrap()
}

/// The account arriving starts the presence poll, with no frame drawn.
#[gpui_kit::test]
fn the_account_arriving_starts_the_poll_without_a_frame(cx: &mut TestAppContext) {
    let workspace = fixture(cx, false);
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.org_scope.team_presence.poll.is_none(), "no account yet");
    });
    workspace.update(cx, |workspace, cx| workspace.org_scope.put_account(account(), cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        let team = &workspace.org_scope.team_presence;
        assert_eq!(team.scope, workspace.team_scope(cx), "the scope follows the account");
        assert!(team.scope.is_some());
        assert!(team.poll.is_some(), "the poll started");
        assert!(team.sharing_focus.is_some(), "the head's focus was made");
    });
}

/// Opening the Assistant's chat says "chatting" to the team, with no frame drawn.
#[gpui_kit::test]
fn opening_chat_changes_the_activity_without_a_frame(cx: &mut TestAppContext) {
    let workspace = fixture(cx, true);
    workspace.update(cx, |workspace, cx| workspace.set_view(View::NewCode, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.org_scope.team_presence.activity, "idle",
            "New session is not chatting"
        );
    });
    workspace.update(cx, |workspace, cx| workspace.set_view(View::Chat, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.org_scope.team_presence.activity, "chatting",
            "set_view synced"
        );
    });
}

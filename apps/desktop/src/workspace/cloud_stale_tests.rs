//! A cloud sign-in saved in Settings › Cloud reaches the new session's card without a restart. The card draws the
//! step from the account the person last read, the Settings page publishes the account it just saved, and the card
//! drops the step. Removals show the step again, through the same announcement. Drawn against a scripted Backend.
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use futures::channel::mpsc;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use test_backend::BackendFixture;

use crate::cloud::CloudAccount;
use crate::code::CodeProject;
use crate::pages::CloudAccountSaved;
use crate::workspace::cloud_view::set_cloud_for_test;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, Workspace};

/// The cloud setup with only the sign-ins given. Cloud machines are available.
fn account(claude: bool, github: bool) -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: true,
            reason: None,
        },
        claude: ClaudeAccount {
            connected: claude,
            hint: None,
            saved_at: None,
        },
        claude_accounts: Vec::new(),
        github: GithubAccount {
            connected: github,
            user: None,
            saved_at: None,
            via: github.then(|| "connector".into()),
        },
    }
}

fn folder() -> CodeProject {
    CodeProject {
        id: "f-web".into(),
        name: "web".into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: vec!["https://github.com/acme/web".into()],
        sessions: Vec::new(),
        machine: None,
        added_at: 1,
        empty_workspace: false,
    }
}

/// New session on Cloud, signed in, as if this build ran the cloud machines, with the account the person read last:
/// `read`.
fn new_session(read: CloudAccount, cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    set_cloud_for_test(true);
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(backend, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.projects = vec![folder()];
        workspace
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("f-web".into(), window, cx)
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.cloud_ui.on = true;
        workspace.cloud_ui.account = Some(Ok(read));
        cx.notify();
    });
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

/// The Settings page's path: the account the cloud machines answered after a save, announced to the app.
fn saved(account: CloudAccount, cx: &mut VisualTestContext) {
    cx.update(|_, cx| CloudAccountSaved::publish(account, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn github_saved_in_settings_leaves_the_cards_steps_without_a_restart(cx: &mut TestAppContext) {
    let (_workspace, cx) = new_session(account(true, false), cx);
    assert!(
        drawn(cx, "cloud-setup-steps-GitHub"),
        "the card names the step the person still has to do"
    );
    assert!(!drawn(cx, "composer-input"), "the card stands in for the composer");

    saved(account(true, true), cx);

    assert!(
        !drawn(cx, "cloud-setup-steps-GitHub"),
        "the step the person finished leaves the card"
    );
    assert!(!drawn(cx, "cloud-setup-steps-Claude"), "Claude was already done");
    assert!(drawn(cx, "composer-input"), "the composer starts the session now");
}

/// A removal is the same path in reverse: the step comes back on the card.
#[gpui_kit::test]
fn a_removed_sign_in_puts_its_step_back_on_the_card(cx: &mut TestAppContext) {
    let (_workspace, cx) = new_session(account(true, true), cx);
    assert!(drawn(cx, "composer-input"), "nothing is missing yet");

    saved(account(true, false), cx);

    assert!(drawn(cx, "cloud-setup-steps-GitHub"), "the removed step shows again");
    assert!(
        !drawn(cx, "composer-input"),
        "the card stands in for the composer again"
    );
}

/// The announcement carries the account, so the card never waits on a second read of the cloud machines.
#[gpui_kit::test]
fn the_saved_account_is_the_one_the_card_shows(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, false), cx);
    saved(account(true, true), cx);
    let shown = cx.update(|_, cx| workspace.read(cx).cloud_ui.account.clone());
    assert_eq!(
        shown,
        Some(Ok(account(true, true))),
        "the card reads the account the page saved"
    );
    // A different GitHub login is a different account, and it shows too.
    let other = CloudAccount {
        github: GithubAccount {
            connected: true,
            user: Some("octocat".into()),
            saved_at: Some(1),
            via: Some("local".into()),
        },
        ..account(true, true)
    };
    saved(other.clone(), cx);
    let shown = cx.update(|_, cx| workspace.read(cx).cloud_ui.account.clone());
    assert_eq!(shown, Some(Ok(other)));
}

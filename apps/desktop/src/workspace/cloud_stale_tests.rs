//! A cloud sign-in saved in Settings › Cloud reaches the new session's card without a restart. The card draws the
//! step from the account the person last read, the Settings page publishes the account it just saved, and the card
//! drops the step. Removals show the step again, through the same announcement. Drawn against a scripted Backend.
#[path = "github_connect_tests.rs"]
mod github_connect;
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use futures::channel::mpsc;
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount, RepositoryList};
use test_backend::BackendFixture;

use crate::cloud::CloudAccount;
use crate::code::CodeProject;
use crate::pages::CloudRevision;
use crate::workspace::cloud_view::set_cloud_for_test;
use crate::workspace::gateway_chat::tests::account as identity;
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
    session_with_backend(read, BackendFixture::new(), cx)
}

fn session_with_backend(
    read: CloudAccount,
    backend: std::sync::Arc<BackendFixture>,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    set_cloud_for_test(true);
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(backend, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = Task::ready(());
        // The OAuth clock also advances the unrelated inbox timers. This backend serves no inbox.
        workspace._inbox_polls = [Task::ready(()), Task::ready(())];
        workspace.auth = Auth::SignedIn;
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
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
fn saved(workspace: &Entity<Workspace>, account: CloudAccount, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        let owner = workspace.page_ctx(cx).unwrap().identity.unwrap();
        CloudRevision::next().publish(owner, account, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn github_saved_in_settings_leaves_the_cards_steps_without_a_restart(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, false), cx);
    assert!(
        drawn(cx, "cloud-setup-steps-GitHub"),
        "the card names the step the person still has to do"
    );
    assert!(!drawn(cx, "composer-input"), "the card stands in for the composer");

    saved(&workspace, account(true, true), cx);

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
    let (workspace, cx) = new_session(account(true, true), cx);
    assert!(drawn(cx, "composer-input"), "nothing is missing yet");

    saved(&workspace, account(true, false), cx);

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
    saved(&workspace, account(true, true), cx);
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
    saved(&workspace, other.clone(), cx);
    let shown = cx.update(|_, cx| workspace.read(cx).cloud_ui.account.clone());
    assert_eq!(shown, Some(Ok(other)));
}

#[gpui_kit::test]
fn a_same_org_switch_forgets_the_cloud_setup_and_new_project(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, true), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.account_view_fixture = true;
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
        workspace.open_new_project(window, cx);
        let setup = workspace.begin_setup_read(cx).unwrap();
        let repos = workspace.begin_repo_read(cx).unwrap();
        workspace.handle(crate::gateway::Event::Account(identity("acme", "ada")), window, cx);
        assert!(workspace.cloud_ui.account.is_some());
        assert!(workspace.groups.new_project.is_some());
        workspace.handle(crate::gateway::Event::Account(identity("acme", "bob")), window, cx);
        workspace.finish_setup_read(setup, Ok(account(true, true)), window, cx);
        workspace.finish_repo_read(repos, Err("Ada's error".into()), cx);
        assert!(workspace.cloud_ui.repos.is_none());
        assert!(workspace.cloud_ui.account.is_none(), "setup belonged to Ada");
        assert!(workspace.groups.new_project.is_none(), "the dialog belonged to Ada");
    });
}

#[gpui_kit::test]
fn a_queued_settings_answer_and_start_do_not_follow_a_different_person(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, false), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.account_view_fixture = true;
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
        crate::setup::state::on_done(crate::cloud::setup_line::KEY, cx, |_, _| panic!("Ada's start resumed"));
        workspace.cloud_account_read(Ok(account(true, true)), window, cx);
        let owner = workspace.cloud_identity(cx).unwrap();
        CloudRevision::next().publish(owner, account(true, true), cx);
        workspace.handle(crate::gateway::Event::Account(identity("acme", "bob")), window, cx);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(
            workspace.cloud_ui.account.is_none(),
            "Ada's Settings answer reached Bob"
        );
    });
    saved(&workspace, account(true, false), cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.cloud_ui.account, Some(Ok(account(true, false))))
    });
}

#[gpui_kit::test]
fn settings_only_updates_windows_for_the_same_person(cx: &mut TestAppContext) {
    let (ada, _) = new_session(account(true, false), cx);
    let (another_ada, _) = new_session(account(true, false), cx);
    let (bob, cx) = new_session(account(true, false), cx);
    bob.update_in(cx, |workspace, _, cx| {
        workspace.org_scope.put_account(Some(identity("acme", "bob")), cx);
    });
    saved(&ada, account(true, true), cx);
    for window in [ada, another_ada] {
        assert_eq!(
            window.read_with(cx, |w, _| w.cloud_ui.account.clone()),
            Some(Ok(account(true, true)))
        );
    }
    assert_eq!(
        bob.read_with(cx, |w, _| w.cloud_ui.account.clone()),
        Some(Ok(account(true, false))),
        "Ada's save reached Bob's window"
    );
}

#[gpui_kit::test]
fn a_save_without_an_owner_cannot_replace_the_windows_github_account(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, false), cx);
    // This fixture has no cloud service to read. Never substitute the sender's snapshot.
    cx.update(|_, cx| {
        crate::pages::CloudAccountSaved::publish(account(true, true), cx);
        assert!(cx.try_global::<crate::pages::CloudSetupChanged>().is_some());
        assert!(cx.try_global::<crate::pages::CloudAccountSaved>().is_none());
    });
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.cloud_ui.account.clone()),
        Some(Ok(account(true, false)))
    );
}

#[gpui_kit::test]
fn sign_out_forgets_the_cloud_setup_and_new_project(cx: &mut TestAppContext) {
    let (workspace, cx) = new_session(account(true, true), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
        workspace.open_new_project(window, cx);
        assert!(workspace.groups.new_project.is_some());
        let setup = workspace.begin_setup_read(cx).unwrap();
        let repos = workspace.begin_repo_read(cx).unwrap();
        workspace.clear_session(cx);
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
        workspace.finish_setup_read(setup, Ok(account(true, true)), window, cx);
        workspace.finish_repo_read(repos, Err("previous session".into()), cx);
        assert!(workspace.cloud_ui.repos.is_none());
        assert!(workspace.cloud_ui.account.is_none(), "setup survived sign-out");
        assert!(workspace.groups.new_project.is_none());
    });
}

#[gpui_kit::test]
fn a_short_partial_list_does_not_deny_access_in_new_project(cx: &mut TestAppContext) {
    use crate::models::project_create::Access;
    let (workspace, cx) = new_session(account(true, true), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let repo = crate::cloud::CloudRepo {
            name: "Ada/Web".into(),
            url: "https://github.com/Ada/Web".into(),
            private: true,
            pushed_at: None,
        };
        workspace.cloud_ui.repos = Some(Ok(RepositoryList {
            repos: vec![repo],
            complete: false,
        }
        .into()));
        workspace.open_new_project(window, cx);
        let (dialog, _) = workspace.groups.new_project.as_ref().expect("dialog");
        assert_eq!(dialog.read(cx).repo_access("ada/web"), Access::Readable);
        assert_eq!(dialog.read(cx).repo_access("ada/other"), Access::Unknown);
    });
}

#[gpui_kit::test]
fn only_the_newest_answers_update_setup_and_both_repository_views(cx: &mut TestAppContext) {
    use crate::models::project_create::Access;
    let (workspace, cx) = new_session(account(true, false), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.org_scope.put_account(Some(identity("acme", "ada")), cx);
        let initial = workspace.begin_setup_read(cx).unwrap();
        let retry = workspace.begin_setup_read(cx).unwrap();
        workspace.finish_setup_read(retry, Ok(account(true, true)), window, cx);
        workspace.finish_setup_read(initial, Ok(account(true, false)), window, cx);
        assert_eq!(workspace.cloud_ui.account, Some(Ok(account(true, true))));
        workspace.open_new_project(window, cx);
        let old = workspace.begin_repo_read(cx).unwrap();
        workspace.open_new_project(window, cx);
        let current = workspace.begin_repo_read(cx).unwrap();
        workspace.finish_repo_read(
            current,
            Ok(RepositoryList {
                repos: vec![],
                complete: true,
            }),
            cx,
        );
        workspace.finish_repo_read(old, Err("old failure".into()), cx);
        let (dialog, _) = workspace.groups.new_project.as_ref().unwrap();
        assert_eq!(dialog.read(cx).repo_access("ada/other"), Access::Unreadable);
        assert!(matches!(&workspace.cloud_ui.repos, Some(Ok(list)) if list.complete));
        let failed = workspace.begin_repo_read(cx).unwrap();
        workspace.finish_repo_read(failed, Err("unavailable".into()), cx);
        let (dialog, _) = workspace.groups.new_project.as_ref().unwrap();
        assert_eq!(dialog.read(cx).repo_access("ada/other"), Access::Unknown);
    });
}

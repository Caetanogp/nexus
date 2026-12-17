//! "Runs on" says when cloud machines are unavailable before Cloud is picked: the Cloud row greyed and inert, with
//! the line Settings › Cloud shows, and a click on it picks nothing and opens no repository menu. Drawn against a
//! scripted Backend, as New session is.
#[path = "team_sessions/test_backend.rs"]
mod test_backend;

use futures::channel::mpsc;
use gpui_kit::{Entity, Modifiers, SharedString, Task, TestAppContext, VisualTestContext};
use nexus_cloud::desktop::{ClaudeAccount, CloudAvailability, GithubAccount};
use test_backend::BackendFixture;

use super::LaunchMenu;
use crate::cloud::CloudAccount;
use crate::code::CodeProject;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::overlay::{Overlay, OverlaySlot as _};
use crate::workspace::{Auth, Workspace};

fn cloud_account(reason: Option<&str>) -> CloudAccount {
    CloudAccount {
        availability: CloudAvailability {
            available: reason.is_none(),
            reason: reason.map(str::to_string),
        },
        claude: ClaudeAccount {
            connected: false,
            hint: None,
            saved_at: None,
        },
        claude_accounts: Vec::new(),
        github: GithubAccount {
            connected: false,
            user: None,
            saved_at: None,
            via: None,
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

/// New session in a folder on this computer, signed in, with the cloud account read as `cloud`, and "Runs on" open.
fn runs_on(
    cloud: Option<Result<CloudAccount, SharedString>>,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let backend = BackendFixture::new();
    let (_, events) = mpsc::unbounded();
    let (_, arrivals) = mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(backend, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = Task::ready(());
        workspace._subscriptions.clear();
        workspace.auth = Auth::SignedIn;
        workspace.projects = vec![folder()];
        workspace
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in("f-web".into(), window, cx)
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.cloud_ui.account = cloud;
        workspace.open_overlay(Overlay::LaunchMenu(LaunchMenu::Machine));
        cx.notify();
    });
    (workspace, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn unavailable_cloud_is_greyed_with_its_reason_and_picks_nothing(cx: &mut TestAppContext) {
    // A fixed agent catalog: New session reads none from the code thread.
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (workspace, cx) = runs_on(Some(Ok(cloud_account(Some("not_enabled")))), cx);
    assert!(drawn(cx, "launch-machine-cloud-off"), "the greyed Cloud row");
    assert!(drawn(cx, "launch-machine-cloud-reason"), "its reason under it");
    assert!(!drawn(cx, "launch-machine-cloud"), "no Cloud row to pick");
    let reason = workspace.read_with(cx, |workspace, _| {
        super::cloud_closed(workspace.cloud_ui.account.as_ref())
    });
    assert_eq!(
        reason,
        Some("Cloud machines aren't turned on for this organization yet."),
        "the line Settings › Cloud shows"
    );
    // A click on the greyed row picks nothing and opens no repository menu.
    let row = cx.debug_bounds("launch-machine-cloud-off").expect("drawn");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.cloud_ui.on, "Cloud is not picked");
        assert_ne!(
            workspace.overlay.launch_menu(),
            Some(LaunchMenu::Project),
            "no repository menu"
        );
    });
}

#[gpui_kit::test]
fn available_or_unread_cloud_stays_a_choice(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    for cloud in [
        None,
        Some(Ok(cloud_account(None))),
        // A failed read is no answer: picking Cloud shows the setup card with Try again.
        Some(Err(SharedString::from("Nexus didn't answer."))),
    ] {
        let label = format!("{cloud:?}");
        let (_workspace, cx) = runs_on(cloud, cx);
        assert!(drawn(cx, "launch-machine-cloud"), "{label}: Cloud is a choice");
        assert!(!drawn(cx, "launch-machine-cloud-off"), "{label}");
        assert!(!drawn(cx, "launch-machine-cloud-reason"), "{label}");
    }
}

#[test]
fn each_unavailable_reason_has_the_settings_line() {
    for (reason, line) in [
        (
            Some("not_allowed"),
            crate::cloud::words::unavailable_line(Some("not_allowed")),
        ),
        (Some("signed_out"), "Sign in to Nexus to use a cloud machine."),
        (
            Some("unconfigured"),
            "Cloud machines aren't available on this Nexus yet.",
        ),
    ] {
        assert_eq!(
            super::cloud_closed(Some(&Ok(cloud_account(reason)))),
            Some(line),
            "{reason:?}"
        );
    }
    assert_eq!(super::cloud_closed(Some(&Ok(cloud_account(None)))), None);
    assert_eq!(super::cloud_closed(None), None);
}

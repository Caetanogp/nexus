//! The tray's rows in an app window (`dispatch.rs`): where each one lands, and a window that is still signing in.
use super::dispatch::TrayPlace;
use super::gateway_chat::tests::{Probe, account, fixture};
use super::{SettingsSection, View, Workspace};
use crate::gateway::Event;
use crate::model::SessionSummary;
use crate::pages::PageId;
use crate::tray::Command;
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};

const COMPUTER: SettingsSection = SettingsSection::Page(PageId::DesktopApp);

fn tray(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, command: Command) {
    workspace.update_in(cx, |workspace, window, cx| workspace.on_tray(command, window, cx));
    cx.run_until_parked();
}

/// Whether the window shows Settings › This computer.
fn on_computer(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| matches!(workspace.view, View::Settings(COMPUTER)))
}

fn on_chat(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| matches!(workspace.view, View::Chat))
}

/// Whether the window shows New session, the one screen a new session starts on.
fn on_new_session(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| matches!(workspace.view, View::NewCode))
}

/// A runner for the window to hold, so the account read below does not start the app's own (`org_scope_tests.rs`).
fn hold_test_runner(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> std::path::PathBuf {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let data = std::env::temp_dir().join(format!("ngs-tray-{}", &id[..8]));
    std::fs::create_dir_all(&data).expect("a temporary folder");
    let (runner, _events) = crate::code_run::test_runner(data.clone(), "http://127.0.0.1:9|org-a");
    workspace.update(cx, |workspace, _| workspace.runner = Some(std::rc::Rc::new(runner)));
    data
}

#[gpui_kit::test]
fn settings_and_check_for_updates_open_the_windows_settings_not_the_panel(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    tray(&workspace, cx, Command::Settings);
    assert!(on_computer(&workspace, cx));
    tray(&workspace, cx, Command::NewChat);
    assert!(on_new_session(&workspace, cx));
    tray(&workspace, cx, Command::CheckForUpdates);
    assert!(on_computer(&workspace, cx));
}

/// The app's window registry takes `workspace`'s window, as `windows::open_app_window` does.
fn register(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, probe: &Probe) -> gpui_kit::AnyWindowHandle {
    let handle = workspace.update_in(cx, |_, window, _| window.window_handle());
    cx.cx.update(|cx| {
        crate::windows::retention_fixtures::register(
            std::sync::Arc::new(probe.clone()),
            handle,
            workspace.clone(),
            false,
            cx,
        )
    });
    handle
}

/// The first window closed and another is still open: Check for Updates… goes to that one and opens no other.
#[gpui_kit::test]
fn check_for_updates_uses_the_open_window_after_the_first_one_closes(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (first, cx) = fixture(cx, &probe);
    register(&first, cx, &probe);
    let (other, cx) = fixture(cx, &probe);
    let other_window = register(&other, cx, &probe);
    first.update_in(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
    let shown = cx
        .cx
        .update(|cx| crate::windows::show(cx).map(|(window, _)| window.window_id()));
    assert_eq!(shown, Some(other_window.window_id()));
    cx.cx.update(|cx| {
        crate::windows::with_workspace(cx, |workspace, window, cx| {
            workspace.on_tray(Command::CheckForUpdates, window, cx)
        })
    });
    cx.run_until_parked();
    assert!(on_computer(&other, cx));
    assert_eq!(
        cx.cx.update(|cx| crate::windows::app_workspaces(cx).len()),
        1,
        "no new window"
    );
}

#[gpui_kit::test]
fn new_chat_opens_new_session(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    tray(&workspace, cx, Command::Settings);
    tray(&workspace, cx, Command::NewChat);
    assert!(
        on_new_session(&workspace, cx),
        "one New session screen, with or without a project"
    );
}

/// A window opened for the row has no account yet: the row waits for it, and goes in place of the window's landing.
#[gpui_kit::test]
fn a_window_still_signing_in_does_the_row_once_its_account_arrives(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    // The row opens Settings › This computer. Its Subsessions and Worktrees pages ask the held runner about the
    // projects, and the runner answers from its own `nexus-code` threads, as in the app.
    cx.executor().allow_parking();
    let (workspace, cx) = fixture(cx, &probe);
    let _data = hold_test_runner(&workspace, cx);
    workspace.update(cx, |workspace, cx| workspace.org_scope.put_account(None, cx));
    tray(&workspace, cx, Command::Settings);
    assert!(on_chat(&workspace, cx), "nothing to show without the account");
    assert!(workspace.read_with(cx, |workspace, _| workspace.tray_pending.is_some()));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.handle(Event::Account(account("org-a", "person-a")), window, cx)
    });
    cx.run_until_parked();
    assert!(on_computer(&workspace, cx));
    assert!(workspace.read_with(cx, |workspace, _| workspace.tray_pending.is_none()));
}

/// The panel is Ask Nexus: its first account keeps it on the new chat, never on New session's Code screen.
#[gpui_kit::test]
fn the_panel_stays_on_its_new_chat_when_the_account_arrives(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (panel, cx) = fixture(cx, &probe);
    let _data = hold_test_runner(&panel, cx);
    panel.update(cx, |workspace, cx| {
        workspace.panel = true;
        workspace.org_scope.put_account(None, cx);
    });
    panel.update_in(cx, |workspace, window, cx| {
        workspace.handle(Event::Account(account("org-a", "person-a")), window, cx)
    });
    cx.run_until_parked();
    assert!(on_chat(&panel, cx), "the panel lands on Ask Nexus");
}

#[test]
fn the_window_rows_have_a_place_and_the_app_rows_do_not() {
    assert_eq!(TrayPlace::of(Command::NewChat), Some(TrayPlace::NewChat));
    assert_eq!(TrayPlace::of(Command::Settings), Some(TrayPlace::Settings));
    assert_eq!(TrayPlace::of(Command::CheckForUpdates), Some(TrayPlace::Updates));
    assert_eq!(TrayPlace::of(Command::RestartToUpdate), Some(TrayPlace::Updates));
    let chat = TrayPlace::of(Command::Session {
        id: "s1".into(),
        title: "Chat".into(),
    });
    assert!(matches!(chat, Some(TrayPlace::Session(session)) if session.id == "s1"));
    for app in [
        Command::Feedback,
        Command::Open,
        Command::NewWindow,
        Command::Panel,
        Command::TogglePanel,
        Command::Quit,
    ] {
        assert_eq!(TrayPlace::of(app.clone()), None, "{app:?}");
    }
}

#[test]
fn a_chat_waits_for_the_sign_in_and_the_others_for_the_account() {
    let chat = TrayPlace::Session(SessionSummary {
        id: "s1".into(),
        title: "Chat".into(),
        day: None,
        at_ms: None,
    });
    assert!(!chat.ready(false, false));
    assert!(chat.ready(true, false));
    for place in [TrayPlace::NewChat, TrayPlace::Settings, TrayPlace::Updates] {
        assert!(!place.ready(false, false), "{place:?}");
        assert!(!place.ready(true, false), "{place:?}");
        assert!(place.ready(true, true), "{place:?}");
    }
}

#[gpui_kit::test]
fn tray_feedback_explains_why_an_account_is_needed_in_local_and_signed_out(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    for auth in [super::Auth::SignedOut { error: None }, super::Auth::Local] {
        workspace.update(cx, |workspace, _| workspace.auth = auth);
        tray(&workspace, cx, Command::Feedback);
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(
                workspace.notices.read(cx).current().unwrap().text,
                "Sign in to send feedback."
            );
            use super::overlay::OverlaySlot as _;
            assert!(workspace.overlay.feedback().is_none());
        });
    }
}

#[gpui_kit::test]
fn account_menu_feedback_opens_the_feedback_dialog(cx: &mut TestAppContext) {
    use super::overlay::OverlaySlot as _;

    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update(cx, |workspace, cx| {
        workspace.sidebar.open = true;
        cx.set_reduce_motion(true);
        cx.notify();
    });
    cx.run_until_parked();

    let person = cx.debug_bounds("person").expect("the sidebar account row is visible");
    cx.simulate_click(person.center(), Modifiers::none());
    let feedback = cx.debug_bounds("menu-feedback").expect("the account menu has feedback");
    cx.simulate_click(feedback.center(), Modifiers::none());

    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.overlay.feedback().is_some());
        assert!(!workspace.overlay.person_menu());
    });
}

/// Who pays is read once for every window: the panel takes it too, so its model panel never stays on "Checking who
/// pays…".
#[gpui_kit::test]
fn the_panel_hears_who_pays(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (window, cx) = fixture(cx, &probe);
    register(&window, cx, &probe);
    let (panel, cx) = fixture(cx, &probe);
    panel.update(cx, |workspace, _| workspace.panel = true);
    let handle = panel.update_in(cx, |_, window, _| window.window_handle());
    cx.cx.update(|cx| {
        crate::windows::retention_fixtures::register(
            std::sync::Arc::new(probe.clone()),
            handle,
            panel.clone(),
            true,
            cx,
        )
    });
    let access = crate::code_run::CodeEvent::Access {
        credential: Some("fixture-identity-a".into()),
        access: crate::code_run::AgentAccess::default(),
    };
    cx.cx.update(|cx| crate::windows::dispatch(vec![access], cx));
    cx.run_until_parked();
    for (name, workspace) in [("the app window", &window), ("the panel", &panel)] {
        let heard = workspace.read_with(cx, |workspace, _| workspace.code_form.access.is_some());
        assert!(heard, "{name} knows who pays");
    }
}

/// The panel draws no art behind its screen: its menus are solid, not glass over an art that is not there.
#[gpui_kit::test]
fn the_panels_menus_are_solid_with_an_art_picked(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update(cx, |workspace, _| {
        workspace.backdrop.pick = super::backdrop::Pick::Daily;
        workspace.view = View::NewCode;
    });
    assert!(
        workspace.read_with(cx, |workspace, cx| workspace.frosted(cx)),
        "the app window frosts"
    );
    workspace.update(cx, |workspace, _| workspace.panel = true);
    assert!(
        !workspace.read_with(cx, |workspace, cx| workspace.frosted(cx)),
        "the panel does not"
    );
}

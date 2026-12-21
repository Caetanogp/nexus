//! An agent's window commands (`dispatch.rs`, `windows/agent.rs`): which window takes one, what `window.read` tells,
//! and what each change answers.

use nexus_workbench::app_actions::WindowCommand;
use serde_json::json;

use super::gateway_chat::tests::{Probe, fixture};
use super::{SettingsSection, View, Workspace};
use crate::pages::PageId;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};

/// The app's window registry takes `workspace`'s window, as `windows::open_app_window` does.
fn register(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, probe: &Probe) -> AnyWindowHandle {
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

fn show_session(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, id: &str) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(id.into(), window, cx));
    });
}

fn target(cx: &mut VisualTestContext, thread: &str) -> Option<gpui_kit::WindowId> {
    cx.cx
        .update(|cx| crate::windows::agent_target(thread, cx).map(|(window, _)| window.window_id()))
}

/// The window that shows the calling session takes its command, else the window focused last; with none open, none
/// takes it and none opens.
#[gpui_kit::test]
fn a_command_goes_to_the_window_showing_the_caller_else_the_front(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (first, cx) = fixture(cx, &probe);
    assert_eq!(target(cx, "s1"), None, "no app window yet");
    let first_window = register(&first, cx, &probe);
    let (second, cx) = fixture(cx, &probe);
    let second_window = register(&second, cx, &probe);
    show_session(&first, cx, "s1");
    assert_eq!(target(cx, "s1"), Some(first_window.window_id()));
    assert_eq!(
        target(cx, "s2"),
        Some(second_window.window_id()),
        "the front, opened last"
    );
    assert_eq!(cx.cx.update(|cx| crate::windows::app_workspaces(cx).len()), 2);
}

#[gpui_kit::test]
fn window_read_tells_the_open_session_the_side_pane_and_the_sidebar(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    show_session(&workspace, cx, "s1");
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.shows_session("s1"));
        assert!(!workspace.shows_session("s2"));
        let shown = workspace.sidebar.open;
        let read = workspace
            .on_window_command(&WindowCommand::Read, window, cx)
            .expect("read");
        assert_eq!(read["view"], json!({"kind": "session", "id": "s1"}));
        assert_eq!(read["sidebar"], shown);
        assert_eq!(read["side_pane"], workspace.workbench_visible());
    });
}

/// An agent reads each server's connection, and nothing that names the host. A blank label makes the name the ssh
/// destination, a failed try's error names it, and a connected host has its own name.
#[gpui_kit::test]
fn window_read_gives_each_server_without_its_address(cx: &mut TestAppContext) {
    use nexus_remote::machine::Status;
    use nexus_workbench::api::HostInfo;
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let mut settings = nexus_desktop_core::settings::Settings::default();
    let blank = settings.add_ssh_machine("", "me@build-box").expect("an ssh host");
    let gpu = settings.add_ssh_machine("GPU", "me@gpu-box").expect("an ssh host");
    let view = |setting: &nexus_desktop_core::settings::MachineSetting, status, busy| crate::machines::ServerView {
        id: setting.id.clone(),
        name: setting.name.clone(),
        ssh: setting.ssh.clone(),
        status,
        busy,
    };
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.servers = vec![
            view(
                &blank,
                Status::Unreachable {
                    error: "Could not connect to me@build-box: timed out".into(),
                    retry_in_secs: 5,
                },
                1,
            ),
            view(
                &gpu,
                Status::Connected {
                    host: HostInfo {
                        version: "1.0.0".into(),
                        protocol: 1,
                        machine: "gpu-box".into(),
                        org: None,
                        features: Vec::new(),
                    },
                    update: None,
                },
                0,
            ),
        ];
        let read = workspace
            .on_window_command(&WindowCommand::Read, window, cx)
            .expect("read");
        assert_eq!(
            read["servers"],
            json!([
                {"id": blank.id, "state": "unreachable", "retryInSecs": 5, "busy": 1},
                {"id": gpu.id, "state": "connected", "retryInSecs": null, "busy": 0},
            ])
        );
        let text = read.to_string();
        assert!(!text.contains("build-box") && !text.contains("gpu-box"), "{read}");
    });
}

fn project(id: &str, machine: Option<&str>) -> crate::code::CodeProject {
    crate::code::CodeProject {
        id: id.into(),
        name: id.into(),
        branch: None,
        pinned: false,
        remotes: vec!["git@github.com:acme/app.git".into()],
        sessions: Vec::new(),
        machine: machine.map(str::to_string),
        added_at: 0,
        empty_workspace: false,
    }
}

/// An agent folds a store project; the sidebar folds the repository's group by its lead, as a click on the group's
/// head does, and the answer names the ids whose fold changed (the undo unfolds those).
#[gpui_kit::test]
fn a_fold_goes_to_the_projects_group_and_answers_what_changed(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.projects = vec![project("here", None), project("there", Some("server"))];
        let fold = |folded: bool| WindowCommand::FoldProjects {
            project_ids: vec!["there".into()],
            folded,
        };
        let answer = workspace.on_window_command(&fold(true), window, cx).expect("folded");
        assert_eq!(answer, json!({"changed": ["there"], "folded": true}));
        assert!(
            workspace.sidebar.state(cx).folded_projects.contains("here"),
            "the lead folds"
        );
        let again = workspace.on_window_command(&fold(true), window, cx).expect("folded");
        assert_eq!(again, json!({"changed": [], "folded": true}), "already folded");
        let undone = workspace.on_window_command(&fold(false), window, cx).expect("unfolded");
        assert_eq!(undone["changed"], json!(["there"]));
        assert!(workspace.sidebar.state(cx).folded_projects.is_empty());
    });
}

/// Opening a session or Settings goes through the palette's own targets; an unknown Settings page names the pages.
#[gpui_kit::test]
fn open_session_and_settings_move_the_view_and_the_side_pane_says_what_changed(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        let opened = workspace
            .on_window_command(
                &WindowCommand::OpenSession {
                    session_id: "s2".into(),
                },
                window,
                cx,
            )
            .expect("opened");
        assert_eq!(opened["view"], json!({"kind": "session", "id": "s2"}));
        assert_eq!(opened["changed"], true);
        assert!(workspace.shows_session("s2"));

        let settings = workspace
            .on_window_command(
                &WindowCommand::OpenSettings {
                    section: "computer".into(),
                },
                window,
                cx,
            )
            .expect("opened");
        assert_eq!(settings["view"]["kind"], "settings");
        let unknown = workspace
            .on_window_command(
                &WindowCommand::OpenSettings {
                    section: "nowhere".into(),
                },
                window,
                cx,
            )
            .expect_err("refused");
        assert_eq!(unknown.code, nexus_workbench::linked::OrchCode::BadInput);
        assert!(unknown.message.contains("computer"), "{}", unknown.message);

        let shown = workspace.workbench_visible();
        let same = workspace
            .on_window_command(&WindowCommand::SidePane { open: Some(shown) }, window, cx)
            .expect("as it was");
        assert_eq!(same, json!({"open": shown, "changed": false}));
    });
}

/// An agent reads and sets the theme with the Settings page's own getter and setter: the window's theme changes and
/// is saved, and the answer says what it was, for the undo. A key off the list does not exist; a value managed policy
/// holds is refused.
#[gpui_kit::test]
fn an_agent_reads_and_sets_a_setting_as_its_settings_control_does(cx: &mut TestAppContext) {
    use nexus_desktop_core::policy::{Value as Pref, key};
    use nexus_workbench::linked::OrchCode;
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.theme = super::ThemeChoice::System;
        let read = workspace
            .on_window_command(
                &WindowCommand::ReadSettings {
                    keys: vec!["theme".into()],
                },
                window,
                cx,
            )
            .expect("read");
        assert_eq!(read["settings"][0]["key"], "theme");
        assert_eq!(read["settings"][0]["value"], "system");
        assert_eq!(read["settings"][0]["values"], json!(["system", "light", "dark"]));

        let set = |value: &str| WindowCommand::SetSetting {
            key: "theme".into(),
            value: json!(value),
        };
        let changed = workspace.on_window_command(&set("dark"), window, cx).expect("set");
        assert_eq!(
            changed,
            json!({"key": "theme", "value": "dark", "was": "system", "changed": true})
        );
        assert_eq!(workspace.theme, super::ThemeChoice::Dark);
        assert_eq!(super::settings_view::saved_theme(), super::ThemeChoice::Dark, "kept");
        let same = workspace.on_window_command(&set("dark"), window, cx).expect("set");
        assert_eq!(same["changed"], false);

        let unknown = workspace
            .on_window_command(
                &WindowCommand::SetSetting {
                    key: "hooks".into(),
                    value: json!([]),
                },
                window,
                cx,
            )
            .expect_err("refused");
        assert_eq!(unknown.code, OrchCode::BadInput);
        let wrong = workspace
            .on_window_command(&set("blue"), window, cx)
            .expect_err("refused");
        assert_eq!(wrong.code, OrchCode::BadInput);

        let forced = crate::managed::tests::policy_of(&[(key::LAUNCH_AT_LOGIN, Pref::Bool(true))], None);
        let locked = super::agent_settings::set(workspace, "open-at-login", &json!(false), &forced, window, cx)
            .expect_err("refused");
        assert_eq!(locked.code, OrchCode::PolicyLocked);
        let read = super::agent_settings::read(workspace, &["open-at-login".into()], &forced, cx).expect("read");
        assert_eq!(read["settings"][0]["locked"], true);
    });
}

/// The other keys each go through their Settings control's setter: this build's own file (transparency with its
/// Fine-tune values, text size, agent logos) and the shared `settings.json`, which changes only while this build owns
/// the store, and tells the open pages.
#[gpui_kit::test]
fn each_key_sets_through_its_own_store(cx: &mut TestAppContext) {
    use nexus_workbench::linked::OrchCode;
    let _settings = crate::paths::IsolatedAppSettings::new();
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    // Transparency redraws every window in the app's registry.
    register(&workspace, cx, &probe);
    let set = |key: &str, value: serde_json::Value| WindowCommand::SetSetting { key: key.into(), value };
    workspace.update_in(cx, |workspace, window, cx| {
        let policy = crate::managed::tests::policy_of(&[], None);
        let mut run = |command: &WindowCommand| match command {
            WindowCommand::SetSetting { key, value } => {
                super::agent_settings::set(workspace, key, value, &policy, window, cx)
            }
            _ => unreachable!(),
        };
        let custom = json!({"see_through": 85.0, "blur": 25.0});
        let tuned = run(&set("transparency", custom.clone())).expect("set");
        assert_eq!(tuned["value"], custom);
        assert_eq!(crate::frost::chosen(), crate::frost::Frost::new(85, 25));
        let back = run(&set("transparency", tuned["was"].clone())).expect("undone");
        assert_eq!(back["value"], tuned["was"], "the undo's value sets it back");

        let zoomed = run(&set("text-size", json!(1.2))).expect("set");
        assert_eq!(zoomed["value"], json!(1.2));
        run(&set("text-size", zoomed["was"].clone())).expect("undone");

        let logos = run(&set("agent-logos", json!(false))).expect("set");
        assert_eq!(logos["changed"], true);
        assert!(!crate::paths::agent_logos());
        run(&set("agent-logos", json!(true))).expect("undone");

        let pin = run(&set("pin-prompt", json!(true))).expect("set");
        assert_eq!(pin["was"], false, "off until turned on");
        assert!(crate::paths::pin_prompt());
        run(&set("pin-prompt", json!(false))).expect("undone");
        assert!(!crate::paths::pin_prompt());

        let team = run(&set("show-team", json!(true))).expect("set");
        assert_eq!(team["was"], false, "the Team section is hidden until turned on");
        assert!(crate::paths::sidebar_team());
        run(&set("show-team", json!(false))).expect("undone");
        assert!(!crate::paths::sidebar_team());

        // The Nexus app owns the shared file: nothing changes, and the answer says why.
        let refused = run(&set("follow-edits", json!(false))).expect_err("refused");
        assert_eq!(refused.code, OrchCode::Failed);
        assert!(
            refused.message.contains(crate::desktop_settings::READ_ONLY),
            "{}",
            refused.message
        );
    });

    let here = crate::owner::Owner::Unknown.tried(Ok(()), std::time::Instant::now());
    let published = cx.cx.update(|cx| crate::desktop_settings::Changed::revision(cx));
    workspace.update_in(cx, |workspace, window, cx| {
        let policy = crate::managed::tests::policy_of(&[], None);
        let changed =
            super::agent_settings::set(workspace, "archive-merged", &json!(true), &policy, window, cx).expect("set");
        assert_eq!(changed["was"], false);
        assert_eq!(changed["value"], true);
        assert_eq!(crate::desktop_settings::load().archive_merged, Some(true), "saved");
        let quiet =
            super::agent_settings::set(workspace, "notifications", &json!(false), &policy, window, cx).expect("set");
        assert_eq!(quiet["changed"], true);
        assert_eq!(crate::desktop_settings::load().session_notifications, Some(false));
    });
    assert!(
        cx.cx.update(|cx| crate::desktop_settings::Changed::revision(cx)) > published,
        "open pages hear of it"
    );
    here.tried(Err(crate::owner::Refused::Busy), std::time::Instant::now());
}

#[test]
fn a_settings_view_reads_as_its_address_and_a_page_as_its_path() {
    let computer = super::dispatch::view_state(&View::Settings(SettingsSection::Page(PageId::DesktopApp)));
    assert_eq!(computer["kind"], "settings");
    assert!(
        computer["section"]
            .as_str()
            .is_some_and(|address| address.starts_with("computer")),
        "{computer}"
    );
    assert_eq!(
        super::dispatch::view_state(&View::Page(PageId::Usage)),
        json!({"kind": "page", "page": "usage"})
    );
}

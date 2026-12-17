//! The sidebar's folds outlive a quit: a sidebar made after the person folded projects and sections, and opened a
//! group, starts as they left it.

use crate::code::Aside;
use crate::paths::IsolatedAppSettings;
use crate::workspace::{Auth, Workspace};
use gpui_kit::{Entity, Task, TestAppContext, VisualTestContext};
use nexus_desktop_sidebar::folds::Folds;

fn window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            crate::workspace::machine_source::MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace
    });
    workspace.update(cx, |workspace, cx| {
        workspace.auth = Auth::SignedIn;
        cx.notify();
    });
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
fn a_new_sidebar_starts_with_the_folds_the_last_one_left(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    cx.update(gpui_kit::init);
    {
        let (workspace, cx) = window(cx);
        let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.view.clone());
        sidebar.update(cx, |sidebar, cx| {
            sidebar.fold_project("p", true, cx);
            sidebar.fold_project("q", true, cx);
            sidebar.fold_project("q", false, cx);
            sidebar.fold_section("s", true, cx);
            sidebar.toggle_board_group(cx);
            sidebar.folded_plain_projects.insert("plain".into());
            sidebar.project_show_all.insert("r".into());
            sidebar.section_show_all.insert("t".into());
            sidebar.open_aside.insert(Aside::Settled);
            sidebar.archived_open = true;
            sidebar.save_folds();
        });
        workspace.update(cx, |workspace, cx| workspace.toggle_sidebar(cx));
        cx.run_until_parked();
    }

    let (workspace, cx) = window(cx);
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.sidebar.open, "the sidebar stays shut as it was left");
        let sidebar = workspace.sidebar.state(cx);
        assert!(sidebar.folded_projects.contains("p"));
        assert!(!sidebar.folded_projects.contains("q"), "unfolded again before the quit");
        assert!(sidebar.folded_sections.contains("s"));
        assert!(sidebar.board_folded, "Board occupies a single row on the next launch");
        assert!(sidebar.folded_plain_projects.contains("plain"));
        assert!(sidebar.project_show_all.contains("r"));
        assert!(sidebar.section_show_all.contains("t"));
        assert!(sidebar.open_aside.contains(&Aside::Settled));
        assert!(!sidebar.open_aside.contains(&Aside::Snoozed));
        assert!(sidebar.archived_open);
        let archived = sidebar.archived_fold_motion;
        assert!(archived.visible() && !archived.moving(), "drawn open, not opening");
    });
}

#[gpui_kit::test]
fn a_deleted_project_loses_its_kept_fold(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    cx.update(gpui_kit::init);
    {
        let (workspace, cx) = window(cx);
        let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.view.clone());
        sidebar.update(cx, |sidebar, cx| {
            sidebar.fold_project("gone", true, cx);
            sidebar.fold_project("kept", true, cx);
            sidebar.project_show_all.insert("gone".into());
            sidebar.forget_projects(&["gone".to_string()], cx);
            assert!(!sidebar.project_fold_motion.contains_key("gone"));
        });
    }
    let folds = Folds::load();
    assert!(!folds.projects.contains("gone"), "no kept fold names a deleted project");
    assert!(!folds.project_show_all.contains("gone"));
    assert!(folds.projects.contains("kept"), "the other projects keep their folds");
}

#[gpui_kit::test]
fn a_project_sprung_open_is_kept_open(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    cx.update(gpui_kit::init);
    let (workspace, cx) = window(cx);
    let sidebar = workspace.read_with(cx, |workspace, _| workspace.sidebar.view.clone());
    sidebar.update(cx, |sidebar, cx| {
        // A drag that springs a folded project open unfolds it as a click does, and the next start sees it open.
        sidebar.fold_project("p", true, cx);
        sidebar.set_project_fold("p", false, cx);
    });
    assert!(!Folds::load().projects.contains("p"));
}

#[gpui_kit::test]
fn with_nothing_kept_the_sidebar_starts_open_and_unfolded(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    cx.update(gpui_kit::init);
    let (workspace, cx) = window(cx);
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.sidebar.open);
        let sidebar = workspace.sidebar.state(cx);
        assert!(sidebar.folded_projects.is_empty() && sidebar.folded_sections.is_empty());
        assert!(!sidebar.board_folded);
        assert!(!sidebar.archived_open);
    });
}

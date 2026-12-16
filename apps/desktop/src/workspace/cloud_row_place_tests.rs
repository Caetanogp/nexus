//! A cloud session keeps its id and its place in the sidebar whether or not its machine was read, drawn by the real
//! workspace: it opens by its own id, so its history is found while the machine sleeps, and reading the machine moves
//! no row.
use core::prelude::v1::test;

use gpui_kit::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use crate::cloud::CloudState;
use crate::code::CodeProject;
use crate::code::cloud_children::tests;
use crate::machines::CloudView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{Auth, View, Workspace};

const REPO: &str = "https://github.com/acme/web";

/// Sleeping machine `cm_1`, not read, with Gateway's session `cs_1`, `thread` there, on `repo`.
fn asleep(thread: Option<&str>, repo: Option<&str>) -> CloudView {
    let mut machine = tests::machine("cm_1", "cs_1", CloudState::Sleeping);
    machine.read = false;
    machine.info.title = Some("Fix login redirect".into());
    machine.info.thread_id = thread.map(str::to_string);
    machine.info.repo = repo.map(str::to_string);
    machine
}

/// What machine `cm_1` lists once it is read: session `t_1`, on `repo` or in the empty workspace.
fn read(repo: Option<&str>) -> CodeProject {
    let mut session = tests::session("t_1", "p_1", None);
    session.machine = Some("cm_1".into());
    CodeProject {
        id: "p_1".into(),
        name: "web".into(),
        branch: None,
        pinned: false,
        remotes: repo.map(str::to_string).into_iter().collect(),
        sessions: vec![session],
        machine: Some("cm_1".into()),
        added_at: 0,
        empty_workspace: repo.is_none(),
    }
}

fn fixture(cx: &mut TestAppContext, machine: CloudView) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.cloud_machines = vec![machine];
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// Where the session's one row is, under whichever id it has.
fn the_row(cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let rows: Vec<_> = ["code-cs_1-title", "code-t_1-title"]
        .into_iter()
        .filter_map(|selector| cx.debug_bounds(selector))
        .collect();
    assert_eq!(rows.len(), 1, "one row for the session");
    rows[0].center()
}

fn open_id(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => Some(view.id.clone()),
        _ => None,
    })
}

/// The row's height on screen before its machine is read, and after.
fn before_and_after(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, repo: Option<&str>) -> (Pixels, Pixels) {
    let before = the_row(cx).y;
    workspace.update(cx, |workspace, cx| {
        workspace.cloud_machines[0].read = true;
        workspace.projects = vec![read(repo)];
        cx.notify();
    });
    (before, the_row(cx).y)
}

/// Gateway keeps the history under the session's own id, and answers an empty page for `cs_1`.
#[gpui_kit::test]
fn a_sleeping_session_opens_by_its_own_id(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx, asleep(Some("t_1"), None));
    let row = the_row(cx);
    cx.simulate_click(row, Modifiers::none());
    assert_eq!(open_id(&workspace, cx).as_deref(), Some("t_1"));
    // A place kept from before its own id was known opens the same session.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.start_new_session(window, cx);
        workspace.open_code("cs_1", window, cx);
    });
    assert_eq!(open_id(&workspace, cx).as_deref(), Some("t_1"));
}

#[gpui_kit::test]
fn a_session_with_no_repository_stays_in_general_once_read(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx, asleep(Some("t_1"), None));
    let (before, after) = before_and_after(&workspace, cx, None);
    assert_eq!(before, after);
}

#[gpui_kit::test]
fn a_session_moved_to_a_section_stays_there_while_unread(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx, asleep(Some("t_1"), Some(REPO)));
    let in_project = the_row(cx).y;
    workspace.update(cx, |workspace, cx| {
        let section = workspace.groups.groups.add_section("Later", 1);
        workspace.groups.groups.file_in_section("t_1", Some(&section));
        cx.notify();
    });
    // Its row does not lift before its machine is read, in a section as in a project.
    let row = the_row(cx);
    cx.simulate_mouse_down(row, MouseButton::Left, Modifiers::none());
    for down in [12., 24.] {
        cx.simulate_mouse_move(row + point(px(0.), px(down)), MouseButton::Left, Modifiers::none());
    }
    workspace.read_with(cx, |workspace, cx| {
        assert!(
            workspace.sidebar.state(cx).session_drag.drag(cx).is_none(),
            "it does not lift"
        );
    });
    cx.simulate_mouse_up(row, MouseButton::Left, Modifiers::none());
    let (before, after) = before_and_after(&workspace, cx, Some(REPO));
    assert_ne!(before, in_project, "it left its project");
    assert_eq!(before, after);
}

/// A session started on another device: its own id comes after it was opened, and what was typed stays.
#[gpui_kit::test]
fn an_open_session_takes_its_own_id_once_known(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx, asleep(None, None));
    let row = the_row(cx);
    cx.simulate_click(row, Modifiers::none());
    assert_eq!(open_id(&workspace, cx).as_deref(), Some("cs_1"));
    let learn = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace
                .composer
                .text
                .update(cx, |state, cx| state.set_value("and the tests", window, cx));
            workspace.cloud_machines = vec![asleep(Some("t_1"), None)];
            workspace.refresh_code_overview(cx);
        });
        cx.run_until_parked();
    };
    // A message on its way goes by the first id until its machine takes it.
    workspace.update(cx, |workspace, _| workspace.sending_to_cloud("cs_1"));
    learn(&workspace, cx);
    assert_eq!(open_id(&workspace, cx).as_deref(), Some("cs_1"));
    workspace.update(cx, |workspace, _| workspace.cloud_ui.sent("cs_1"));
    learn(&workspace, cx);
    assert_eq!(open_id(&workspace, cx).as_deref(), Some("t_1"));
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "and the tests");
        assert!(
            !workspace
                .journal
                .places
                .contains(&crate::workspace::Place::Code("cs_1".into())),
            "Back does not stop at the same session"
        );
    });
}

//! A cloud session keeps its id and its place in the sidebar whether or not its machine was read, drawn by the real
//! workspace: it opens by its own id, so its history is found while the machine sleeps, and reading the machine moves
//! no row.
use core::prelude::v1::test;

use gpui_kit::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px};

#[path = "team_sessions/test_backend.rs"]
mod test_backend;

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
    let (gateway, _) = crate::gateway::Gateway::start();
    fixture_with_gateway(cx, std::sync::Arc::new(gateway), vec![machine])
}

fn fixture_with_gateway(
    cx: &mut TestAppContext,
    gateway: std::sync::Arc<dyn crate::backend::Backend>,
    machines: Vec<CloudView>,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(move |window, cx| {
        let mut workspace =
            Workspace::with_machine_source(gateway, events, arrivals, false, MachineSource::isolated(), window, cx);
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        workspace.set_cloud_machines(machines);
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
        workspace.edit_cloud_machines(|machines| machines[0].read = true);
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
            workspace.set_cloud_machines(vec![asleep(Some("t_1"), None)]);
            workspace.refresh_code_overview(cx);
        });
        cx.run_until_parked();
    };
    // No message goes by Gateway's id (`code_view.rs` holds it), so the view takes the session's own id at once.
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

#[gpui_kit::test]
fn sleeping_sessions_can_be_reordered_inside_a_gateway_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let first = asleep(None, Some(REPO));
    let mut second = tests::machine("cm_2", "cs_2", CloudState::Sleeping);
    second.info.title = Some("Add a test".into());
    second.info.repo = Some(REPO.into());
    second.read = false;
    let backend = test_backend::BackendFixture::new();
    let (workspace, cx) = fixture_with_gateway(cx, backend.clone(), vec![first, second]);
    let mut account = crate::gateway::Account::from_json(&serde_json::json!({
        "tenant": {"id": "session-reorder", "slug": "session-reorder", "name": "Session reorder", "kind": "organization"},
        "user": {"id": "p1", "email": "reader@example.test"}
    }))
    .unwrap();
    account.person_id = Some("p1".into());
    workspace.update(cx, |workspace, cx| {
        workspace.projects_account_read(&account, cx);
        workspace.org_scope.put_account(Some(account), cx);
    });
    backend
        .take(nexus_client::projects::LIST)
        .answer
        .send(Ok(serde_json::json!({"data": [
            {"id": "web", "name": "Web", "repos": [{"fullName": "acme/web"}]}
        ]})))
        .unwrap();
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let drag_below = |cx: &mut VisualTestContext, source, target| {
        let from = cx.debug_bounds(source).unwrap().center();
        let target = cx.debug_bounds(target).unwrap();
        assert!(from.y < target.top());
        let to = point(from.x, target.bottom() - px(4.));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(from + point(px(0.), px(12.)), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    drag_below(cx, "code-cs_1-title", "code-cs_2-title");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.groups.groups.session_order("gw:web"), ["cs_2", "cs_1"]);
        assert!(workspace.groups.groups.project_order().is_empty());
    });

    workspace.update(cx, |workspace, cx| {
        workspace.edit_cloud_machines(|machines| {
            let first = machines.iter_mut().find(|machine| machine.id == "cm_1").unwrap();
            first.info.thread_id = Some("t_1".into());
        });
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    drag_below(cx, "code-cs_2-title", "code-t_1-title");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.groups.groups.session_order("gw:web"), ["t_1", "cs_2"]);
    });
    assert!(cx.debug_bounds("code-t_1-title").unwrap().top() < cx.debug_bounds("code-cs_2-title").unwrap().top());
}

//! Headless: while the Workbench is closed, the overview's Overview row keeps its live count inside the row,
//! with the row's padding to its right. At the names' width the count ran into the row's edge, against its hover fill.
//! It also leaves its corner to a Code session's find bar.
use super::*;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, VisualTestContext};

const ID: &str = "overview-count";

fn closed_workbench_with_a_live_subagent(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = crate::workspace::Auth::SignedIn;
        let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(ID);
        let mut state = AgentsTool::new(ID.into(), SessionAgent::Claude, cx);
        let events = vec![StoredEvent {
            thread_id: ID.into(),
            seq: 1,
            at: 1,
            event: WbEvent::Tool {
                id: "child".into(),
                name: "Agent".into(),
                input: json!({"description": "Inspect layout"}),
                parent: None,
            },
        }];
        state.crew = Some(crew_fold::fold_crew(&events, SessionAgent::Claude));
        state.events = Arc::new(events);
        state.next = Instant::now() + Duration::from_secs(3600);
        workspace.side.agents = Some(state);
        workspace.side.open = false;
        workspace
    });
    cx.simulate_resize(gpui_kit::size(px(1920.), px(1080.)));
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx)
}

#[gpui_kit::test]
fn the_overview_keeps_its_count_inside_the_row(cx: &mut TestAppContext) {
    let (_workspace, cx) = closed_workbench_with_a_live_subagent(cx);
    let row = cx
        .debug_bounds("workbench-overview-agents")
        .expect("the overview draws the Overview row");
    let count = cx
        .debug_bounds("side-tab-agents-count")
        .expect("the row shows its count");
    let gap = f32::from(row.right()) - f32::from(count.right());
    assert!(
        row.contains(&count.origin) && gap >= 10. - 0.5,
        "the count keeps the row's 10 px padding to its right: row {row:?}, count {count:?}"
    );
}

/// A Code session's find bar takes the overview's corner: while it is open, the overview is gone, so its rows do not
/// draw over the bar.
#[gpui_kit::test]
fn the_overview_leaves_the_corner_to_a_code_sessions_find_bar(cx: &mut TestAppContext) {
    let (workspace, cx) = closed_workbench_with_a_live_subagent(cx);
    assert!(
        cx.debug_bounds("workbench-overview-agents").is_some(),
        "the overview shows"
    );

    workspace.update(cx, |workspace, cx| {
        let View::Code(view) = &mut workspace.view else {
            panic!("a Code session")
        };
        view.find.open = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("workbench-overview-agents").is_none(),
        "the overview is drawn under the find bar"
    );
}

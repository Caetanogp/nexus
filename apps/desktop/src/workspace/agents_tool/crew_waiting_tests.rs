//! Headless: the sub-agent line under the transcript keeps open or closed per session, starts closed, opens from its
//! head, and resets when the line goes away.
use super::*;
use crate::workspace::machine_source::MachineSource;
use core::prelude::v1::test;
use gpui_kit::{TestAppContext, VisualTestContext};

const ID: &str = "crew-line";

/// A session whose lead's turn ended while one sub-agent works: the line shows.
fn waiting_on_a_subagent(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
                input: json!({"description": "Handlers and tests"}),
                parent: None,
            },
        }];
        state.crew = Some(crew_fold::fold_crew(&events, SessionAgent::Claude));
        state.events = Arc::new(events);
        state.next = Instant::now() + Duration::from_secs(3600);
        workspace.side.agents = Some(state);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    (workspace, cx)
}

fn open(workspace: &Workspace, id: &str) -> Option<bool> {
    workspace.code_state.crew_lines.get(id).map(|line| line.state.open)
}

#[gpui_kit::test]
fn the_line_starts_closed_and_opens_from_its_head(cx: &mut TestAppContext) {
    let (workspace, cx) = waiting_on_a_subagent(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(crew_waiting::keeps_line(workspace.crew().unwrap()));
        workspace.sync_crew_line(cx);
        assert_eq!(open(workspace, ID), Some(false), "a new line is closed");
        // The head's click and its Enter or Space.
        workspace.crew_line_toggle(ID, window, cx);
        assert_eq!(open(workspace, ID), Some(true));
        assert!(
            workspace.crew_line_key(ID, "escape", window, cx),
            "Esc closes the group"
        );
        assert_eq!(open(workspace, ID), Some(false));
        assert!(workspace.crew_line_key(ID, "space", window, cx));
        assert_eq!(open(workspace, ID), Some(true));
    });
}

#[gpui_kit::test]
fn each_session_keeps_its_own_open_state(cx: &mut TestAppContext) {
    let (workspace, cx) = waiting_on_a_subagent(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.sync_crew_line(cx);
        let other = CrewLine::new("Waiting on 2 sub-agents".into(), cx);
        workspace.code_state.crew_lines.insert("other".into(), other);
        workspace.crew_line_toggle(ID, window, cx);
        assert_eq!(open(workspace, ID), Some(true));
        assert_eq!(
            open(workspace, "other"),
            Some(false),
            "opening one session's line leaves another's"
        );
        // A later crew read keeps it open while the line stays.
        workspace.sync_crew_line(cx);
        assert_eq!(open(workspace, ID), Some(true));
        workspace.crew_line_toggle("other", window, cx);
        workspace.crew_line_toggle(ID, window, cx);
        assert_eq!(open(workspace, ID), Some(false));
        assert_eq!(open(workspace, "other"), Some(true));
    });
}

#[gpui_kit::test]
fn the_line_resets_when_it_goes_away(cx: &mut TestAppContext) {
    let (workspace, cx) = waiting_on_a_subagent(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.sync_crew_line(cx);
        workspace.crew_line_toggle(ID, window, cx);
        assert_eq!(open(workspace, ID), Some(true));
        // The sub-agent ends: the line goes, and its state with it.
        let crew = workspace.side.agents.as_mut().unwrap().crew.as_mut().unwrap();
        crew.nodes[1].status = AgentStatus::Done;
        workspace.sync_crew_line(cx);
        assert_eq!(open(workspace, ID), None);
    });
}

#[gpui_kit::test]
fn the_head_words_change_with_the_crew(cx: &mut TestAppContext) {
    let (workspace, cx) = waiting_on_a_subagent(cx);
    workspace.update(cx, |workspace, cx| {
        workspace.sync_crew_line(cx);
        let line = &workspace.code_state.crew_lines[ID];
        assert_eq!(line.words, "Waiting on 1 sub-agent");
        assert!(line.state.retitled.is_none(), "nothing moves when the line first shows");
        let crew = workspace.side.agents.as_mut().unwrap().crew.as_mut().unwrap();
        let id = crew.nodes[1].id.clone();
        crew.needs.push(id);
        workspace.sync_crew_line(cx);
        let line = &workspace.code_state.crew_lines[ID];
        assert_eq!(line.words, "Waiting on 1 sub-agent, it needs you");
        assert!(line.state.retitled.is_some(), "the new words rise into place");
    });
}

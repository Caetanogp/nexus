//! Headless: Stop on a Code session that runs on a cloud machine, through a deferred fixture transport. The machine
//! answers each stop only when the test says, as a sleeping machine that must wake first does.
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_desktop_core::agent_children::{STOP_CONFIRM, StopMark};
use serde_json::{Value, json};

use super::{NOT_CONFIRMED, STOPPING};
use crate::code::{CodeProject, Status};
use crate::workspace::code_view::CodeView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::Runs;
use crate::workspace::{Auth, View, Workspace};

const ID: &str = "cloud-turn";

type Reply = oneshot::Sender<Result<Value, String>>;

/// The stops the machine was sent, each answered when the test says.
#[derive(Clone, Default)]
struct Machine {
    stops: Arc<Mutex<Vec<(Value, Reply)>>>,
}

impl Machine {
    fn runs(&self) -> Runs {
        let machine = self.clone();
        Runs::deferred(
            "cloud-machine",
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                match name {
                    "wb_interrupt" => machine.stops.lock().unwrap().push((args, send)),
                    _ => drop(send.send(Ok(Value::Null))),
                }
                receive
            }),
        )
    }

    fn sent(&self) -> usize {
        self.stops.lock().unwrap().len()
    }

    fn answer(&self, answer: Result<Value, String>) {
        let (args, reply) = self.stops.lock().unwrap().pop().expect("a stop was sent");
        assert_eq!(args, json!({ "threadId": ID }));
        reply.send(answer).unwrap();
    }
}

/// A signed-in window with one running cloud session open.
fn fixture<'a>(cx: &'a mut TestAppContext, machine: &Machine) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let runs = machine.runs();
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
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = Auth::SignedIn;
        let mut session = crate::workspace::session_keys::tests::session(ID);
        session.status = Status::Running;
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_state.run_fixtures.insert(ID.into(), runs);
        let mut view = CodeView::new(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

fn press(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| workspace.stop_code_turn(ID.into(), cx));
    cx.run_until_parked();
}

fn note(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.composer.state(cx).note.as_deref().map(str::to_string)
    })
}

fn mark(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<StopMark> {
    workspace.read_with(cx, |workspace, _| workspace.code_state.stops.mark(ID))
}

/// The session's list landed with the turn ended.
fn turn_ended(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        for session in workspace.projects.iter_mut().flat_map(|project| &mut project.sessions) {
            session.status = Status::Idle;
        }
        workspace.settle_code_stops(cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_cloud_stop_says_stopping_until_the_turn_ends_and_sends_once(cx: &mut TestAppContext) {
    let machine = Machine::default();
    let (workspace, cx) = fixture(cx, &machine);
    press(&workspace, cx);
    assert_eq!(machine.sent(), 1);
    assert_eq!(note(&workspace, cx).as_deref(), Some(STOPPING));
    press(&workspace, cx);
    assert_eq!(machine.sent(), 1, "a second press while stopping sends nothing");
    machine.answer(Ok(Value::Null));
    cx.run_until_parked();
    assert_eq!(
        note(&workspace, cx).as_deref(),
        Some(STOPPING),
        "the machine took the stop, and the turn has not ended yet"
    );
    turn_ended(&workspace, cx);
    assert_eq!(mark(&workspace, cx), None);
    assert_eq!(note(&workspace, cx), None, "the turn ended: the note goes");
}

#[gpui_kit::test]
fn a_cloud_stop_the_session_never_confirms_says_so_and_stop_works_again(cx: &mut TestAppContext) {
    let machine = Machine::default();
    let (workspace, cx) = fixture(cx, &machine);
    press(&workspace, cx);
    assert_eq!(note(&workspace, cx).as_deref(), Some(STOPPING));
    cx.executor().advance_clock(STOP_CONFIRM);
    cx.run_until_parked();
    assert_eq!(mark(&workspace, cx), Some(StopMark::Unconfirmed));
    assert_eq!(note(&workspace, cx).as_deref(), Some(NOT_CONFIRMED));
    press(&workspace, cx);
    assert_eq!(machine.sent(), 2, "Stop works again");
    assert_eq!(note(&workspace, cx).as_deref(), Some(STOPPING));
}

#[gpui_kit::test]
fn a_refused_cloud_stop_says_why_and_stop_works_again(cx: &mut TestAppContext) {
    let machine = Machine::default();
    let (workspace, cx) = fixture(cx, &machine);
    press(&workspace, cx);
    machine.answer(Err("The machine refused the stop.".into()));
    cx.run_until_parked();
    assert_eq!(mark(&workspace, cx), None);
    let shown = note(&workspace, cx);
    assert!(
        shown
            .as_deref()
            .is_some_and(|note| note != STOPPING && note != NOT_CONFIRMED),
        "the refusal shows: {shown:?}"
    );
    press(&workspace, cx);
    assert_eq!(
        machine.sent(),
        1,
        "the refused stop was answered, and a new one is on its way"
    );
    assert_eq!(note(&workspace, cx).as_deref(), Some(STOPPING));
}

//! Headless: archiving and settling a Code session from the sidebar, through a deferred fixture transport. The row
//! leaves first, the call goes once it has folded, and a failed call brings the row back.
use core::prelude::v1::test;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::row_exit::{self, Frame};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::{Runs, Source};
use crate::workspace::{Auth, Workspace};

const ID: &str = "leaving-row";

type Reply = oneshot::Sender<Result<Value, String>>;

/// The updates asked for, each answered when the test says.
#[derive(Clone, Default)]
struct Rpc {
    updates: Arc<Mutex<Vec<(Value, Reply)>>>,
}

impl Rpc {
    fn runs(&self) -> Runs {
        let rpc = self.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                match name {
                    "wb_thread_update" => rpc.updates.lock().unwrap().push((args, send)),
                    _ => drop(send.send(Err("Not in this fixture".into()))),
                }
                receive
            }),
        )
    }

    fn asked(&self) -> usize {
        self.updates.lock().unwrap().len()
    }

    fn answer(&self, answer: Result<Value, String>) -> Value {
        let (args, reply) = self.updates.lock().unwrap().pop().expect("an update was asked for");
        reply.send(answer).unwrap();
        args
    }
}

fn fixture<'a>(cx: &'a mut TestAppContext, rpc: &Rpc) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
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
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = Auth::SignedIn;
        workspace
    });
    cx.run_until_parked();
    let runs = rpc.runs();
    workspace.update_in(cx, |workspace, _, _| {
        let mut session = crate::workspace::session_keys::tests::session(ID);
        session.project_id = "proj".into();
        session.title = "Fix the build".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_state.run_fixtures.insert(ID.into(), runs);
    });
    (workspace, cx)
}

/// The row's frame once any motion has ended; `None` draws it as usual.
fn row(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Frame> {
    let later = Instant::now() + Duration::from_secs(5);
    workspace.read_with(cx, |workspace, cx| {
        workspace.sidebar.state(cx).row_exits.frame(ID, later, false)
    })
}

fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.notices.read(cx).current().map(|notice| notice.text.clone())
    })
}

#[gpui_kit::test]
fn a_settled_row_leaves_before_its_call_and_comes_back_when_it_fails(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (workspace, cx) = fixture(cx, &rpc);
    workspace.update_in(cx, |workspace, _, cx| workspace.settle_sessions(vec![ID.into()], cx));
    cx.run_until_parked();
    assert!(row(&workspace, cx).is_some_and(|frame| frame.leaving && frame.tint == 0.));
    assert_eq!(rpc.asked(), 0, "the call waits for the row to fold");
    cx.executor().advance_clock(row_exit::leave_length(false));
    cx.run_until_parked();
    let args = rpc.answer(Err("busy".into()));
    assert_eq!((&args["threadId"], &args["settled"]), (&json!(ID), &json!(true)));
    cx.run_until_parked();
    assert_eq!(row(&workspace, cx), None, "the row came back and rests");
}

#[gpui_kit::test]
fn an_archived_row_leaves_before_its_call_and_offers_undo(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (workspace, cx) = fixture(cx, &rpc);
    workspace.update_in(cx, |workspace, _, cx| workspace.archive_with_undo(vec![ID.into()], cx));
    cx.run_until_parked();
    assert!(row(&workspace, cx).is_some_and(|frame| frame.leaving && frame.tint == 0.));
    assert_eq!(rpc.asked(), 0, "the call waits for the row to fold");
    cx.executor().advance_clock(row_exit::leave_length(false));
    cx.run_until_parked();
    let args = rpc.answer(Ok(Value::Null));
    assert_eq!((&args["threadId"], &args["archived"]), (&json!(ID), &json!(true)));
    cx.run_until_parked();
    assert!(notice(&workspace, cx).is_some_and(|text| text.contains("Fix the build")));
    // Undo shows the row at once.
    workspace.update_in(cx, |workspace, _, cx| workspace.restore_sessions(vec![ID.into()], cx));
    assert_eq!(row(&workspace, cx), None);
}

/// The moving marks the sidebar's overlay draws, once the row has left `since` ago.
fn spinners_after_leave(
    workspace: &Entity<Workspace>,
    since: Instant,
    cx: &mut VisualTestContext,
) -> Vec<(gpui_kit::SharedString, crate::code::Status)> {
    workspace.update(cx, |workspace, cx| {
        workspace.sidebar.edit(cx, |sidebar, cx| {
            sidebar.row_exits.start(ID, row_exit::Leave::Delete, since);
            cx.notify();
        });
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| workspace.sidebar.state(cx).marks.shown())
}

/// A running row that leaves takes its spinner with it. The spinner was drawn over the list, so it stayed in full
/// light while the row faded, and after the row folded, until a slow cloud delete answered.
#[gpui_kit::test]
fn a_leaving_rows_spinner_leaves_with_it(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (workspace, cx) = fixture(cx, &rpc);
    workspace.update(cx, |workspace, cx| {
        workspace.projects[0].sessions[0].activity.status = nexus_workbench::event::ThreadStatus::Running;
        cx.notify();
    });
    cx.run_until_parked();
    let spins = |shown: &[(gpui_kit::SharedString, crate::code::Status)]| shown.iter().any(|(id, _)| id == ID);
    let shown = workspace.read_with(cx, |workspace, cx| workspace.sidebar.state(cx).marks.shown());
    assert!(spins(&shown), "a running row spins over the list: {shown:?}");
    let fading = spinners_after_leave(&workspace, Instant::now(), cx);
    assert!(!spins(&fading), "a fading row's spinner fades with it: {fading:?}");
    let folded = Instant::now() - row_exit::leave_length(false) - Duration::from_secs(1);
    let folded = spinners_after_leave(&workspace, folded, cx);
    assert!(!spins(&folded), "a folded row shows no spinner: {folded:?}");
}

//! Headless: the git panel of a Code session that runs on a cloud machine asks the machine's workbench, through a
//! fixture transport, and never this computer's runner, which does not hold the session's folder.
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::{GitCall, TopPanel};
use crate::code::{CodeProject, Status};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::overlay::OverlaySlot;
use crate::workspace::runs::Runs;
use crate::workspace::{Auth, View, Workspace};

const ID: &str = "cloud-git";

/// The machine's folder as `wb_git_state` reports it.
fn state(files: u32) -> Value {
    json!({
        "path": "/home/nexus/api", "branch": "feature", "branches": ["feature", "main"], "repos": null,
        "upstream": null, "base": null,
        "uncommitted": { "files": files, "insertions": files, "deletions": 0 },
    })
}

/// The commands the machine was sent, with their arguments; each answers at once.
#[derive(Clone, Default)]
struct Machine {
    calls: Arc<Mutex<Vec<(&'static str, Value)>>>,
}

impl Machine {
    fn runs(&self) -> Runs {
        let calls = self.calls.clone();
        Runs::deferred(
            "cloud-machine",
            Arc::new(move |name, args| {
                let (send, receive) = oneshot::channel();
                calls.lock().unwrap().push((name, args));
                let answer = match name {
                    "wb_git_state" | "wb_git_fetch" => Ok(state(2)),
                    "wb_commit" => Ok(state(0)),
                    // The session view's own reads; the panel does not need them.
                    _ => Ok(Value::Null),
                };
                let _ = send.send(answer);
                receive
            }),
        )
    }

    /// The git commands sent, in order; the session view's own reads are left out.
    fn sent(&self) -> Vec<&'static str> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| name.starts_with("wb_git") || *name == "wb_commit")
            .collect()
    }

    fn args(&self, name: &str) -> Value {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .rev()
            .find(|(sent, _)| *sent == name)
            .map(|(_, args)| args.clone())
            .unwrap_or_default()
    }
}

/// A signed-in window with one idle cloud session open, and no runner on this computer.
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
        session.status = Status::Idle;
        session.machine = Some("cloud-machine".into());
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
        let mut view = crate::workspace::code_view::new_code_view(ID.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// The panel's folder state and its problem, if any.
fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<u32>, Option<String>) {
    workspace.read_with(cx, |workspace, _| match workspace.overlay.code_top() {
        Some(TopPanel::Git(panel)) => (
            panel
                .git
                .as_ref()
                .and_then(|git| git.uncommitted)
                .map(|stat| stat.files),
            panel.problem.as_ref().map(|problem| problem.to_string()),
        ),
        _ => (None, Some("the panel is closed".into())),
    })
}

#[gpui_kit::test]
fn a_cloud_sessions_git_panel_reads_the_machines_folder(cx: &mut TestAppContext) {
    let machine = Machine::default();
    let (workspace, cx) = fixture(cx, &machine);
    workspace.update(cx, |workspace, cx| workspace.toggle_git_panel(ID, cx));
    cx.run_until_parked();
    assert_eq!(machine.sent(), ["wb_git_state", "wb_git_fetch"]);
    assert_eq!(machine.args("wb_git_state"), json!({ "threadId": ID, "repo": null }));
    assert_eq!(
        shown(&workspace, cx),
        (Some(2), None),
        "the machine's folder shows, with no problem"
    );
}

#[gpui_kit::test]
fn a_cloud_sessions_commit_and_push_runs_on_the_machine(cx: &mut TestAppContext) {
    let machine = Machine::default();
    let (workspace, cx) = fixture(cx, &machine);
    workspace.update(cx, |workspace, cx| workspace.toggle_git_panel(ID, cx));
    cx.run_until_parked();
    let commit = GitCall::Commit {
        message: "Fix the meter".into(),
        push: true,
    };
    workspace.update(cx, |workspace, cx| workspace.git_write(commit, cx));
    cx.run_until_parked();
    assert_eq!(machine.sent().last(), Some(&"wb_commit"));
    assert_eq!(
        machine.args("wb_commit"),
        json!({ "threadId": ID, "repo": null, "message": "Fix the meter", "push": true })
    );
    assert_eq!(
        shown(&workspace, cx),
        (Some(0), None),
        "the panel shows the folder after the commit"
    );
}

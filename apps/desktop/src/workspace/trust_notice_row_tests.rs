//! A project nobody trusted yet: its session notice draws with Trust project and Keep off, a click saves the project's
//! answer as the sidebar menu does, and the card then says what happens. Other notices stay dividers. Headless.

use super::*;
use crate::code::{CodeProject, CodeSession, Transcript};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::runs::{Runs, Source};
use crate::workspace::{Auth, View, Workspace};
use core::prelude::v1::test;
use futures::channel::oneshot;
use nexus_workbench::claude_trust::ClaudeTrust;
use nexus_workbench::event::WbEvent;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const SESSION: &str = "trust-notice";
const PROJECT: &str = "nexus";
const NOTICE: &str = "This project's own Claude settings are off (3 skills, subagents or slash commands). Claude uses \
    only your own settings here. To trust this project, right-click the project in the Nexus sidebar and choose Trust \
    project.";

/// The calls the card makes to the project's runner, each waiting for its answer.
#[derive(Clone, Default)]
struct Rpc(Arc<Mutex<Vec<(&'static str, Value, oneshot::Sender<Result<Value, String>>)>>>);

impl Rpc {
    fn runner(&self) -> Runs {
        let calls = self.0.clone();
        Runs::deferred_source(
            Source::Local {
                data: "fixture-store".into(),
                scope: "fixture-org".into(),
            },
            Arc::new(move |name, args| {
                let (reply, receive) = oneshot::channel();
                calls.lock().unwrap().push((name, args, reply));
                receive
            }),
        )
    }

    /// Answers the one waiting call, which must be `name` with `args`, with the project's answer `trusted`.
    fn answer(&self, name: &str, args: Value, trusted: Option<bool>) {
        let (called, given, reply) = {
            let mut calls = self.0.lock().unwrap();
            assert_eq!(calls.len(), 1, "one call waits");
            calls.remove(0)
        };
        assert_eq!((called, given), (name, args));
        let answer = ClaudeTrust {
            trusted,
            ..Default::default()
        };
        reply.send(Ok(json!(answer))).unwrap();
    }
}

fn session() -> CodeSession {
    let summary = serde_json::from_value(json!({
        "id": SESSION, "projectId": PROJECT, "title": "Fix the composer", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 1, "archived": false
    }))
    .unwrap();
    CodeSession::of(summary)
}

fn fixture<'a>(cx: &'a mut TestAppContext, rpc: &Rpc) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let runner = rpc.runner();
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
        workspace.auth = Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        workspace.projects = vec![CodeProject {
            id: PROJECT.into(),
            name: PROJECT.into(),
            branch: Some("main".into()),
            pinned: false,
            remotes: vec!["https://github.com/nexus-xyz/nexus".into()],
            sessions: vec![session()],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        workspace.code_state.run_fixtures.insert(PROJECT.into(), runner);
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    let events = [
        WbEvent::User {
            text: "Fix the composer".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        },
        WbEvent::Notice { text: NOTICE.into() },
        WbEvent::Notice {
            text: "Compacted the conversation.".into(),
        },
    ];
    let transcript = Transcript::of(
        events
            .into_iter()
            .enumerate()
            .map(|(ix, event)| (ix as i64 + 1, ix as i64 + 1, event))
            .collect(),
    );
    workspace.update(cx, |workspace, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.set(transcript, cx);
        }
        cx.notify();
    });
    draw(cx);
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

fn read() -> Value {
    json!({ "projectId": PROJECT })
}

#[gpui_kit::test]
fn the_notice_trusts_the_project_from_the_session(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (workspace, cx) = fixture(cx, &rpc);
    assert!(
        cx.debug_bounds("trust-notice-1").is_some(),
        "the notice draws as the card"
    );
    assert!(
        cx.debug_bounds("notice-text").is_some(),
        "another notice stays a divider"
    );
    // The card reads the project's answer once: nobody answered yet.
    rpc.answer("wb_project_claude_trust", read(), None);
    draw(cx);
    let trust = cx.debug_bounds("trust-notice-trust-1").expect("Trust project");
    cx.simulate_click(trust.center(), Modifiers::none());
    draw(cx);
    rpc.answer(
        "wb_project_claude_trust_set",
        json!({ "projectId": PROJECT, "trusted": true }),
        Some(true),
    );
    draw(cx);
    assert!(
        cx.debug_bounds("trust-notice-trust-1").is_none(),
        "answered: no buttons"
    );
    workspace.read_with(cx, |workspace, _| {
        let trusted = workspace
            .claude_trust
            .read
            .get(PROJECT)
            .and_then(|answer| answer.trusted);
        assert_eq!(trusted, Some(true));
        assert!(workspace.claude_trust.notice_reads.contains(PROJECT), "read once");
    });
}

#[gpui_kit::test]
fn a_project_trusted_elsewhere_shows_no_buttons(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (_workspace, cx) = fixture(cx, &rpc);
    rpc.answer("wb_project_claude_trust", read(), Some(true));
    draw(cx);
    assert!(cx.debug_bounds("trust-notice-1").is_some());
    assert!(cx.debug_bounds("trust-notice-trust-1").is_none());
}

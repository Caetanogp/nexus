//! Where each subsession's card is, and the results that update it, read from a parent's transcript; and the card
//! drawn in place of the results fold (headless: the fixture of `session_message_tests.rs`).

use core::prelude::v1::test;
use std::sync::Arc;

use gpui_kit::*;
use nexus_workbench::event::{Sender, WbEvent};
use nexus_workbench::linked::results::ResultStatus;
use serde_json::json;

use super::Cards;
use crate::code::{Block, Transcript};
use crate::workspace::code_folds::in_run;
use crate::workspace::code_view::CodeView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::{View, Workspace};

fn start(id: &str, child: &str) -> [WbEvent; 2] {
    [
        WbEvent::Tool {
            id: id.into(),
            name: "mcp__nexus_app__start_session".into(),
            input: json!({"agent": "codex", "prompt": "Write the tax-rule tests"}),
            parent: None,
        },
        WbEvent::ToolResult {
            id: id.into(),
            output: json!({"choice": "new", "session_id": child, "status": "starting"}).to_string(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ]
}

fn frame(child: &str, status: &str, text: &str) -> String {
    format!(
        "<nexus-session-result session=\"{child}\" title=\"Tax-rule tests\" agent=\"codex\" status=\"{status}\" \
         seq=\"7\" branch=\"nexus/tax-a1b2\" base=\"origin/main\" files=\"3\" added=\"212\" removed=\"4\">{text}\
         </nexus-session-result>"
    )
}

fn results(frames: &[String]) -> WbEvent {
    WbEvent::User {
        text: format!(
            "{}\n{}",
            nexus_workbench::linked::results::RESULTS_HEADER,
            frames.join("\n")
        ),
        images: Vec::new(),
        from: Some(Sender::Session {
            thread_id: "t_tax".into(),
            title: "Tax-rule tests".into(),
        }),
        inbox_ids: vec![],
    }
}

fn blocks(events: Vec<WbEvent>) -> Vec<Block> {
    let events = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| (at as i64 + 1, at as i64 + 1, event))
        .collect();
    Transcript::of(events).blocks
}

#[test]
fn a_start_is_its_childs_card_and_the_latest_result_is_kept() {
    let mut events: Vec<WbEvent> = Vec::new();
    events.extend(start("call-1", "t_tax"));
    events.extend(start("call-2", "t_promo"));
    events.push(results(&[frame("t_tax", "failed", "Could not build.")]));
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let blocks = blocks(events);
    let mut cards = Cards::default();
    cards.index_blocks(&blocks);
    assert!(cards.has_card("t_tax"));
    assert!(cards.has_card("t_promo"));
    assert!(!cards.has_card("t_other"));
    let result = cards.results.get("t_tax").expect("its result");
    assert_eq!(result.status, ResultStatus::Completed, "the latest result wins");
    assert_eq!(result.text, "Added 8 tests.");
    assert_eq!(result.branch.as_deref(), Some("nexus/tax-a1b2"));
    // The card is the start's own block, which never folds into a run of work.
    let ix = cards.starts["t_tax"];
    assert!(matches!(&blocks[ix], Block::Tool { name, .. } if name.ends_with("start_session")));
    assert!(!in_run(&blocks[ix]));
}

#[test]
fn every_block_begins_folded_until_the_person_opens_it() {
    let mut events: Vec<WbEvent> = Vec::new();
    events.extend(start("call-1", "t_tax"));
    events.extend(start("call-2", "t_promo"));
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let mut cards = Cards::default();
    cards.index_blocks(&blocks(events));
    assert!(!cards.is_open("t_tax"), "a finished child begins folded");
    assert!(!cards.is_open("t_promo"), "a running child begins folded");
    cards.toggle("t_promo");
    assert!(cards.is_open("t_promo"), "a click opens it");
    assert!(cards.opened_now("t_promo").is_some(), "and its body fades in");
    assert!(!cards.is_open("t_tax"), "the other stays folded");
    cards.toggle("t_promo");
    assert!(!cards.is_open("t_promo"), "a second click folds it");
}

#[test]
fn a_start_that_made_no_session_keeps_its_row() {
    let events = vec![
        WbEvent::Tool {
            id: "call".into(),
            name: "mcp__nexus_app__start_session".into(),
            input: json!({}),
            parent: None,
        },
        WbEvent::ToolResult {
            id: "call".into(),
            output: json!({"choice": "here", "status": "continue_here"}).to_string(),
            images: Vec::new(),
            is_error: false,
            truncated: false,
            parent: None,
        },
    ];
    let blocks = blocks(events);
    let mut cards = Cards::default();
    cards.index_blocks(&blocks);
    assert!(cards.starts.is_empty());
    assert!(blocks.iter().any(in_run), "Do it here stays a step of the run");
}

fn approval(seq: i64, request_id: &str, rules: &[serde_json::Value]) -> nexus_workbench::event::StoredEvent {
    nexus_workbench::event::StoredEvent {
        thread_id: "t_tax".into(),
        seq,
        at: seq,
        event: WbEvent::Approval {
            request_id: request_id.into(),
            tool_use_id: None,
            tool: "Bash".into(),
            input: json!({"command": "cargo test"}),
            description: None,
            suggestions: rules
                .iter()
                .map(|raw| nexus_workbench::event::PermissionSuggestion {
                    kind: "addRules".into(),
                    label: "rule".into(),
                    raw: raw.clone(),
                })
                .collect(),
            parent: None,
        },
    }
}

#[test]
fn a_childs_request_keeps_the_rule_allow_for_this_session_sends() {
    let mut log = super::ChildLog::new(nexus_workbench::event::SessionAgent::Claude);
    let project = json!({"type": "addRules", "destination": "projectSettings"});
    let session = json!({"type": "addRules", "destination": "session"});
    log.push(&[
        approval(1, "req-session", &[project.clone(), session]),
        approval(2, "req-project", &[project]),
    ]);
    assert_eq!(
        log.for_session.get("req-session"),
        Some(&1),
        "the approval card's own pick"
    );
    assert_eq!(
        log.for_session.get("req-project"),
        None,
        "a rule kept past the session never stands in: no Allow for this session"
    );
}

const PARENT: &str = "parent";

/// A parent session open on `events`, with its finished child `t_tax`.
fn open(cx: &mut TestAppContext, events: Vec<WbEvent>) -> &mut VisualTestContext {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, updates) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            updates,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = CodeView::new(PARENT.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(PARENT);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    let events = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| (at as i64 + 1, at as i64 + 1, event))
        .collect();
    let transcript = Transcript::of(events);
    workspace.update(cx, |workspace, cx| {
        let mut parent = crate::workspace::session_keys::tests::session(PARENT);
        parent.project_id = "proj".into();
        let mut child = crate::workspace::session_keys::tests::session("t_tax");
        child.project_id = "proj".into();
        child.parent = Some(PARENT.into());
        child.title = "Tax-rule tests".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![parent, child],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        if let View::Code(view) = &mut workspace.view {
            view.set(transcript, cx);
        }
        cx.notify();
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx
}

#[gpui_kit::test]
fn a_finished_childs_result_shows_on_its_card_not_in_a_fold(cx: &mut TestAppContext) {
    let mut events: Vec<WbEvent> = start("call-1", "t_tax").into();
    events.push(results(&[frame("t_tax", "completed", "Added 8 tests.")]));
    let cx = open(cx, events);
    assert!(
        cx.debug_bounds("subsession-card-t_tax").is_some(),
        "the start's row is the child's card"
    );
    assert!(
        cx.debug_bounds("session-message-3").is_none(),
        "the card shows the result: no results fold"
    );
}

#[gpui_kit::test]
fn a_result_from_a_child_with_no_card_keeps_its_fold(cx: &mut TestAppContext) {
    // `t_tax` is the parent's child, but no start in this transcript made it: nothing else shows its result.
    let cx = open(cx, vec![results(&[frame("t_tax", "completed", "Added 8 tests.")])]);
    assert!(cx.debug_bounds("subsession-card-t_tax").is_none());
    assert!(
        cx.debug_bounds("session-message-1").is_some(),
        "its result shows in the fold"
    );
}

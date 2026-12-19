use core::prelude::v1::test;

use std::sync::{Arc, Mutex};

use gpui_kit::{TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::*;
use crate::code::CodeProject;
use crate::code::cloud_children::tests::session;
use crate::workspace::View;
use crate::workspace::card_input::Repeat;
use crate::workspace::machine_source::MachineSource;

fn with_card(cx: &mut TestAppContext, exercise: impl FnOnce(Entity<Workspace>, &mut VisualTestContext)) -> Vec<Value> {
    with_runner(cx, false, |workspace, cx, _| exercise(workspace, cx))
}

pub(in crate::workspace) fn with_runner(
    cx: &mut TestAppContext,
    hold: bool,
    exercise: impl FnOnce(Entity<Workspace>, &mut VisualTestContext, &dyn Fn() -> Vec<Value>),
) -> Vec<Value> {
    cx.defer_draws_to_platform();
    cx.update(gpui_kit::init);
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let pending = Arc::new(Mutex::new(Vec::new()));
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let data = tempfile::tempdir().unwrap();
    let (runner, _events) = crate::code_run::test_runner(data.path().into(), "|");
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

        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.onboarding.leave();
        workspace.code_state.card_input.repeat = Repeat::UntilRelease;
        workspace.runner = Some(std::rc::Rc::new(runner));
        workspace.side.fixture_session("lead");
        let calls = sent.clone();
        let waiting = pending.clone();
        let runs = super::super::runs::Runs::deferred(
            "test-machine",
            Arc::new(move |command, args| {
                if matches!(
                    command,
                    "wb_app_action_answer" | "wb_session_start_answer" | "wb_interrupt"
                ) {
                    calls.lock().unwrap().push(args);
                }
                let (send, receive) = futures::channel::oneshot::channel();
                if hold && command == "wb_app_action_answer" {
                    waiting.lock().unwrap().push(send);
                } else {
                    let _ = send.send(Ok(json!({"status": "declined"})));
                }
                receive
            }),
        );
        workspace.code_state.run_fixtures.insert("other".into(), runs.clone());
        workspace.code_state.run_fixtures.insert("lead".into(), runs);
        let mut view = crate::workspace::code_view::new_code_view("lead".into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    workspace.update(cx, |workspace, _| {
        workspace.local_mode.code_blocker = None;
        let mut lead = session("lead", "project", None);
        lead.action_requests = vec![ActionRequest {
            id: "r_1".into(),
            action: "session.delete".into(),
            question: "Delete “Old work”?".into(),
            detail: "It goes for good.".into(),
        }];
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![lead.clone(), {
                let mut other = lead;
                other.id = "other".into();
                other
            }],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
    });
    draw(cx);
    assert!(
        cx.debug_bounds("action-approve").is_some(),
        "the workspace draws the card"
    );
    let answers = || sent.lock().unwrap().clone();
    exercise(workspace, cx, &answers);
    answers()
}

pub(in crate::workspace) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    dirty(cx);
    present(cx);
}

fn replace_request(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, _| {
        workspace.projects[0].sessions[0].action_requests[0].id = "r_2".into();
    });
}

#[gpui_kit::test]
fn stale_click_cannot_approve_the_next_request(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        let point = cx.debug_bounds("action-approve").unwrap().center();
        replace_request(&workspace, cx);
        cx.simulate_click(point, Modifiers::none());
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn a_press_cannot_cross_cards(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_mouse_down(point, MouseButton::Left, Modifiers::none());
        replace_request(&workspace, cx);
        draw(cx);
        cx.simulate_mouse_up(point, MouseButton::Left, Modifiers::none());
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn stale_key_cannot_decline_the_next_request(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        replace_request(&workspace, cx);
        cx.simulate_keystrokes("escape");
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn the_same_request_id_in_another_session_cannot_take_the_answer(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.view = View::Code(crate::workspace::code_view::new_code_view("other".into(), window, cx));
        });
        cx.simulate_keystrokes("ctrl-enter");
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn the_card_answers_once_while_sending(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update(cx, |workspace, cx| {
            let View::Code(view) = &workspace.view else {
                panic!("a session view")
            };
            let target = view.action_card.target.clone().unwrap();
            assert_eq!(target.request, "r_1");
            workspace.answer_action_request(&target, false, cx);
            // One answer at a time: a second press waits for the first.
            workspace.answer_action_request(&target, true, cx);
        });
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":false})]
    );
}
#[gpui_kit::test]
fn a_current_click_approves(cx: &mut TestAppContext) {
    let answers = with_card(cx, |_, cx| {
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
    );
}

#[gpui_kit::test]
fn a_current_key_declines(cx: &mut TestAppContext) {
    let answers = with_card(cx, |_, cx| cx.simulate_keystrokes("escape"));
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":false})]
    );
}

#[gpui_kit::test]
fn a_held_key_cannot_answer_the_next_card(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        replace_request(&workspace, cx);
        draw(cx);
        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("escape").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn an_old_completion_cannot_enable_a_reopened_card(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update_in(cx, |workspace, window, cx| {
            let View::Code(view) = &workspace.view else {
                panic!("a session view")
            };
            let old = view.action_card.target.clone().unwrap();
            workspace.answer_action_request(&old, false, cx);
            for id in ["r_2", "r_1"] {
                workspace.projects[0].sessions[0].action_requests[0].id = id.into();
                workspace.prepare_cards();
            }
            let View::Code(view) = &mut workspace.view else {
                panic!("a session view")
            };
            view.action_card.render_target("r_1").unwrap();
            view.action_card.finish(true, window, cx);
            let current = view.action_card.target.clone().unwrap();
            assert!(!view.action_card.send(&old));
            assert!(view.action_card.send(&current));
        });
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            let View::Code(view) = &workspace.view else {
                panic!("a session view")
            };
            assert!(view.action_card.sending());
        });
    });
    assert_eq!(answers.len(), 1);
}

#[gpui_kit::test]
fn a_disabled_card_ignores_clicks_and_shortcuts(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update(cx, |workspace, _| {
            let View::Code(view) = &mut workspace.view else {
                panic!("a session view")
            };
            let card = &mut view.action_card;
            let target = card.target.clone().unwrap();
            assert!(card.send(&target));
        });
        draw(cx);
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        cx.simulate_keystrokes("escape");
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn the_next_card_accepts_a_new_shortcut_after_display(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        replace_request(&workspace, cx);
        draw(cx);
        cx.simulate_keystrokes("ctrl-enter");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_2","approve":true})]
    );
}

fn present(cx: &mut VisualTestContext) {
    let handle = cx.update(|window, _| window.window_handle());
    cx.test_window(handle).simulate_frame_request(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
}

fn dirty(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
}

fn fresh_down(cx: &mut VisualTestContext) {
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("ctrl-enter").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
}

#[path = "action_card_transition_tests.rs"]
mod transitions;

#[path = "start_card_view_tests.rs"]
mod start_card_view;

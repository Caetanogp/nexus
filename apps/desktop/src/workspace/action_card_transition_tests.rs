//! Input across native frames, requests, focus changes and dock replacements.
use super::*;

#[gpui_kit::test]
fn press_before_presentation_cannot_answer_after_release(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        replace_request(&workspace, cx);
        dirty(cx);
        cx.simulate_keystrokes("escape");
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_mouse_down(point, MouseButton::Left, Modifiers::none());
        present(cx);
        cx.simulate_mouse_up(point, MouseButton::Left, Modifiers::none());
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn escape_immediately_after_native_presentation_declines(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        replace_request(&workspace, cx);
        dirty(cx);
        present(cx);
        cx.simulate_keystrokes("escape");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_2","approve":false})]
    );
}

fn start_choice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    use nexus_workbench::{
        event::{PermissionMode, SessionAgent},
        session_choice::StartChoice,
    };
    workspace.update(cx, |workspace, _| {
        workspace.projects[0].sessions[0].start_choices.push(StartChoice {
            id: "c_1".into(),
            title: "Review".into(),
            prompt: "Review".into(),
            agent: SessionAgent::Codex,
            via: None,
            model: None,
            permission_mode: PermissionMode::Default,
            workspace: "/repo".into(),
            can_remember: true,
            cross_project: false,
            review: None,
            location: None,
            cloud: false,
        })
    });
    dirty(cx);
}

/// Windows runs a frame request inside a nested message loop while the app is busy. The card must still arm on the
/// next frame: before, that request dropped the callback that tells a presented frame, and no click or key answered
/// a card again.
#[gpui_kit::test]
fn a_frame_request_while_the_app_is_busy_leaves_the_start_card_answerable(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        let handle = cx.update(|window, _| window.window_handle());
        let platform = cx.test_window(handle);
        cx.update(|window, _| {
            window.refresh();
            platform.simulate_frame_request(RequestFrameOptions {
                require_presentation: true,
                ..Default::default()
            });
        });
        start_choice(&workspace, cx);
        present(cx);
        let point = cx.debug_bounds("start-new").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":false})]
    );
}

#[gpui_kit::test]
fn a_click_before_the_card_shows_says_to_click_again(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        start_choice(&workspace, cx);
        // The key's dispatch draws the card before a frame shows it.
        cx.simulate_keystrokes("escape");
        let point = cx.debug_bounds("start-new").unwrap().center();
        cx.simulate_mouse_down(point, MouseButton::Left, Modifiers::none());
        present(cx);
        cx.simulate_mouse_up(point, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(cx.debug_bounds("card-missed").is_some(), "the card says to click again");
        let again = cx.debug_bounds("start-new").unwrap().center();
        cx.simulate_click(again, Modifiers::none());
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":false})]
    );
}

#[gpui_kit::test]
fn held_approval_cannot_start_a_session(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        start_choice(&workspace, cx);
        present(cx);
        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("ctrl-enter").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn shortcut_that_draws_a_start_choice_cannot_answer_it(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        start_choice(&workspace, cx);
        cx.simulate_keystrokes("ctrl-enter");
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn unmarked_repeat_cannot_answer_a_successor(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        fresh_down(cx);
        replace_request(&workspace, cx);
        draw(cx);
        fresh_down(cx);
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
    );
}

#[gpui_kit::test]
fn second_click_of_a_double_click_cannot_approve_a_successor(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        present(cx);
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        replace_request(&workspace, cx);
        draw(cx);
        cx.simulate_event(MouseDownEvent {
            position: point,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: point,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 2,
        });
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
    );
}

#[gpui_kit::test]
fn unmarked_enter_repeat_does_not_block_fresh_escape_on_start_choice(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        fresh_down(cx);
        start_choice(&workspace, cx);
        present(cx);
        fresh_down(cx);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("ctrl-enter").unwrap(),
        });
        cx.simulate_keystrokes("escape");
    });
    assert_eq!(
        answers,
        vec![
            json!({"threadId":"lead","requestId":"r_1","approve":true}),
            json!({"threadId":"lead","requestId":"c_1","choice":"here","remember":false})
        ]
    );
}

#[gpui_kit::test]
fn pending_action_takes_focus_after_start_choice_leaves(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        start_choice(&workspace, cx);
        present(cx);
        fresh_down(cx);
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].start_choices.clear()
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            let View::Code(view) = &workspace.view else {
                panic!("a session view")
            };
            assert!(view.action_card.focus.contains_focused(window, cx));
        });
        fresh_down(cx);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("ctrl-enter").unwrap(),
        });
        fresh_down(cx);
    });
    assert_eq!(
        answers,
        vec![
            json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":false}),
            json!({"threadId":"lead","requestId":"r_1","approve":true})
        ]
    );
}

#[gpui_kit::test]
fn composer_press_cannot_answer_the_first_card(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        let request = workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.pop().unwrap()
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| workspace.focus_composer(window, cx));
        fresh_down(cx);
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.push(request)
        });
        draw(cx);
        fresh_down(cx);
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn clearing_service_blocker_in_key_dispatch_cannot_answer(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update(cx, |workspace, _| {
            workspace.local_mode.code_blocker = Some(("Waiting", false))
        });
        replace_request(&workspace, cx);
        draw(cx);
        assert!(cx.debug_bounds("action-approve").is_none());
        workspace.update(cx, |workspace, _| workspace.local_mode.code_blocker = None);
        dirty(cx);
        fresh_down(cx);
        assert!(cx.debug_bounds("action-approve").is_some());
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn pending_answer_survives_a_start_choice(cx: &mut TestAppContext) {
    let answers = with_runner(cx, true, |workspace, cx, _| {
        fresh_down(cx);
        start_choice(&workspace, cx);
        present(cx);
        assert!(cx.debug_bounds("action-approve").is_none());
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].start_choices.clear()
        });
        draw(cx);
        let point = cx.debug_bounds("action-approve").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
    );
}

#[gpui_kit::test]
fn escape_held_in_composer_cannot_decline_a_card(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        let request = workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.pop().unwrap()
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| workspace.focus_composer(window, cx));
        cx.simulate_keystrokes("escape");
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.push(request)
        });
        draw(cx);
        cx.simulate_keystrokes("escape");
    });
    assert!(answers.is_empty(), "{answers:?}");
}

#[gpui_kit::test]
fn native_focus_loss_does_not_leave_a_stuck_key(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update(cx, |workspace, _| {
            workspace.code_state.card_input.repeat = Repeat::Native
        });
        fresh_down(cx);
        cx.deactivate_window();
        replace_request(&workspace, cx);
        workspace.update_in(cx, |_, window, _| window.activate_window());
        draw(cx);
        fresh_down(cx);
    });
    assert_eq!(
        answers,
        vec![
            json!({"threadId":"lead","requestId":"r_1","approve":true}),
            json!({"threadId":"lead","requestId":"r_2","approve":true})
        ]
    );
}

#[gpui_kit::test]
fn native_command_enter_recovers_after_missing_key_up(cx: &mut TestAppContext) {
    let answers = with_runner(cx, false, |workspace, cx, sent| {
        workspace.update(cx, |workspace, _| {
            workspace.code_state.card_input.repeat = Repeat::Native
        });
        let command = |cx: &mut VisualTestContext, held| {
            let mut keystroke = Keystroke::parse("enter").unwrap();
            keystroke.modifiers.platform = true;
            cx.simulate_event(KeyDownEvent {
                keystroke,
                is_held: held,
                prefer_character_input: false,
            });
        };
        command(cx, false);
        replace_request(&workspace, cx);
        draw(cx);
        command(cx, true);
        cx.run_until_parked();
        assert_eq!(
            sent(),
            vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
        );
        command(cx, false);
        cx.run_until_parked();
    });
    assert_eq!(
        answers,
        vec![
            json!({"threadId":"lead","requestId":"r_1","approve":true}),
            json!({"threadId":"lead","requestId":"r_2","approve":true})
        ]
    );
}

#[gpui_kit::test]
fn changing_modifiers_does_not_start_a_second_press(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        cx.simulate_keystrokes("enter");
        replace_request(&workspace, cx);
        draw(cx);
        fresh_down(cx);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        cx.simulate_keystrokes("escape");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_2","approve":false})]
    );
}

#[gpui_kit::test]
fn a_returning_card_needs_presentation_and_a_fresh_press(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        workspace.update(cx, |workspace, _| {
            workspace.local_mode.code_blocker = Some(("Waiting", false))
        });
        draw(cx);
        workspace.update(cx, |workspace, _| workspace.local_mode.code_blocker = None);
        dirty(cx);
        fresh_down(cx);
        present(cx);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        cx.simulate_keystrokes("escape");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":false})]
    );
}

fn consumed_composer_binding(cx: &mut TestAppContext, key: &'static str, repeat: &str, blur: bool) {
    let answers = with_runner(cx, false, |workspace, cx, sent| {
        let request = workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.pop().unwrap()
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.composer.text.update(cx, |input, cx| {
                input.set_value("/mod", window, cx);
                input.focus(window, cx);
            })
        });
        draw(cx);
        let consumed = std::rc::Rc::new(std::cell::Cell::new(false));
        let _observer = cx.update(|_, cx| {
            let consumed = consumed.clone();
            cx.observe_keystrokes(move |event, _, _| {
                if event.keystroke.key == key && event.action.is_some() {
                    consumed.set(true);
                }
            })
        });
        cx.simulate_keystrokes(key);
        assert!(consumed.get(), "the slash picker handled the {key} binding");
        if blur {
            cx.deactivate_window();
            cx.update(|window, _| assert!(!window.is_window_active()));
            workspace.update_in(cx, |_, window, _| window.activate_window());
            cx.run_until_parked();
            cx.update(|window, _| assert!(window.is_window_active()));
        }
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests.push(request)
        });
        draw(cx);
        cx.simulate_keystrokes(repeat);
        cx.run_until_parked();
        assert!(sent().is_empty(), "repeat sent {:?}", sent());
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        });
        cx.simulate_keystrokes(repeat);
        cx.run_until_parked();
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":key=="enter"})]
    );
}

#[gpui_kit::test]
fn consumed_composer_binding_escape(cx: &mut TestAppContext) {
    consumed_composer_binding(cx, "escape", "escape", false);
}

#[gpui_kit::test]
fn consumed_composer_binding_enter(cx: &mut TestAppContext) {
    consumed_composer_binding(cx, "enter", "ctrl-enter", false);
}

#[gpui_kit::test]
fn another_windows_enter_does_not_block_a_fresh_answer(cx: &mut TestAppContext) {
    let answers = with_card(cx, |_, cx| {
        let other = cx.cx.add_window(|_, _| Other);
        cx.cx.simulate_keystrokes(other.into(), "enter");
        fresh_down(cx);
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
    );
}

#[gpui_kit::test]
fn held_escape_from_picker_survives_blur(cx: &mut TestAppContext) {
    consumed_composer_binding(cx, "escape", "escape", true);
}

#[gpui_kit::test]
fn held_enter_from_picker_survives_blur(cx: &mut TestAppContext) {
    consumed_composer_binding(cx, "enter", "ctrl-enter", true);
}

struct Other;
impl Render for Other {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui_kit::test]
fn release_in_another_window_keeps_only_that_key_blocked(cx: &mut TestAppContext) {
    let answers = with_runner(cx, false, |workspace, cx, sent| {
        fresh_down(cx);
        cx.deactivate_window();
        let other = cx.cx.add_window(|_, _| Other);
        let mut away = VisualTestContext::from_window(other.into(), &cx.cx);
        away.update(|window, _| window.activate_window());
        away.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        replace_request(&workspace, cx);
        workspace.update_in(cx, |_, window, _| window.activate_window());
        draw(cx);
        // The first press back looks like a repeat. Escape remains available.
        fresh_down(cx);
        cx.run_until_parked();
        assert_eq!(
            sent(),
            vec![json!({"threadId":"lead","requestId":"r_1","approve":true})]
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        workspace.update(cx, |workspace, _| {
            workspace.projects[0].sessions[0].action_requests[0].id = "r_3".into()
        });
        draw(cx);
        fresh_down(cx);
    });
    assert_eq!(
        answers,
        vec![
            json!({"threadId":"lead","requestId":"r_1","approve":true}),
            json!({"threadId":"lead","requestId":"r_2","approve":false}),
            json!({"threadId":"lead","requestId":"r_3","approve":true})
        ]
    );
}

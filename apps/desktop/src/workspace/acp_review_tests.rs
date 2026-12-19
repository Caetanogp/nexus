use super::*;
use crate::workspace::action_card::tests::{draw, with_runner};
use core::prelude::v1::test;
use gpui_kit::component::input::{Input, InputState};

struct Fixture(Entity<InputState>, Entity<ReviewCard>, CardInput);

impl Render for Fixture {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.2.begin_draw(window);
        div().child(Input::new(&self.0)).child(self.1.clone())
    }
}

fn present(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    let handle = cx.update(|window, _| {
        window.refresh();
        window.window_handle()
    });
    cx.test_window(handle).simulate_frame_request(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
}

fn mount(cx: &mut TestAppContext) -> (Entity<Fixture>, &mut VisualTestContext) {
    cx.defer_draws_to_platform();
    cx.update(gpui_kit::init);
    let (fixture, cx) = cx.add_window_view(|window, cx| {
        cx.set_global(crate::pages::Theme(crate::palette::Palette::nexus(false)));
        let input = CardInput::new(window);
        let id = Uuid::new_v4();
        let card = cx.new(|cx| ReviewCard::new(id, CardContent::test_ready(id), input.clone(), cx));
        let field = cx.new(|cx| InputState::new(window, cx));
        field.read(cx).focus_handle(cx).focus(window, cx);
        Fixture(field, card, input)
    });
    present(cx);
    (fixture, cx)
}

#[gpui_kit::test]
fn escape_only_protects_the_origin_of_the_review_card(cx: &mut TestAppContext) {
    with_runner(cx, false, |workspace, cx, sent| {
        workspace.update_in(cx, |workspace, window, cx| {
            for session in &mut workspace.projects[0].sessions {
                session.action_requests.clear();
                session.status = crate::code::Status::Running;
            }
            crate::windows::acp_review::show_test_card(workspace, window, cx);
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            assert!(
                crate::windows::acp_review::card(window.window_handle().window_id(), cx)
                    .unwrap()
                    .0
                    .read(cx)
                    .presented
            );
            let escape = Keystroke::parse("escape").unwrap();
            workspace.on_keystroke(&escape, window, cx);
            assert!(sent().is_empty(), "Esc keeps the proposing turn running");

            let View::Code(view) = &mut workspace.view else {
                unreachable!()
            };
            view.id = "other".into();
            workspace.on_keystroke(&escape, window, cx);
            assert_eq!(sent(), [serde_json::json!({"threadId": "other"})]);
        });
    });
}

#[gpui_kit::test]
fn a_ready_review_keeps_focus_in_the_text_field(cx: &mut TestAppContext) {
    let (fixture, cx) = mount(cx);
    fixture.update_in(cx, |fixture, window, cx| {
        assert!(fixture.1.read(cx).presented);
        assert!(fixture.0.read(cx).focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn the_approve_control_requires_a_fresh_press_after_an_unmarked_repeat(cx: &mut TestAppContext) {
    #[derive(Default)]
    struct Sent(std::cell::Cell<usize>);
    impl Global for Sent {}
    let (fixture, cx) = mount(cx);
    let key = Keystroke::parse("enter").unwrap();
    fixture.update_in(cx, |fixture, window, cx| {
        cx.set_global(Sent::default());
        fixture.2.repeat = super::super::card_input::Repeat::UntilRelease;
        fixture.2.press(&key);
        fixture.1.update(cx, |card, cx| {
            card.submit = |_, _, _, decision, cx| {
                assert!(matches!(decision, Decision::Approve));
                let sent = &cx.global::<Sent>().0;
                sent.set(sent.get() + 1);
                true
            };
            card.keys.gone();
            card.keys.allow.focus(window, cx);
        });
    });
    present(cx);
    let down = KeyDownEvent {
        keystroke: key.clone(),
        is_held: false,
        prefer_character_input: false,
    };
    fixture.update(cx, |fixture, _| fixture.2.press(&key));
    cx.simulate_event(down.clone());
    cx.update(|_, cx| assert_eq!(cx.global::<Sent>().0.get(), 0));

    fixture.update(cx, |fixture, _| {
        fixture.2.release(&KeyUpEvent { keystroke: key.clone() });
        fixture.2.press(&key);
    });
    cx.simulate_event(down);
    cx.update(|_, cx| assert_eq!(cx.global::<Sent>().0.get(), 1));
}

#[test]
fn only_an_available_origin_dock_replaces_the_composer() {
    let open = || Dock {
        session: Some("origin"),
        center_shown: true,
        local_runner: true,
        ..Default::default()
    };
    assert!(use_dock(open(), Some("origin"), true));
    assert!(!use_dock(open(), Some("other"), true));
    assert!(!use_dock(open(), Some("origin"), false));
    for unavailable in [
        Dock {
            center_shown: false,
            ..open()
        },
        Dock {
            local_runner: false,
            ..open()
        },
        Dock {
            agent_view: true,
            ..open()
        },
        Dock {
            agent_switch: true,
            ..open()
        },
        Dock {
            editing: true,
            ..open()
        },
        Dock { ide: true, ..open() },
        Dock {
            session_start: true,
            ..open()
        },
        Dock { action: true, ..open() },
        Dock { secret: true, ..open() },
        Dock {
            tool_approval: true,
            ..open()
        },
    ] {
        assert!(!use_dock(unavailable, Some("origin"), true));
    }
}

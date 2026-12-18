use super::*;
use core::prelude::v1::test;
use gpui_kit::component::input::{Input, InputState};

#[gpui_kit::test]
fn a_ready_review_keeps_focus_in_the_text_field(cx: &mut TestAppContext) {
    cx.defer_draws_to_platform();
    cx.update(gpui_kit::init);
    struct Fixture(Entity<InputState>, Entity<ReviewCard>, CardInput);

    impl Render for Fixture {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.2.begin_draw(window);
            div().child(Input::new(&self.0)).child(self.1.clone())
        }
    }

    let (fixture, cx) = cx.add_window_view(|window, cx| {
        cx.set_global(crate::pages::Theme(crate::palette::Palette::nexus(false)));
        let input = CardInput::new(window);
        let id = Uuid::new_v4();
        let card = cx.new(|cx| ReviewCard::new(id, CardContent::test_ready(id), input.clone(), cx));
        let field = cx.new(|cx| InputState::new(window, cx));
        field.read(cx).focus_handle(cx).focus(window, cx);
        Fixture(field, card, input)
    });
    cx.run_until_parked();
    let handle = cx.update(|window, _| {
        window.refresh();
        window.window_handle()
    });
    cx.test_window(handle).simulate_frame_request(RequestFrameOptions {
        require_presentation: true,
        ..Default::default()
    });
    fixture.update_in(cx, |fixture, window, cx| {
        assert!(fixture.1.read(cx).presented, "the card made it to a native frame");
        assert!(fixture.0.read(cx).focus_handle(cx).is_focused(window));
    });
}

#[test]
fn escape_keeps_the_proposing_turn_running_without_protecting_another_session() {
    assert!(protects_session(Some("origin"), Some("origin")));
    assert!(!protects_session(Some("other"), Some("origin")));
    assert!(!protects_session(None, None));
}

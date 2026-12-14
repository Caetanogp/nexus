use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, TestAppContext};

use super::SecretCard;

/// Provide needs typed words, one answer goes at a time, and a new request empties the field and the failure.
#[gpui_kit::test]
fn the_card_answers_once_and_a_new_request_starts_empty(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let field = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut card = SecretCard::new(field.clone());
        assert!(card.follow(Some("one".into()), window, cx));
        assert!(
            !card.follow(Some("one".into()), window, cx),
            "the same request changes nothing"
        );
        assert_eq!(card.begin(true, cx), None, "Provide with nothing typed sends nothing");

        field.update(cx, |state, cx| state.set_value("hunter2", window, cx));
        assert_eq!(card.begin(true, cx), Some(Some("hunter2".into())));
        assert_eq!(card.begin(false, cx), None, "one answer at a time");

        card.landed(Err("offline".into()), window, cx);
        assert_eq!(card.problem.as_deref(), Some("offline"));
        assert_eq!(card.begin(false, cx), Some(None), "Decline sends no value");
        card.landed(Ok(()), window, cx);
        assert_eq!(field.read(cx).value().as_ref(), "", "the field empties after an answer");

        field.update(cx, |state, cx| state.set_value("typed", window, cx));
        card.problem = Some("old".into());
        assert!(card.follow(Some("two".into()), window, cx));
        assert_eq!(field.read(cx).value().as_ref(), "");
        assert_eq!(card.problem, None);
    });
}

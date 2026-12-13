use super::{RECEIPT_LINE, receipt_row};
use crate::palette::{Palette, ThemeChoice};
// GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
use core::prelude::v1::test;
use gpui_kit::*;

struct Card {
    width: f32,
    question: &'static str,
    answer: &'static str,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        div()
            .debug_selector(|| "receipt-card".into())
            .w(px(self.width))
            .overflow_hidden()
            .child(receipt_row(
                1,
                self.question,
                Some(self.answer.to_string()),
                true,
                palette,
            ))
    }
}

fn layout(cx: &mut TestAppContext, card: Card) -> (Bounds<Pixels>, Bounds<Pixels>, Bounds<Pixels>) {
    cx.update(gpui_kit::init);
    let (_view, cx) = cx.add_window_view(|_, _| card);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let answered = cx.debug_bounds("receipt-answer").unwrap();
    let arrow = cx.debug_bounds("receipt-arrow").unwrap();
    // The arrow's box is the answer's first line, so the arrow sits on that line's middle, not on its baseline.
    assert_eq!(
        arrow.top(),
        answered.top(),
        "the arrow starts on the answer's first line"
    );
    assert_eq!(arrow.size.height, RECEIPT_LINE, "the arrow centres in one whole line");
    (
        cx.debug_bounds("receipt-card").unwrap(),
        cx.debug_bounds("receipt-question").unwrap(),
        answered,
    )
}

#[gpui_kit::test]
fn a_long_question_wraps_inside_the_card_with_its_answer_under_it(cx: &mut TestAppContext) {
    let question = "Which of the three deployment targets should this change go to first, given that staging is \
                    still on the old schema and production has the migration already applied?";
    let (card, asked, answered) = layout(
        cx,
        Card {
            width: 320.,
            question,
            answer: "Staging",
        },
    );
    assert!(
        asked.right() <= card.right(),
        "the question must stay inside the card: {asked:?} in {card:?}"
    );
    assert!(
        asked.size.height > px(20.),
        "a long question wraps to more than one line: {asked:?}"
    );
    assert!(
        asked.left() > card.left() + px(16.),
        "the number keeps its own column: {asked:?}"
    );
    assert!(
        answered.top() >= asked.bottom(),
        "the answer goes under the wrapped question"
    );
    assert!(answered.right() <= card.right());
    assert_eq!(
        answered.left(),
        asked.left(),
        "a wrapped answer's arrow lines up under the question's first letter"
    );
}

#[gpui_kit::test]
fn a_short_question_and_answer_read_on_one_line(cx: &mut TestAppContext) {
    let (card, asked, answered) = layout(
        cx,
        Card {
            width: 320.,
            question: "Which branch?",
            answer: "main",
        },
    );
    assert!(answered.right() <= card.right());
    assert_eq!(
        answered.top(),
        asked.top(),
        "a short answer stays on the question's line, top to top"
    );
    assert!(answered.left() >= asked.right());
}

//! A sent message's files as the transcript draws them: cards over the bubble (`file_card` in the composer crate).

use gpui_kit::prelude::*;
use gpui_kit::{Context, TestAppContext, Window, WindowAppearance, div, px};

use crate::palette::{Palette, ThemeChoice};

/// A sent message as the transcript draws it (`code_view::user_prompt`).
struct Sent(String);

impl Render for Sent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        div().w(px(640.)).child(super::code_view::user_prompt(
            self.0.clone(),
            Vec::new(),
            None,
            palette,
            None,
            None,
        ))
    }
}

/// The bug this fixes: the list of paths the agent reads showed in the person's bubble. Now each file is a card
/// over the bubble, and the bubble holds only what the person wrote.
#[gpui_kit::test]
fn a_sent_messages_files_are_cards_and_its_bubble_keeps_only_the_text(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let sent = "What is this?\n\nAttached files (on this session's computer):\n\
                - \"Proposta_TCC.pdf\": \"/home/a/.local/share/xyz.nexus.desktop/attachments/t_1/b/1-Proposta_TCC.pdf\"\n\
                - \"README.md\": \"/home/a/.local/share/xyz.nexus.desktop/attachments/t_1/b/2-README.md\"";
    let (view, cx) = cx.add_window_view(|_, _| Sent(sent.into()));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let card = cx.debug_bounds("file-card").expect("a file shows as a card");
    let bubble = cx.debug_bounds("user-bubble").expect("the text shows as a bubble");
    assert!(card.bottom() <= bubble.top(), "the cards stay over the bubble");
    assert!(
        bubble.size.height < px(44.),
        "one line of text, no paths: {:?}",
        bubble.size
    );
    // A message of files only has no empty bubble.
    view.update(cx, |view, cx| {
        view.0 = sent.replacen("What is this?", "", 1);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("file-card").is_some());
    assert!(cx.debug_bounds("user-bubble").is_none());
}

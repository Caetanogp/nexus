use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Modifiers, MouseButton, TestAppContext, Window, WindowAppearance, div, px};

use super::{OpenFile, Shown, sent_files};
use nexus_desktop_models::attached_files::SentFile;
use nexus_desktop_ui::palette::{Palette, ThemeChoice};

const PATH: &str = "/home/a/.local/share/xyz.nexus.desktop/attachments/t_1/b/1-Proposta_TCC.pdf";

/// A sent message's cards, with an opener that records what it was asked to open.
struct Cards(OpenFile);

impl Render for Cards {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
        let files = [SentFile {
            name: "Proposta_TCC.pdf".into(),
            path: PATH.into(),
        }];
        div()
            .w(px(640.))
            .child(sent_files("test", &files, palette, Some(self.0.clone())))
    }
}

fn cards(cx: &mut TestAppContext) -> (Rc<RefCell<Vec<String>>>, &mut gpui_kit::VisualTestContext) {
    cx.update(gpui_kit::init);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = opened.clone();
    let open: OpenFile = Rc::new(move |path, _, _| record.borrow_mut().push(path));
    let (_, cx) = cx.add_window_view(|_, _| Cards(open));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (opened, cx)
}

/// The change: a click on a sent file's card opens it in the Workbench, not in the system's app.
#[gpui_kit::test]
fn a_click_on_the_card_opens_the_file_in_the_workbench(cx: &mut TestAppContext) {
    let (opened, cx) = cards(cx);
    let card = cx.debug_bounds("file-card").expect("the file shows as a card");
    // The card's tile, away from the ⋯ at its end.
    let at = card.origin + gpui_kit::point(px(16.), card.size.height / 2.);
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(*opened.borrow(), vec![PATH.to_string()]);
}

/// The ⋯ opens the card's menu: its press and click stay off the card, so the file does not open too.
#[gpui_kit::test]
fn the_more_button_does_not_open_the_file(cx: &mut TestAppContext) {
    let (opened, cx) = cards(cx);
    let more = cx.debug_bounds("sent-file-more").expect("the card has a ⋯");
    cx.simulate_mouse_down(more.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(more.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(
        opened.borrow().is_empty(),
        "the ⋯ opened the file: {:?}",
        opened.borrow()
    );
}

/// The ⋯ shows while the pointer is over the card, and stays while its menu is open and the pointer is on the menu.
#[test]
fn the_more_button_shows_on_hover_and_while_its_menu_is_open() {
    let mut shown = Shown::default();
    assert!(!shown.visible());
    shown.hovered = true;
    assert!(shown.visible());
    shown.menu = true;
    shown.hovered = false;
    assert!(shown.visible(), "the pointer left the card for the menu");
    shown.menu = false;
    assert!(!shown.visible());
}

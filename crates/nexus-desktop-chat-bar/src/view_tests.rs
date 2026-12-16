// A single-threaded stand-in agent, as the app's tests had it; crates.yml runs clippy with -D warnings.
#![allow(clippy::type_complexity, clippy::arc_with_non_send_sync)]

//! The chat bar in a window with no display, asking a fake agent API: the bar needs only something that asks
//! ([`Asks`]), not the app's whole backend.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::TestAppContext;

use super::ChatBar;
use nexus_desktop_models::agent::{Asks, Call, Chunk, Stream};

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Vec<(String, UnboundedSender<Chunk>)>>>);

impl Asks for Fake {
    fn ask(&self, call: Call) -> Stream {
        let Call::Ask { body } = call else {
            panic!("the bar only asks")
        };
        let (out, chunks) = unbounded();
        self.0.borrow_mut().push((body, out));
        Stream { chunks, _stop: None }
    }
}

#[gpui_kit::test]
fn the_bar_asks_through_the_agent_it_was_given_and_clears_its_composer(cx: &mut TestAppContext) {
    let fake = Fake::default();
    let agent: Arc<dyn Asks> = Arc::new(fake.clone());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(nexus_desktop_ui::palette::Theme(
            nexus_desktop_ui::palette::Palette::for_choice(
                nexus_desktop_ui::palette::ThemeChoice::Dark,
                gpui_kit::WindowAppearance::Dark,
            ),
        ));
    });
    let (bar, cx) = cx.add_window_view(move |window, cx| ChatBar::new(agent, Some("c1".into()), window, cx));
    cx.update(|window, cx| {
        bar.update(cx, |bar, cx| {
            bar.composer
                .update(cx, |state, cx| state.set_value("Summarise this", window, cx));
            bar.send(window, cx);
        })
    });
    cx.run_until_parked();

    let asks = fake.0.borrow();
    assert_eq!(asks.len(), 1, "one ask");
    let body: serde_json::Value = serde_json::from_str(&asks[0].0).expect("json");
    assert_eq!(body["message"], "Summarise this");
    assert_eq!(body["conversation"], "c1");
    drop(asks);
    bar.read_with(cx, |bar, cx| {
        assert_eq!(
            bar.composer.read(cx).value().to_string(),
            "",
            "the composer clears once it asks"
        );
        assert!(bar.asking.is_some(), "the answer streams in");
    });
}

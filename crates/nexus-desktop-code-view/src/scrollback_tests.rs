use core::prelude::v1::test;

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_sessions::code::Block;
use nexus_desktop_ui::frost::Transparency;
use nexus_desktop_ui::palette::Palette;

use super::{Scrollback, new_blocks, new_label, pinned_stop, prompt_line, render_pinned};

fn top(item_ix: usize, offset: f32) -> ListOffset {
    ListOffset {
        item_ix,
        offset_in_item: px(offset),
    }
}

fn user(text: &str) -> Block {
    Block::User {
        seq: 1,
        at: 0,
        text: text.into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: Vec::new(),
    }
}

#[test]
fn the_prompt_pins_once_it_scrolled_up_out_of_view() {
    let stops = [2, 7, 12];
    // The prompt rows are 120 px tall.
    let row = |_| Some(px(120.));
    // In the answer to the second prompt.
    assert_eq!(pinned_stop(&stops, top(9, 0.), row), Some(7));
    assert_eq!(pinned_stop(&stops, top(20, 0.), row), Some(12));
    // The prompt itself at the top, as a key or the minimap put it: it shows, so it does not pin.
    assert_eq!(pinned_stop(&stops, top(7, 0.), row), None);
    assert_eq!(pinned_stop(&stops, top(7, 20.), row), None);
    // Its bubble scrolling under the top, part of it still in view: it does not pin yet.
    assert_eq!(pinned_stop(&stops, top(7, 60.), row), None);
    assert_eq!(pinned_stop(&stops, top(7, 119.), row), None);
    // Its whole row above the top: it pins.
    assert_eq!(pinned_stop(&stops, top(7, 120.), row), Some(7));
    // A row not measured yet does not pin.
    assert_eq!(pinned_stop(&stops, top(7, 60.), |_| None), None);
    // Above the first prompt, or no prompts.
    assert_eq!(pinned_stop(&stops, top(1, 300.), row), None);
    assert_eq!(pinned_stop(&[], top(5, 0.), row), None);
}

#[test]
fn a_pinned_prompt_is_its_first_words_on_one_line() {
    assert_eq!(
        prompt_line(&user("Fix the  login\nbug please")),
        Some("Fix the login".into())
    );
    // A stacked reply's quote is not the prompt.
    assert_eq!(
        prompt_line(&user("> the passage quoted\n\nWhy does it fail?")),
        Some("Why does it fail?".into())
    );
    assert_eq!(prompt_line(&user("  \n")), None);
    assert_eq!(prompt_line(&Block::Text("an answer".into())), None);
}

#[test]
fn new_counts_what_arrived_after_the_reader_left_the_end() {
    let blocks: Vec<Block> = (0..4).map(|n| Block::Text(format!("block {n}"))).collect();
    let starts = [1, 5, 9, 12];
    assert_eq!(new_blocks(&blocks, &starts, 5), 2);
    assert_eq!(new_blocks(&blocks, &starts, 12), 0);

    let mut back = Scrollback::default();
    // At the end, a read shows nothing new.
    back.landed(false, 5, &blocks, &starts);
    assert_eq!(back.unseen(), 0);
    // Away: what starts after the last event shown before this read is new, and stays counted from there.
    back.landed(true, 5, &blocks[..3], &starts[..3]);
    assert_eq!(back.unseen(), 1);
    back.landed(true, 9, &blocks, &starts);
    assert_eq!(back.unseen(), 2);
    back.caught_up();
    assert_eq!(back.unseen(), 0);
    assert_eq!(new_label(3), "3 new");
}

struct Pin {
    palette: Palette,
}

impl Render for Pin {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(400.))
            .p(px(20.))
            .child(render_pinned("Remove this ring".into(), self.palette))
    }
}

/// The pin floats over the transcript: on a see-through window it lies on glass, so what scrolls under it blurs; on an
/// opaque one its ground is solid. Either way the bubble's tint covers it, inside its border.
#[gpui_kit::test]
fn the_pinned_prompt_hides_what_scrolls_under_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for dark in [false, true] {
        for (palette, glassy) in [
            (Palette::solid_for(dark).frosted(Transparency::Frost), true),
            (Palette::solid_for(dark).frosted(Transparency::Glass), true),
            (Palette::solid_for(dark), false),
        ] {
            let (_, cx) = cx.add_window_view(|_, _| Pin { palette });
            cx.run_until_parked();
            let pin = cx.debug_bounds("code-pinned-prompt").expect("the pin is drawn");
            match cx.debug_bounds("floating-glass") {
                Some(glass) => {
                    assert!(glassy, "an opaque window blurs nothing");
                    assert_eq!(glass, pin, "the glass covers the whole pin, border included");
                }
                None => assert!(!glassy, "no glass under the pin on a see-through window"),
            }
            let tint = cx.debug_bounds("code-pinned-tint").expect("the bubble's tint is drawn");
            assert_eq!(tint, pin.dilate(px(-1.)), "the tint fills the pin inside its border");
        }
    }
}

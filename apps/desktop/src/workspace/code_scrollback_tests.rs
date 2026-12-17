use core::prelude::v1::test;
use gpui_kit::*;
use nexus_desktop_code_view::nav::NavView as _;

use super::pinned_prompt;
use crate::workspace::code_nav::prompt_stops;
use crate::workspace::code_nav::tests::{draw, fixture, place, prompts, view};
use crate::workspace::code_view::CodeView;

fn top(item_ix: usize, offset: f32) -> ListOffset {
    ListOffset {
        item_ix,
        offset_in_item: px(offset),
    }
}

/// Scrolled into an answer, its prompt pins under the header; a click on it goes back to the prompt.
#[gpui_kit::test]
fn the_prompt_pins_while_its_answer_scrolls_and_a_click_goes_back_to_it(cx: &mut TestAppContext) {
    crate::paths::set_pin_prompt_in_memory(true);
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(prompts(5), cx);
        cx.notify();
    });
    draw(cx);
    let stops = workspace.update(cx, |workspace, _| prompt_stops(view(workspace)));
    assert!(
        cx.debug_bounds("code-pinned-prompt").is_some(),
        "at the end, the last answer's prompt is pinned"
    );

    workspace.update(cx, |workspace, cx| {
        let view = view(workspace);
        view.list.pause_following_tail();
        view.list.scroll_to(top(stops[1] + 1, 200.));
        workspace.notify_code_view(cx);
        cx.notify();
    });
    draw(cx);
    let pinned = workspace.update(cx, |workspace, _| pinned_prompt(view(workspace)));
    assert_eq!(pinned, Some((stops[1], "Prompt 1".to_string())));
    let pin = cx.debug_bounds("code-pinned-prompt").expect("the prompt is pinned");

    cx.simulate_click(pin.center(), Modifiers::none());
    draw(cx);
    assert_eq!(
        place(&workspace, cx),
        (stops[1], false),
        "the click goes back to the prompt"
    );
    assert!(
        workspace.update(cx, |workspace, _| workspace.jump_lit(stops[1])),
        "the prompt lights for a moment"
    );
    let pinned = workspace.update(cx, |workspace, _| pinned_prompt(view(workspace)));
    assert_eq!(pinned, None, "the prompt shows, so it is no longer pinned");
}

/// With its setting off, as it is until the person turns it on, no prompt floats over the transcript. Turned on, it
/// shows on the next draw.
#[gpui_kit::test]
fn no_prompt_pins_until_the_setting_is_on(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    crate::paths::set_pin_prompt_in_memory(false);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(prompts(5), cx);
        cx.notify();
    });
    draw(cx);
    assert!(
        cx.debug_bounds("code-pinned-prompt").is_none(),
        "off: nothing is pinned"
    );

    crate::paths::set_pin_prompt_in_memory(true);
    workspace.update(cx, |workspace, cx| {
        workspace.notify_code_view(cx);
        cx.notify();
    });
    draw(cx);
    assert!(
        cx.debug_bounds("code-pinned-prompt").is_some(),
        "on: the prompt is pinned"
    );
}

/// Blocks that arrive while the reader is scrolled up are counted on the jump button, until the reader is back.
#[gpui_kit::test]
fn the_jump_button_counts_what_arrived_while_scrolled_up(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(prompts(5), cx);
        cx.notify();
    });
    draw(cx);
    // Following the end, a new turn is nothing new.
    workspace.update(cx, |workspace, cx| view(workspace).set(prompts(6), cx));
    assert_eq!(
        workspace.update(cx, |workspace, _| view(workspace).scrollback.unseen()),
        0
    );

    workspace.update(cx, |workspace, cx| workspace.move_code(CodeView::go_top, cx));
    draw(cx);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(prompts(7), cx);
        workspace.notify_code_view(cx);
        cx.notify();
    });
    draw(cx);
    let unseen = workspace.update(cx, |workspace, _| view(workspace).scrollback.unseen());
    assert!(unseen >= 2, "the new prompt and its answer: {unseen}");
    let jump = cx.debug_bounds("jump-to-latest-button").expect("the jump button shows");
    assert!(
        jump.size.width > px(40.),
        "it is wide enough to say \"{unseen} new\": {jump:?}"
    );

    cx.simulate_click(jump.center(), Modifiers::none());
    draw(cx);
    assert!(place(&workspace, cx).1, "the click follows the end again");
    assert_eq!(
        workspace.update(cx, |workspace, _| view(workspace).scrollback.unseen()),
        0
    );
}

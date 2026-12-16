use core::prelude::v1::test;
use gpui_kit::*;
use nexus_desktop_code_view::nav::NavView as _;

use crate::workspace::code_nav::prompt_stops;
use crate::workspace::code_nav::tests::{draw, fixture, place, prompts, view};
use crate::workspace::code_view::CodeView;

fn top(item_ix: usize, offset: f32) -> ListOffset {
    ListOffset {
        item_ix,
        offset_in_item: px(offset),
    }
}

/// Scrolled into an answer, no prompt floats over the transcript: the minimap's dots say where the prompts are.
#[gpui_kit::test]
fn no_prompt_floats_over_the_transcript_while_scrolled_up(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    workspace.update(cx, |workspace, cx| {
        view(workspace).set(prompts(5), cx);
        cx.notify();
    });
    draw(cx);
    let stops = workspace.update(cx, |workspace, _| prompt_stops(view(workspace)));
    workspace.update(cx, |workspace, cx| {
        let view = view(workspace);
        view.list.pause_following_tail();
        view.list.scroll_to(top(stops[1] + 1, 200.));
        workspace.notify_code_view(cx);
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("code-pinned-prompt").is_none(), "no prompt is pinned");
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

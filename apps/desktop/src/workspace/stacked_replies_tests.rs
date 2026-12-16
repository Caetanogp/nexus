use super::{chip_fill, message};
use crate::palette::{Palette, ThemeChoice};
use crate::workspace::{View, Workspace, machine_source::MachineSource};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, Focusable, IntoElement, Modifiers, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowAppearance, div, point, px,
};

#[test]
fn a_chip_stands_apart_from_the_composer_in_both_themes() {
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        // Solid: lightness compares only opaque colors. See-through, both fills are ink at an alpha, and
        // `for_choice` is see-through where the desktop blurs (macOS, Windows), solid on Linux.
        let palette = Palette::for_choice(choice, WindowAppearance::Light).solid();
        // The composer's box is `raised`; the old chip fill (`hover`) was 0.008 off it in dark.
        let apart = (chip_fill(palette).l - palette.raised.l).abs();
        assert!(
            apart >= 0.025,
            "{choice:?}: the chip's fill is only {apart} off the composer's"
        );
    }
}

/// Draws the open session's chips, as the composer's top does.
struct Host(Entity<Workspace>);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, window.appearance());
        self.0.update(cx, |workspace, cx| {
            div().w(px(600.)).children(workspace.render_reply_chips(palette, cx))
        })
    }
}

fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (host, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::with_machine_source(
                std::sync::Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            );
            workspace.view = View::Code(crate::workspace::code_view::new_code_view(
                "session-a".into(),
                window,
                cx,
            ));
            workspace
        });
        // The chips are drawn inline: a change in the workspace draws the host again.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Host(workspace)
    });
    let workspace = host.read_with(cx, |host, _| host.0.clone());
    (workspace, cx)
}

#[gpui_kit::test]
fn replies_stack_per_session_and_the_box_closes_without_adding(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let at = point(px(40.), px(80.));
        workspace.begin_reply("The brand README is stale.".into(), at, false, window, cx);
        assert!(workspace.replies.is_composing());
        assert!(workspace.replies.input.read(cx).focus_handle(cx).is_focused(window));
        workspace
            .replies
            .input
            .update(cx, |input, cx| input.set_value("Yes, we should fix this", window, cx));
        workspace.add_reply(window, cx);
        assert!(!workspace.replies.is_composing());

        // A box closed with Escape or a press outside adds nothing.
        workspace.begin_reply("Gentle contrast needs a floor.".into(), at, false, window, cx);
        workspace
            .replies
            .input
            .update(cx, |input, cx| input.set_value("dropped", window, cx));
        workspace.close_reply(window, cx);

        workspace.begin_reply("About ten other docs.".into(), at, false, window, cx);
        workspace.add_reply(window, cx);
        let stack: Vec<(String, String)> = workspace
            .pending_replies()
            .iter()
            .map(|reply| (reply.quote.clone(), reply.text.clone()))
            .collect();
        assert_eq!(
            stack,
            vec![
                ("The brand README is stale.".into(), "Yes, we should fix this".into()),
                ("About ten other docs.".into(), String::new()),
            ]
        );
        assert!(workspace.composer_send_enabled(cx), "a stack alone can be sent");

        // Another session has its own stack; this one's waits for it.
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(
            "session-b".into(),
            window,
            cx,
        ));
        assert!(workspace.pending_replies().is_empty());
        workspace.view = View::Code(crate::workspace::code_view::new_code_view(
            "session-a".into(),
            window,
            cx,
        ));
        let first = workspace.pending_replies()[0].id;
        workspace.remove_reply(first, cx);
        assert_eq!(workspace.pending_replies().len(), 1);
        workspace.replies_sent("session-a");
        assert!(workspace.pending_replies().is_empty());
    });
}

/// Stack one passage with `reply`, and return its chip's id.
fn stack(workspace: &mut Workspace, reply: &str, window: &mut Window, cx: &mut Context<Workspace>) -> u64 {
    workspace.begin_reply(
        "The brand README is stale.".into(),
        point(px(40.), px(80.)),
        false,
        window,
        cx,
    );
    workspace
        .replies
        .input
        .update(cx, |input, cx| input.set_value(reply, window, cx));
    workspace.add_reply(window, cx);
    workspace.pending_replies().last().expect("stacked").id
}

#[gpui_kit::test]
fn a_chip_shows_its_reply_under_the_pointer_and_hides_it_when_it_leaves(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    // Reduced motion settles the open and close in one frame.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    workspace.update_in(cx, |workspace, window, cx| {
        stack(workspace, "Yes, we should fix this", window, cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("stacked-reply-text").is_none(), "closed at rest");
    assert!(cx.debug_bounds("stacked-reply-edit").is_none(), "no pencil at rest");
    let chip = cx.debug_bounds("stacked-reply").expect("the chip is drawn");
    cx.simulate_mouse_move(chip.center(), None, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let text = cx
        .debug_bounds("stacked-reply-text")
        .expect("the reply opens under the pointer");
    assert!(text.top() >= chip.bottom() - px(1.), "under the passage");
    assert!(cx.debug_bounds("stacked-reply-edit").is_some(), "the pencil shows");
    cx.simulate_mouse_move(point(px(590.), px(400.)), None, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("stacked-reply-text").is_none(),
        "closed once the pointer leaves"
    );
}

#[gpui_kit::test]
fn a_reply_is_rewritten_in_place_kept_with_save_and_dropped_with_cancel(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let id = stack(workspace, "Yes, we should fix this", window, cx);
        let text = |workspace: &Workspace| workspace.pending_replies()[0].text.clone();

        workspace.edit_reply(id, window, cx);
        assert!(workspace.replies.edit.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(
            workspace.replies.edit.read(cx).value().as_ref(),
            "Yes, we should fix this"
        );
        workspace
            .replies
            .edit
            .update(cx, |edit, cx| edit.set_value("Fix it in this PR.", window, cx));
        workspace.save_reply_edit(window, cx);
        assert_eq!(text(workspace), "Fix it in this PR.");
        assert_eq!(workspace.replies.editing, None);

        workspace.edit_reply(id, window, cx);
        workspace
            .replies
            .edit
            .update(cx, |edit, cx| edit.set_value("dropped", window, cx));
        workspace.cancel_reply_edit(window, cx);
        assert_eq!(
            text(workspace),
            "Fix it in this PR.",
            "Cancel keeps the reply as it was"
        );

        // An empty rewrite leaves the passage without a reply; it still sends, quoted alone.
        workspace.edit_reply(id, window, cx);
        workspace
            .replies
            .edit
            .update(cx, |edit, cx| edit.set_value("  ", window, cx));
        workspace.save_reply_edit(window, cx);
        assert_eq!(text(workspace), "");
        assert_eq!(message(workspace.pending_replies(), ""), "> The brand README is stale.");

        // Removing the chip being edited ends the edit.
        workspace.edit_reply(id, window, cx);
        workspace.remove_reply(id, cx);
        assert_eq!(workspace.replies.editing, None);
    });
}

//! A queued message under the pointer opens to its whole text, as a stacked reply does, and a click on it rewrites it.
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, IntoElement, Modifiers, Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
};

use super::{QUEUE_LINE, QueueRow};
use crate::code::Block;
use crate::palette::{Palette, ThemeChoice};
use crate::workspace::{View, Workspace, machine_source::MachineSource};

const LONG: &str = "check the side chat too\nkeep the grip on the first line\nand never open a dragged row";

/// Draws the open session's queue, as the composer's top does.
struct Host(Entity<Workspace>);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::for_choice(ThemeChoice::Dark, window.appearance());
        self.0.update(cx, |workspace, cx| {
            div().w(px(600.)).children(workspace.render_code_on_queue(palette, cx))
        })
    }
}

/// A Code session with two messages queued behind its turn: a short one and one of three lines.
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
            // The session's server answers every call at once: Edit holds its queue through it.
            let runs = crate::workspace::runs::Runs::deferred(
                "test-machine",
                std::sync::Arc::new(|_, _| {
                    let (send, receive) = futures::channel::oneshot::channel();
                    send.send(Ok(serde_json::Value::Null))
                        .expect("the call waits for its answer");
                    receive
                }),
            );
            workspace.code_state.run_fixtures.insert("hover".into(), runs);
            let mut view = crate::workspace::code_view::new_code_view("hover".into(), window, cx);
            view.blocks = vec![
                Block::Queued {
                    seq: 7,
                    text: "short".into(),
                },
                Block::Queued {
                    seq: 9,
                    text: LONG.into(),
                },
            ];
            workspace.view = View::Code(view);
            workspace
        });
        // The queue is drawn inline: a change in the workspace draws the host again.
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Host(workspace)
    });
    // Reduced motion settles the open and close in one frame.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw(cx);
    let workspace = host.read_with(cx, |host, _| host.0.clone());
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn hovered(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<QueueRow> {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.dock.hovered,
        _ => unreachable!(),
    })
}

#[gpui_kit::test]
fn the_row_under_the_pointer_opens_to_its_whole_message(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    let closed = cx.debug_bounds("queued-row-9").expect("the long message's row");
    let short = cx.debug_bounds("queued-row-7").expect("the short message's row");
    cx.simulate_mouse_move(closed.center(), None, Modifiers::none());
    draw(cx);
    assert_eq!(hovered(&workspace, cx), Some(QueueRow::Queued(9)));
    let open = cx.debug_bounds("queued-row-9").unwrap();
    assert_eq!(
        open.size.height - closed.size.height,
        px(QUEUE_LINE * 2.),
        "three lines open where one showed"
    );
    // The pointer moves to the short row: the long one closes, and the short one has no more to show.
    cx.simulate_mouse_move(short.center(), None, Modifiers::none());
    draw(cx);
    assert_eq!(hovered(&workspace, cx), Some(QueueRow::Queued(7)));
    assert_eq!(cx.debug_bounds("queued-row-9").unwrap().size.height, closed.size.height);
    assert_eq!(cx.debug_bounds("queued-row-7").unwrap().size.height, short.size.height);
    // And off the queue, nothing stays open.
    cx.simulate_mouse_move(point(px(590.), px(700.)), None, Modifiers::none());
    draw(cx);
    assert_eq!(hovered(&workspace, cx), None);
}

#[gpui_kit::test]
fn a_click_on_the_open_words_rewrites_the_message(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    let row = cx.debug_bounds("queued-row-9").unwrap();
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    draw(cx);
    let words = cx.debug_bounds("queued-words-9").expect("the open words");
    cx.simulate_click(words.center(), Modifiers::none());
    draw(cx);
    let rewriting = workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.dock.rewriting(),
        _ => unreachable!(),
    });
    assert_eq!(rewriting, Some(9));
    // While the rewrite holds the queue, no row opens.
    assert!(cx.debug_bounds("queued-words-9").is_none());
}

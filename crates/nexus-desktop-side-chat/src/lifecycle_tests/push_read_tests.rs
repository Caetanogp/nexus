//! A pushed change reads the side chat's store at once, as the session's view does, and a burst of them is one read.
use super::super::SideChat;
use super::{Rpc, summary};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use nexus_workbench::event::{StoredEvent, WbEvent};
use serde_json::json;

fn polling_chat<'a>(cx: &'a mut TestAppContext, rpc: &Rpc) -> (Entity<SideChat>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (chat, cx) = cx.add_window_view(|window, cx| {
        SideChat::new(
            summary("push-side", "parent"),
            "Parent".into(),
            rpc.runs("machine"),
            window,
            cx,
        )
    });
    chat.update_in(cx, |chat, window, cx| chat.active(true, window, cx));
    cx.run_until_parked();
    rpc.poll("push-side", "parent");
    cx.run_until_parked();
    (chat, cx)
}

#[gpui_kit::test]
fn a_store_change_reads_at_once_and_a_burst_reads_once(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = polling_chat(cx, &rpc);
    assert_eq!(rpc.count("wb_thread_events"), 1, "the first read only");

    // Three pushes land before the loop runs: no clock moves, so no two-second read hides the wake.
    chat.read_with(cx, |chat, _| {
        chat.store_changed();
        chat.store_changed();
        chat.store_changed();
    });
    cx.run_until_parked();
    assert_eq!(rpc.count("wb_thread_events"), 2, "the pushes read at once, together");

    let answer: WbEvent =
        serde_json::from_value(json!({ "kind": "text", "id": "m1", "text": "Done.", "parent": null })).unwrap();
    let stored = StoredEvent {
        thread_id: "push-side".into(),
        seq: 1,
        at: 120,
        event: answer,
    };
    rpc.take("wb_thread_events")
        .answer
        .send(Ok(serde_json::to_value(vec![stored]).unwrap()))
        .unwrap();
    rpc.take("wb_threads")
        .answer
        .send(Ok(json!([summary("push-side", "parent")])))
        .unwrap();
    cx.run_until_parked();
    chat.read_with(cx, |chat, _| {
        assert_eq!(
            chat.events.last().map(|event| event.seq),
            Some(1),
            "the pushed answer shows"
        );
    });
    assert_eq!(
        rpc.count("wb_thread_events"),
        2,
        "the burst's other wakes read nothing more"
    );
}

#[gpui_kit::test]
fn a_hidden_side_chat_does_not_read_on_a_store_change(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = polling_chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| chat.active(false, window, cx));
    cx.run_until_parked();
    chat.read_with(cx, |chat, _| chat.store_changed());
    cx.run_until_parked();
    assert_eq!(rpc.count("wb_thread_events"), 1, "a stopped loop is not woken");
}

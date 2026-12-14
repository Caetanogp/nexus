//! A Gateway chat's queued message rewritten in the composer (`chat_queue.rs`): the pencil moves it into the composer,
//! the person's draft waits under the chat's key, and Save, Cancel or the message leaving the queue bring it back.
use super::{Probe, ask, delta, fixture, named};
use crate::workspace::Workspace;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

/// A chat that is answering, with "my draft" in the composer and "B" on its queue. Gives B's number.
fn answering_with_queue(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, probe: &Probe) -> u64 {
    let a = ask(workspace, cx, probe, "A");
    named(probe, &a, "a");
    delta(probe, &a, "partial");
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.enqueue_chat("B".into(), Default::default(), false, window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("my draft", window, cx));
        workspace.sync_draft(window, cx);
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, _| {
        let queue = workspace.chat_queue.queues.get("a").expect("the chat's queue");
        assert_eq!(queue.items().len(), 1);
        queue.items()[0].seq
    })
}

fn composer_text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| workspace.composer.text.read(cx).value().to_string())
}

fn queued_text(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, _| {
        workspace.chat_queue.queues.get("a").expect("the chat's queue").items()[0]
            .text
            .clone()
    })
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn pencil_moves_the_message_into_the_composer_and_holds_the_queue(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.)));
    let seq = answering_with_queue(&workspace, cx, &probe);
    assert!(!drawn(cx, "queued-edit-save"));
    workspace.update_in(cx, |workspace, window, cx| workspace.edit_queued_chat(seq, window, cx));
    cx.run_until_parked();
    assert_eq!(composer_text(&workspace, cx), "B");
    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.chat_rewriting());
        assert!(workspace.queued_editing());
        let queue = workspace.chat_queue.queues.get("a").expect("the chat's queue");
        assert_eq!(queue.editing(), Some(seq));
    });
    // The box has one primary, Save, and says what it holds; the row says it is being edited.
    assert!(drawn(cx, "queued-edit-save"));
    assert!(drawn(cx, "queued-edit-head"));
    assert!(drawn(cx, "queued-editing-row"));
}

#[gpui_kit::test]
fn save_rewrites_the_message_and_brings_the_draft_back(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let seq = answering_with_queue(&workspace, cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_queued_chat(seq, window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("B, rewritten\n", window, cx));
        // Enter, as the composer's: it saves the rewrite and sends nothing.
        workspace.submit(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(queued_text(&workspace, cx), "B, rewritten");
    assert_eq!(composer_text(&workspace, cx), "my draft");
    assert_eq!(probe.asks().len(), 1);
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.chat_rewriting());
        assert_eq!(workspace.chat_queue.fresh, Some(seq));
        let queue = workspace.chat_queue.queues.get("a").expect("the chat's queue");
        assert_eq!(queue.editing(), None);
    });
}

#[gpui_kit::test]
fn cancel_keeps_the_message_and_brings_the_draft_back(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let seq = answering_with_queue(&workspace, cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_queued_chat(seq, window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("never saved", window, cx));
        assert!(workspace.cancel_queued_edit(window, cx));
    });
    cx.run_until_parked();
    assert_eq!(queued_text(&workspace, cx), "B");
    assert_eq!(composer_text(&workspace, cx), "my draft");
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.chat_rewriting());
        assert_eq!(workspace.chat_queue.fresh, None);
    });
}

#[gpui_kit::test]
fn unchanged_save_only_lets_the_queue_go(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let seq = answering_with_queue(&workspace, cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_queued_chat(seq, window, cx);
        assert!(workspace.save_queued_edit(window, cx));
    });
    cx.run_until_parked();
    assert_eq!(queued_text(&workspace, cx), "B");
    assert_eq!(composer_text(&workspace, cx), "my draft");
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.chat_queue.fresh, None);
        let queue = workspace.chat_queue.queues.get("a").expect("the chat's queue");
        assert_eq!(queue.editing(), None);
    });
}

#[gpui_kit::test]
fn empty_rewrite_does_not_save(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let seq = answering_with_queue(&workspace, cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_queued_chat(seq, window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("  ", window, cx));
        assert!(workspace.save_queued_edit(window, cx));
    });
    cx.run_until_parked();
    assert_eq!(queued_text(&workspace, cx), "B");
    workspace.read_with(cx, |workspace, _| assert!(workspace.chat_rewriting()));
}

#[gpui_kit::test]
fn a_message_that_left_the_queue_leaves_the_rewrite_before_the_draft(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let seq = answering_with_queue(&workspace, cx, &probe);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_queued_chat(seq, window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("B, rewritten", window, cx));
        // Taken back from another place: B is no longer on the queue.
        workspace.chat_queue.queues.update("a", |queue| queue.remove(seq));
        workspace.follow_chat_rewrite(window, cx);
    });
    cx.run_until_parked();
    let text = composer_text(&workspace, cx);
    assert!(text.starts_with("B, rewritten"), "{text:?}");
    assert!(text.contains("my draft"), "{text:?}");
    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.chat_rewriting());
        assert_eq!(
            workspace.composer.state(cx).note.as_deref(),
            Some(crate::workspace::queued_edit::LEFT_QUEUE)
        );
    });
}

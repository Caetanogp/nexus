//! A cloud start across a restart: one window saves it and quits, another one of the same account shows it again.
use core::prelude::v1::test;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::{SavedStarts, held, read_all};
use crate::cloud::project_start::STOPPED;
use crate::code_run::CodeEvent;
use crate::workspace::cloud_view::start_failure_tests::pending;
use crate::workspace::queued_edit::WaitingPlace;
use crate::workspace::{View, Workspace};

thread_local! {
    /// Where a test's starts are kept; None keeps nothing.
    pub(super) static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// The window's start as Gateway answered it, kept in `root`.
fn keep(workspace: &Entity<Workspace>, root: &std::path::Path, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, _| {
        workspace.cloud_ui.saved.root = Some(root.to_path_buf());
        let draft = workspace.cloud_ui.starts.iter().next().expect("a start").draft.clone();
        let mut one = workspace.cloud_ui.starts.take(&draft).expect("a start");
        one.start.run = crate::cloud::run_of("acme/web").answered("cs_1");
        one.since = Instant::now().checked_sub(Duration::from_secs(72)).expect("a past");
        let View::Code(view) = &mut workspace.view else {
            panic!("it is open");
        };
        view.pending.as_mut().expect("it starts").cloud = Some(one.start.clone());
        workspace.cloud_ui.starts.add(one);
    });
}

/// Nexus quits and opens again: the window has nothing of the start but what is on disk.
fn restart(workspace: &Entity<Workspace>, root: &std::path::Path, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        SavedStarts::flush(workspace);
        workspace.cloud_ui.saved = SavedStarts::default();
        workspace.cloud_ui.starts.clear();
        held(|held| held.retain(|path| !path.starts_with(root)));
        workspace.open_new_code(window, cx);
        SavedStarts::show(workspace, root.to_path_buf(), read_all(root), window, cx);
    });
    draw(cx);
}

fn texts(workspace: &Workspace) -> Vec<String> {
    let start = workspace.starting_cloud().expect("its start is open");
    start.waiting.texts().into_iter().map(|(_, text)| text).collect()
}

#[gpui_kit::test]
fn a_start_and_its_queue_come_back_after_a_restart(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let root = tempfile::tempdir().expect("a folder");
    let (workspace, cx, _) = pending(cx);
    keep(&workspace, root.path(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.submit_code("And the docs".into(), true, window, cx);
    });
    restart(&workspace, root.path(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let View::Code(view) = &workspace.view else {
            panic!("it opens where the person left it");
        };
        let pending = view.pending.as_ref().expect("its first message");
        assert_eq!(pending.new.text, "Fix the login");
        assert_eq!(pending.new.attachments.files.len(), 1, "with its file");
        let clock = view.working_since.expect("its clock goes on").elapsed();
        assert!(
            (Duration::from_secs(72)..Duration::from_secs(90)).contains(&clock),
            "{clock:?}"
        );
        let start = pending.cloud.as_ref().expect("a cloud start");
        assert!(start.run.reconnecting());
        assert_eq!(start.machine_session().as_deref(), Some("cs_1"));
        assert_eq!(texts(workspace), ["Check the tests", "And the docs"]);
        let files: Vec<_> = start
            .waiting
            .messages()
            .iter()
            .map(|message| message.attachments.files.len())
            .collect();
        assert_eq!(files, [1, 0], "the files that waited come back too");
        // One more waits behind them: it never goes to a session the machine does not know.
        workspace.submit_code("And the changelog".into(), true, window, cx);
        assert_eq!(texts(workspace).len(), 3);
        assert_eq!(workspace.composer.state(cx).note, None);
    });
    draw(cx);
    assert!(
        cx.debug_bounds("on-queue-waiting-1").is_some(),
        "they wait on the queue"
    );
    assert!(cx.debug_bounds("on-queue-waiting-3").is_some());
}

#[gpui_kit::test]
fn a_start_whose_machine_is_gone_asks_before_it_uses_a_new_one(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let root = tempfile::tempdir().expect("a folder");
    let (workspace, cx, _) = pending(cx);
    keep(&workspace, root.path(), cx);
    restart(&workspace, root.path(), cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let draft = workspace
            .cloud_ui
            .starts
            .iter()
            .next()
            .expect("it came back")
            .draft
            .clone();
        let event = CodeEvent::StartFailed {
            draft,
            error: STOPPED.into(),
        };
        workspace.on_code_events(vec![event], window, cx);
    });
    draw(cx);
    let start_again = cx.debug_bounds("start-retry").expect("Start again");
    assert!(cx.debug_bounds("start-again-question").is_none());
    cx.simulate_click(start_again.center(), gpui_kit::Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("start-again").is_some(), "it asks first");
    workspace.read_with(cx, |workspace, _| {
        let one = workspace.cloud_ui.starts.iter().next().expect("it stays");
        assert_eq!(one.failed.as_deref(), Some(STOPPED), "nothing started yet");
        assert_eq!(texts(workspace), ["Check the tests"], "its queue stays");
    });
    let cancel = cx.debug_bounds("start-again-cancel").expect("Cancel");
    cx.simulate_click(cancel.center(), gpui_kit::Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("start-again-question").is_none());
    // A stopped start stays stopped: the next launch does not start it either.
    restart(&workspace, root.path(), cx);
    workspace.read_with(cx, |workspace, _| {
        let one = workspace.cloud_ui.starts.iter().next().expect("it comes back");
        assert_eq!(one.failed.as_deref(), Some(STOPPED));
    });
}

/// A deleted session came back once, empty.
#[gpui_kit::test]
fn a_start_that_is_over_leaves_nothing_on_disk(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let root = tempfile::tempdir().expect("a folder");
    let (workspace, cx, draft) = pending(cx);
    keep(&workspace, root.path(), cx);
    let kept = || std::fs::read_dir(root.path()).expect("the folder").count();
    workspace.update(cx, |workspace, _| SavedStarts::flush(workspace));
    assert_eq!(kept(), 1);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.cloud_session_gone("cs_1", window, cx);
        assert_eq!(workspace.cloud_ui.starts.iter().count(), 0, "{draft} is over");
    });
    assert_eq!(kept(), 0);
}

/// The account leaves and comes back: its start waits on disk meanwhile.
#[gpui_kit::test]
fn a_sign_out_keeps_the_start_for_the_next_sign_in(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let root = tempfile::tempdir().expect("a folder");
    let (workspace, cx, _) = pending(cx);
    keep(&workspace, root.path(), cx);
    workspace.update(cx, |workspace, _| {
        SavedStarts::flush(workspace);
        workspace.cloud_ui.reset_repos();
        // Another account's list is empty: it must not take this one's copy away.
        SavedStarts::sync(workspace);
        assert_eq!(workspace.cloud_ui.starts.iter().count(), 0);
    });
    let found = read_all(root.path());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].messages[0].text, "Fix the login");
    super::release(&found);
}

#[gpui_kit::test]
fn the_queue_row_sends_now_edits_and_removes(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = pending(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.submit_code("And the docs".into(), true, window, cx);
    });
    draw(cx);
    let [first, docs] = workspace.read_with(cx, |workspace, _| {
        let start = workspace.starting_cloud().expect("its start is open");
        let ids: Vec<u64> = start.waiting.texts().into_iter().map(|(id, _)| id).collect();
        [ids[0], ids[1]]
    });
    let drawn =
        |cx: &mut VisualTestContext, selector: String| cx.debug_bounds(Box::leak(selector.into_boxed_str())).is_some();
    // Only a message sent with Enter during a turn waits for it, and has Send now.
    assert!(drawn(cx, format!("waiting-send-now-{docs}")));
    assert!(!drawn(cx, format!("waiting-send-now-{first}")));
    workspace.update(cx, |workspace, cx| {
        workspace.send_waiting_now(WaitingPlace::Start, docs, cx)
    });
    draw(cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(texts(workspace), ["And the docs", "Check the tests"]);
    });
    assert!(!drawn(cx, format!("waiting-send-now-{docs}")), "pressed once");
    // The edit happens in the composer, the message in its place; what is typed waits for it.
    assert!(drawn(cx, format!("waiting-edit-{docs}")));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("And the tests", window, cx));
        workspace.edit_waiting(WaitingPlace::Start, docs, window, cx);
    });
    draw(cx);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "And the docs");
        assert_eq!(
            texts(workspace),
            ["And the docs", "Check the tests"],
            "it keeps its place"
        );
    });
    assert!(drawn(cx, "queued-editing-row".into()));
    assert!(!drawn(cx, format!("waiting-remove-{first}")), "the others rest");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value("And the docs, in full", window, cx));
        assert!(workspace.save_queued_edit(window, cx));
    });
    draw(cx);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(texts(workspace), ["And the docs, in full", "Check the tests"]);
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "And the tests");
    });
    assert!(drawn(cx, format!("waiting-remove-{first}")));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.drop_waiting(WaitingPlace::Start, first, window, cx)
    });
    draw(cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(texts(workspace), ["And the docs, in full"])
    });
    assert!(!drawn(cx, format!("on-queue-waiting-{first}")));
}

/// A message being rewritten holds the start's queue: the start does not send it, nor anything after it, until the
/// edit ends; Cancel lets the old words go.
#[gpui_kit::test]
fn a_start_does_not_send_a_message_being_rewritten(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = pending(cx);
    let first = workspace.read_with(cx, |workspace, _| {
        workspace.starting_cloud().expect("its start is open").waiting.texts()[0].0
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.edit_waiting(WaitingPlace::Start, first, window, cx)
    });
    workspace.read_with(cx, |workspace, _| {
        let waiting = &workspace.starting_cloud().expect("its start is open").waiting;
        assert!(waiting.holds(), "the start waits for the rewrite");
        assert!(waiting.next().is_none());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.cancel_queued_edit(window, cx));
    });
    workspace.read_with(cx, |workspace, _| {
        let waiting = &workspace.starting_cloud().expect("its start is open").waiting;
        assert!(!waiting.holds());
        assert_eq!(texts(workspace), ["Check the tests"]);
    });
}

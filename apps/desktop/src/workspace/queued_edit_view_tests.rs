//! A queued message rewritten in a Code session's composer: the pencil, Esc, Enter and Save, a message that leaves the
//! queue mid-edit, and the person's own draft, which comes back each time. Each runs with the drafts store (a local
//! session) and without one (no account yet), as the two places keep the person's draft apart.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use crate::attachments::Attachment;
use crate::code::{Block, CodeProject};
use crate::workspace::machine_source::MachineSource;
use crate::workspace::queued_edit::LEFT_QUEUE;
use crate::workspace::runs::Runs;
use crate::workspace::session_keys::tests::session;
use crate::workspace::{Auth, View, Workspace};

type Calls = Arc<Mutex<Vec<(&'static str, Value)>>>;

const MINE: &str = "my own half-written words";

/// A workspace with one Code session open and two queued messages (7 and 8), the person's draft typed in the
/// composer, and the session's commands going to `Calls`. `store`: a local session, whose draft the store keeps.
fn workspace(store: bool, cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext, Calls) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    let calls: Calls = Arc::default();
    let sent = calls.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = gpui_kit::Task::ready(());
        workspace.auth = if store { Auth::Local } else { Auth::SignedIn };
        workspace.projects = vec![CodeProject {
            id: "project".into(),
            name: "project".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session("keys")],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        let runs = Runs::deferred(
            "test-machine",
            Arc::new(move |command, args| {
                let result = if command == "wb_queue_edit" && args["text"] == "/compact" {
                    Err("Run slash commands from the composer.".into())
                } else {
                    Ok(Value::Null)
                };
                sent.lock().unwrap().push((command, args));
                let (send, receive) = futures::channel::oneshot::channel();
                let _ = send.send(result);
                receive
            }),
        );
        workspace.code_state.run_fixtures.insert("keys".into(), runs);
        let mut view = crate::workspace::code_view::new_code_view("keys".into(), window, cx);
        view.loaded = true;
        view.blocks = vec![
            Block::Queued {
                seq: 7,
                text: "the old words".into(),
            },
            Block::Queued {
                seq: 8,
                text: "the next one".into(),
            },
        ];
        workspace.view = View::Code(view);
        workspace
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(
            workspace.draft_owner(cx).is_some(),
            store,
            "the drafts store is in play: {store}"
        );
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value(MINE, window, cx));
        workspace.composer.edit(cx, |composer, _| composer.empty = false);
        workspace.sync_draft(window, cx);
    });
    cx.run_until_parked();
    (workspace, cx, calls)
}

fn shown(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| workspace.composer.text.read(cx).value().to_string())
}

fn editing(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<i64> {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.dock.rewriting(),
        _ => None,
    })
}

fn fresh(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<i64> {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.dock.fresh,
        _ => None,
    })
}

fn note(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.composer.state(cx).note.as_ref().map(|note| note.to_string())
    })
}

/// The pencil on row `seq`.
fn pencil(workspace: &Entity<Workspace>, seq: i64, text: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| workspace.edit_queued(seq, text, window, cx));
    cx.run_until_parked();
}

fn type_in(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.composer.text.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        workspace
            .composer
            .edit(cx, |composer, _| composer.empty = text.is_empty());
    });
    cx.run_until_parked();
}

fn keys(keys: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

/// The calls so far, once each of `wanted` is among them: relayed commands leave on the runtime's own thread.
fn after(calls: &Calls, wanted: &[(&str, Value)], cx: &mut VisualTestContext) -> Vec<(&'static str, Value)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let seen = calls.lock().unwrap().clone();
        if wanted
            .iter()
            .all(|(name, args)| seen.iter().any(|(seen, with)| seen == name && with == args))
        {
            return seen;
        }
        assert!(Instant::now() < deadline, "{wanted:?} never came: {seen:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hold(seq: i64, on: bool) -> (&'static str, Value) {
    ("wb_queue_hold", json!({ "threadId": "keys", "seq": seq, "on": on }))
}

fn named<'a>(calls: &'a [(&'static str, Value)], name: &str) -> Vec<&'a Value> {
    calls
        .iter()
        .filter(|(seen, _)| *seen == name)
        .map(|(_, args)| args)
        .collect()
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(selector).is_some()
}

/// One test per place: `$name::with_store` (a local session) and `$name::without_store` (no account yet).
macro_rules! both {
    ($(#[doc = $doc:literal])* fn $name:ident($store:ident, $cx:ident) $body:block) => {
        mod $name {
            use super::*;
            $(#[doc = $doc])*
            fn run($store: bool, $cx: &mut TestAppContext) $body
            #[gpui_kit::test]
            fn with_store(cx: &mut TestAppContext) {
                run(true, cx);
            }
            #[gpui_kit::test]
            fn without_store(cx: &mut TestAppContext) {
                run(false, cx);
            }
        }
    };
}

both! {
/// The pencil moves the message into the composer and holds the queue. The row says "Editing", the box has its head
/// and Save.
fn the_pencil_moves_the_message_into_the_composer(store, cx) {
    let (workspace, cx, calls) = workspace(store, cx);
    pencil(&workspace, 7, "the old words", cx);
    assert_eq!(shown(&workspace, cx), "the old words");
    assert_eq!(editing(&workspace, cx), Some(7));
    after(&calls, &[hold(7, true)], cx);
    assert!(drawn(cx, "queued-edit-head"), "the box says what it holds");
    assert!(drawn(cx, "queued-edit-save"), "Save is the box's primary");
    assert!(drawn(cx, "queued-editing-row"), "the row says Editing");
}
}

both! {
/// Esc cancels: the message and the queue go on as they were, and the person's draft is back.
fn escape_cancels_and_gives_the_draft_back(store, cx) {
    let (workspace, cx, calls) = workspace(store, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "words never saved", cx);
    keys("escape", cx);
    assert_eq!(editing(&workspace, cx), None);
    assert_eq!(shown(&workspace, cx), MINE, "the person's draft is back");
    let seen = after(&calls, &[hold(7, true), hold(7, false)], cx);
    assert!(named(&seen, "wb_queue_edit").is_empty(), "nothing rewritten: {seen:?}");
    assert_eq!(fresh(&workspace, cx), None);
}
}

both! {
/// Enter saves new words in one call that also lets the queue go. The draft comes back; nothing is sent.
fn enter_saves_the_new_words_and_gives_the_draft_back(store, cx) {
    let (workspace, cx, calls) = workspace(store, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "the new words", cx);
    keys("enter", cx);
    let seen = after(
        &calls,
        &[(
            "wb_queue_edit",
            json!({ "threadId": "keys", "seq": 7, "text": "the new words" }),
        )],
        cx,
    );
    assert!(named(&seen, "wb_send").is_empty(), "Enter saved, it sent nothing: {seen:?}");
    assert_eq!(editing(&workspace, cx), None);
    assert_eq!(fresh(&workspace, cx), Some(7), "the saved row fades its words in");
    assert_eq!(shown(&workspace, cx), MINE);
}
}

/// Save shows in the box while an edit is open, in a session run on another computer too, and goes with the edit.
#[gpui_kit::test]
fn save_shows_only_while_an_edit_is_open(cx: &mut TestAppContext) {
    let (workspace, cx, _) = workspace(false, cx);
    // Settled at once: a slot that closed is gone, not still shrinking.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.)));
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.runner.is_none()),
        "the session runs on another computer"
    );
    assert!(!drawn(cx, "queued-edit-save"), "no Save before the pencil");
    pencil(&workspace, 7, "the old words", cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let save = cx.debug_bounds("queued-edit-save").expect("Save is drawn");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(
        save.size.width > gpui_kit::px(0.) && save.bottom() <= window.height && save.right() <= window.width,
        "Save is on screen: {save:?} in {window:?}"
    );
    keys("escape", cx);
    assert!(!drawn(cx, "queued-edit-save"), "Save goes with the edit");
    assert!(!drawn(cx, "queued-edit-head"));
}

/// Save with nothing changed only lets the queue go.
#[gpui_kit::test]
fn an_unchanged_save_only_lets_the_queue_go(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(true, cx);
    pencil(&workspace, 7, "the old words", cx);
    keys("enter", cx);
    let seen = after(&calls, &[hold(7, false)], cx);
    assert!(named(&seen, "wb_queue_edit").is_empty(), "{seen:?}");
    assert_eq!(editing(&workspace, cx), None);
    assert_eq!(fresh(&workspace, cx), None);
    assert_eq!(shown(&workspace, cx), MINE);
}

/// An empty edit cannot be saved: Enter does nothing and the edit stays open.
#[gpui_kit::test]
fn an_empty_edit_cannot_be_saved(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(true, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "   ", cx);
    keys("enter", cx);
    let seen = calls.lock().unwrap().clone();
    assert!(named(&seen, "wb_queue_edit").is_empty(), "{seen:?}");
    assert!(named(&seen, "wb_send").is_empty(), "{seen:?}");
    assert_eq!(editing(&workspace, cx), Some(7));
}

both! {
/// The pencil on another row ends the first edit as its Cancel and opens the other. The draft still comes back once.
fn another_pencil_moves_the_edit_to_its_row(store, cx) {
    let (workspace, cx, calls) = workspace(store, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "half an edit", cx);
    pencil(&workspace, 8, "the next one", cx);
    assert_eq!(editing(&workspace, cx), Some(8));
    assert_eq!(shown(&workspace, cx), "the next one");
    after(&calls, &[hold(7, false), hold(8, true)], cx);
    keys("escape", cx);
    assert_eq!(shown(&workspace, cx), MINE);
}
}

both! {
/// The message leaves the queue mid-edit: the edit stays as the session's draft, in front of the person's, with a
/// note. Nothing waits under its number, so no hold is let go.
fn a_message_that_leaves_the_queue_keeps_the_edit_and_the_draft(store, cx) {
    let (workspace, cx, calls) = workspace(store, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "the new words", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks.retain(|block| !matches!(block, Block::Queued { seq: 7, .. }));
        }
        workspace.follow_queued_edit(window, cx);
    });
    cx.run_until_parked();
    assert_eq!(editing(&workspace, cx), None);
    assert_eq!(shown(&workspace, cx), format!("the new words\n\n{MINE}"));
    assert_eq!(note(&workspace, cx).as_deref(), Some(LEFT_QUEUE));
    let seen = after(&calls, &[hold(7, true)], cx);
    assert!(!seen.contains(&hold(7, false)), "{seen:?}");
    assert!(named(&seen, "wb_queue_edit").is_empty(), "{seen:?}");
}
}

/// An image added in the edit goes with the rewrite, in one `wb_queue_edit` with the words.
#[gpui_kit::test]
fn an_image_added_in_the_edit_goes_with_the_rewrite(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(false, cx);
    pencil(&workspace, 7, "the old words", cx);
    workspace.update(cx, |workspace, _| {
        workspace.draft.images.push(Attachment {
            id: 1,
            name: "shot.png".into(),
            bytes: Arc::new(vec![1, 2, 3]),
            media_type: Some("image/png"),
            thumbnail: None,
            artifact: None,
        });
    });
    keys("enter", cx);
    let deadline = Instant::now() + Duration::from_secs(5);
    let edit = loop {
        cx.run_until_parked();
        if let Some(edit) = named(&calls.lock().unwrap(), "wb_queue_edit").first() {
            break (*edit).clone();
        }
        assert!(Instant::now() < deadline, "no rewrite: {:?}", calls.lock().unwrap());
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(edit["seq"], 7);
    assert_eq!(edit["text"], "the old words");
    assert_eq!(edit["images"][0]["name"], "shot.png");
    assert_eq!(edit["files"], json!([]));
    // The answer lands: the edit ends as saved, and the queue was let go by the rewrite itself.
    let deadline = Instant::now() + Duration::from_secs(5);
    while editing(&workspace, cx).is_some() {
        assert!(Instant::now() < deadline, "the Save never landed");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fresh(&workspace, cx), Some(7));
    assert_eq!(shown(&workspace, cx), MINE);
    assert!(!calls.lock().unwrap().contains(&hold(7, false)));
}

#[gpui_kit::test]
fn a_refused_rewrite_keeps_the_editor_and_cancel_releases_the_queue(cx: &mut TestAppContext) {
    let (workspace, cx, calls) = workspace(true, cx);
    pencil(&workspace, 7, "the old words", cx);
    type_in(&workspace, "/compact", cx);
    keys("enter", cx);
    assert_eq!(editing(&workspace, cx), Some(7));
    assert_eq!(shown(&workspace, cx), "/compact");
    assert_eq!(
        note(&workspace, cx).as_deref(),
        Some("Run slash commands from the composer.")
    );
    assert_eq!(fresh(&workspace, cx), None);
    keys("escape", cx);
    after(&calls, &[hold(7, true), hold(7, false)], cx);
    assert_eq!(shown(&workspace, cx), MINE);
}

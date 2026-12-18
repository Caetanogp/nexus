//! Images sent with a linked session's message show under it, and a click opens them full size, as the Nexus app's
//! `session-message.tsx` (`MessageImages`). Headless: the fixture of `tool_row_editor_tests.rs`, with one linked message.

use super::*;
use crate::code::Transcript;
use crate::workspace::COPIED_FOR;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::overlay::OverlaySlot;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use core::prelude::v1::test;
use nexus_workbench::event::{Image, Sender, WbEvent};
use std::sync::Arc;

const SESSION: &str = "linked-images";

fn png() -> Image {
    let mut bytes = std::io::Cursor::new(Vec::new());
    ::image::DynamicImage::new_rgb8(32, 20)
        .write_to(&mut bytes, ::image::ImageFormat::Png)
        .unwrap();
    Image {
        media_type: "image/png".into(),
        data: STANDARD.encode(bytes.get_ref()),
        name: Some("chart.png".into()),
    }
}

fn fixture(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    fixture_with_text(cx, "Here are the two charts you asked for.")
}

fn fixture_with_text<'a>(cx: &'a mut TestAppContext, text: &str) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    fixture_with(cx, text, vec![png(), png()])
}

fn fixture_with<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    images: Vec<Image>,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _) = crate::gateway::Gateway::start();
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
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
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace._code_poll = Task::ready(());
        workspace.runner = None;
        workspace.code = None;
        let mut view = crate::workspace::code_view::new_code_view(SESSION.into(), window, cx);
        view.loaded = true;
        workspace.view = View::Code(view);
        workspace.side.fixture_session(SESSION);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    let transcript = Transcript::of(vec![(
        1,
        1,
        WbEvent::User {
            text: text.into(),
            images,
            from: Some(Sender::Session {
                thread_id: "child".into(),
                title: "Chart builder".into(),
            }),
            inbox_ids: vec![],
        },
    )]);
    workspace.update(cx, |workspace, cx| {
        let mut session = crate::workspace::session_keys::tests::session(SESSION);
        session.project_id = "proj".into();
        workspace.projects = vec![crate::code::CodeProject {
            id: "proj".into(),
            name: "proj".into(),
            branch: None,
            pinned: false,
            remotes: Vec::new(),
            sessions: vec![session],
            machine: None,
            added_at: 0,
            empty_workspace: false,
        }];
        if let View::Code(view) = &mut workspace.view {
            view.set(transcript, cx);
        }
        cx.notify();
    });
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[test]
fn only_a_message_landing_now_pops_in() {
    let now = 1_800_000_000_000;
    assert!(arrived_now(now - 200, now), "sent a moment ago: it pops in");
    assert!(
        !arrived_now(now - 60_000, now),
        "loaded with the session: it sits still"
    );
    assert!(!arrived_now(now + 5_000, now), "a clock ahead of ours never pops");
    assert!(!arrived_now(0, now), "no time recorded: it sits still");
}

fn turned(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| match &workspace.view {
        View::Code(view) => view.messages_turned.contains(&(1, None)),
        _ => false,
    })
}

#[gpui_kit::test]
fn a_linked_message_starts_folded_and_its_row_opens_it(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    draw(cx);
    assert!(!turned(&workspace, cx), "a linked message starts folded");
    let folded = cx.debug_bounds("session-message-1").expect("the message's row shows");
    // The row's start, clear of its buttons.
    cx.simulate_click(point(folded.left() + px(4.), folded.center().y), Modifiers::default());
    cx.run_until_parked();
    assert!(turned(&workspace, cx), "a click on the row opens the message");
    draw(cx);
    cx.simulate_click(point(folded.left() + px(4.), folded.center().y), Modifiers::default());
    cx.run_until_parked();
    assert!(!turned(&workspace, cx), "a second click folds it again");
}

#[gpui_kit::test]
fn copy_on_the_row_copies_without_opening_the_message(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    cx.run_until_parked();
    draw(cx);
    let copy = cx.debug_bounds("session-message-copy-1").expect("Copy sits on the row");
    cx.simulate_click(copy.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("Here are the two charts you asked for.")
    );
    assert!(!turned(&workspace, cx), "Copy leaves the fold as it was");
}

#[gpui_kit::test]
fn a_linked_messages_images_show_under_it_and_open_full_size(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    draw(cx);
    assert!(
        cx.debug_bounds("tool-image-0-0").is_none(),
        "a folded message keeps its images inside"
    );
    let row = cx.debug_bounds("session-message-1").expect("the message's row shows");
    cx.simulate_click(point(row.left() + px(4.), row.center().y), Modifiers::default());
    cx.run_until_parked();
    draw(cx);
    let first = cx.debug_bounds("tool-image-0-0").expect("the first image shows");
    let second = cx.debug_bounds("tool-image-0-1").expect("the second image shows");
    assert!(first.right() <= second.left(), "the images sit side by side");
    assert!(workspace.read_with(cx, |workspace, _| workspace.overlay.image_viewer().is_none()));
    cx.simulate_click(second.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.overlay.image_viewer().is_some()),
        "a click opens the image full size"
    );
    // Copy in the viewer's bar puts the image itself on the clipboard, and shows its check for `COPIED_FOR`.
    draw(cx);
    let copy = cx.debug_bounds("image-copy").expect("Copy sits in the viewer's bar");
    cx.simulate_click(copy.center(), Modifiers::default());
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().expect("the clipboard holds the copy");
    assert!(
        matches!(copied.entries(), [gpui_kit::ClipboardEntry::Image(image)] if image.format == gpui_kit::ImageFormat::Png),
        "Copy puts the image on the clipboard as a PNG"
    );
    let shows_copied = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .overlay
                .image_viewer()
                .is_some_and(|viewer| viewer.shows_copied())
        })
    };
    assert!(shows_copied(cx), "Copy shows its check");
    cx.executor().advance_clock(COPIED_FOR);
    cx.run_until_parked();
    assert!(!shows_copied(cx), "the check goes after a moment");
}

#[gpui_kit::test]
fn unfolding_a_long_linked_message_wraps_every_line_inside_the_column(cx: &mut TestAppContext) {
    // 2,000 characters wrap to 3 or more lines in any column narrower than about 4,000 px.
    let long_line = "word ".repeat(400);
    let text = format!("Header line.\n{long_line}\n{long_line}");
    let (_, cx) = fixture_with_text(cx, &text);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    // Draw folded first so the clamped preview populates GPUI's wrapped-line cache.
    draw(cx);
    let preview = cx
        .debug_bounds("session-message-preview-1")
        .expect("the folded preview shows");
    let line_height = preview.size.height / PREVIEW_LINES as f32;
    let row = cx.debug_bounds("session-message-1").expect("the message's row shows");
    cx.simulate_click(point(row.left() + px(4.), row.center().y), Modifiers::default());
    cx.run_until_parked();
    draw(cx);
    let column = cx
        .debug_bounds("session-message-fold-1")
        .expect("the message's fold shows");
    let body = cx
        .debug_bounds("session-message-body-1")
        .expect("the unfolded message body shows");
    assert!(
        body.right() <= column.right() + px(0.5),
        "unfolded text must stay inside the column: body right {:?} > column right {:?}",
        body.right(),
        column.right()
    );
    // Without the `max_lines` cache-key fix, the body reuses the clamped layouts: 4 visual lines.
    // Correctly wrapped, it has the header line and 3 or more lines for each long line.
    let lines = body.size.height / line_height;
    assert!(
        lines >= 7.,
        "unfolded text must wrap every line instead of reusing the clamped preview: {lines} lines"
    );
}

#[test]
fn an_excerpt_is_one_paragraph() {
    assert_eq!(excerpt("a\n\n  b\tc\n"), "a b c");
    assert_eq!(excerpt("one line"), "one line");
}

#[test]
fn only_a_long_or_many_line_text_folds() {
    assert!(!foldable("Done."), "one short line shows whole");
    assert!(!foldable("\n  Done.\n"), "blank lines at its ends do not count");
    assert!(foldable("Done.\nBuild 122 is in."), "two lines fold");
    assert!(foldable(&"word ".repeat(40)), "a long line folds");
    assert_eq!(line_count("\na\nb\n\nc\n"), 4);
}

#[gpui_kit::test]
fn a_folded_many_line_message_shows_two_lines_and_opening_grows_it(cx: &mut TestAppContext) {
    // Eight short lines: before the excerpt, the clamp let every one show while folded.
    let text = (1..=8).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let (workspace, cx) = fixture_with(cx, &text, Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    draw(cx);
    let preview = cx
        .debug_bounds("session-message-preview-1")
        .expect("the folded preview shows");
    assert!(
        preview.size.height <= px(LINE_HEIGHT * PREVIEW_LINES as f32 + 0.5),
        "folded, the preview is at most {PREVIEW_LINES} lines: {:?}",
        preview.size.height
    );
    let folded = cx.debug_bounds("session-message-fold-1").expect("the fold shows");
    let row = cx.debug_bounds("session-message-1").expect("the message's row shows");
    cx.simulate_click(point(row.left() + px(4.), row.center().y), Modifiers::default());
    cx.run_until_parked();
    assert!(turned(&workspace, cx), "a click on the row opens the message");
    draw(cx);
    let body = cx
        .debug_bounds("session-message-body-1")
        .expect("the open message's body shows");
    assert!(
        body.size.height >= px(LINE_HEIGHT * 8. - 0.5),
        "open, every line shows: {:?}",
        body.size.height
    );
    let open = cx.debug_bounds("session-message-fold-1").expect("the fold shows");
    assert!(open.size.height > folded.size.height, "opening the message grows it");
}

#[gpui_kit::test]
fn a_short_message_shows_whole_and_does_not_fold(cx: &mut TestAppContext) {
    let (workspace, cx) = fixture_with(cx, "Build 122 is in.", Vec::new());
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.run_until_parked();
    draw(cx);
    assert!(
        cx.debug_bounds("session-message-body-1").is_some(),
        "a short message shows whole from the start"
    );
    assert!(cx.debug_bounds("session-message-preview-1").is_none());
    let row = cx.debug_bounds("session-message-1").expect("the message's row shows");
    cx.simulate_click(point(row.left() + px(4.), row.center().y), Modifiers::default());
    cx.run_until_parked();
    assert!(!turned(&workspace, cx), "its row has nothing to toggle");
    draw(cx);
    assert!(
        cx.debug_bounds("session-message-body-1").is_some(),
        "a click leaves it whole"
    );
}

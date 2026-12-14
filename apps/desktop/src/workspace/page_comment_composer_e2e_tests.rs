//! Headless, end to end: the comment composer in the card and at the list's foot, as Claude's artifacts have it. Send
//! to Nexus stands for the `@Nexus` chip, is remembered, posts, and is the owner's only; Esc closes the card and then
//! the list; an older build's Ask Nexus marker never shows; the card's … menu deletes the thread.
use super::super::Workspace;
use super::super::navigation::test_backend::BackendProbe;
use super::CardOn;
use super::card_e2e_tests::{answer, card, click, page_says, pin, pinned_thread};
use super::comments_e2e_tests::{comments_path, gateway, posted};
use super::retry_tests::{FRESH, draw, open, workspace};
use crate::gateway::Verb;
use crate::paths::IsolatedAppSettings;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

/// The card's composer: Send to Nexus as it shows (`None` when it does not), and what the field holds.
fn card_composer(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Option<bool>, String) {
    workspace.read_with(cx, |workspace, cx| {
        let (card, _) = workspace.page.as_ref().unwrap().card.as_ref().expect("the card shows");
        let composer = card.read(cx).composer().read(cx);
        (composer.ask_shown(), composer.text(cx))
    })
}

/// A new pin's card, on a page with `comments` that is yours or not.
fn new_pin_card(
    comments: Value,
    owner: bool,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, BackendProbe, &mut VisualTestContext) {
    let backend = gateway(comments.clone());
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": comments, "owner": owner }),
    );
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": pin(), "name": "Home", "point": [220, 160] }),
        cx,
    );
    assert_eq!(card(&workspace, cx).map(|(on, _)| on), Some(CardOn::Draft));
    (workspace, backend, cx)
}

/// The calls the page's comments got, as (verb, path), in order.
fn calls(backend: &BackendProbe) -> Vec<(Verb, String)> {
    backend
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|(verb, path, _)| *verb != Verb::Get && path.starts_with(&comments_path()))
        .map(|(verb, path, _)| (*verb, path.clone()))
        .collect()
}

#[gpui_kit::test]
fn the_chip_and_the_check_stay_in_step_and_are_remembered(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let (workspace, _backend, cx) = new_pin_card(json!([]), true, cx);
    assert_eq!(
        card_composer(&workspace, cx).0,
        Some(true),
        "checked for the owner by default"
    );
    assert!(
        cx.debug_bounds("page-comment-card-chip").is_some(),
        "with its @Nexus chip"
    );

    click("page-comment-card-ask", cx);
    assert_eq!(card_composer(&workspace, cx).0, Some(false));
    assert!(
        cx.debug_bounds("page-comment-card-chip").is_none(),
        "unchecking takes the chip away"
    );
    assert!(!crate::paths::send_comments_to_nexus(), "and is remembered");

    // Typing @Nexus is the chip: it leaves the text and checks Send to Nexus again.
    cx.simulate_input("@Nexus tighten this");
    draw(cx);
    assert_eq!(card_composer(&workspace, cx), (Some(true), "tighten this".into()));
    assert!(cx.debug_bounds("page-comment-card-chip").is_some());
    assert!(crate::paths::send_comments_to_nexus());

    // The next card opens as the last one was left.
    click("page-comment-card-ask", cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": pin(), "name": "Home", "point": [240, 180] }),
        cx,
    );
    assert_eq!(card_composer(&workspace, cx).0, Some(false), "remembered unchecked");
}

#[gpui_kit::test]
fn send_to_nexus_posts_and_asks_nothing_of_gateway(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let (workspace, backend, cx) = new_pin_card(json!([]), true, cx);
    answer(&backend, Verb::Post, comments_path(), pinned_thread());
    // The next read has the new thread.
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": [pinned_thread()], "owner": true }),
    );
    cx.simulate_input("The header is too tall.");
    draw(cx);
    click("page-comment-card-send", cx);
    assert_eq!(
        posted(&backend),
        vec![json!({ "body": "The header is too tall.", "version": 1, "pin": pin() })]
    );
    assert_eq!(
        calls(&backend),
        vec![(Verb::Post, comments_path())],
        "the comment is posted; Nexus runs on this computer (`page_comment_side_e2e_tests.rs`)"
    );
    assert_eq!(
        card(&workspace, cx).map(|(on, _)| on),
        Some(CardOn::Thread("pcm_1".into()))
    );
}

#[gpui_kit::test]
fn unchecked_it_only_posts(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    crate::paths::save_send_comments_to_nexus(false);
    let (_workspace, backend, cx) = new_pin_card(json!([]), true, cx);
    answer(&backend, Verb::Post, comments_path(), pinned_thread());
    cx.simulate_input("Just a note.");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        calls(&backend),
        vec![(Verb::Post, comments_path())],
        "Enter sent it, and nothing asked"
    );
}

#[gpui_kit::test]
fn others_have_no_check_and_never_ask(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let (workspace, backend, cx) = new_pin_card(json!([]), false, cx);
    assert_eq!(card_composer(&workspace, cx).0, None);
    assert!(cx.debug_bounds("page-comment-card-ask").is_none());
    assert!(cx.debug_bounds("page-comment-card-chip").is_none());

    // A typed @Nexus stays text: it asks nothing.
    answer(&backend, Verb::Post, comments_path(), pinned_thread());
    cx.simulate_input("@Nexus please");
    draw(cx);
    assert_eq!(card_composer(&workspace, cx), (None, "@Nexus please".into()));
    click("page-comment-card-send", cx);
    assert_eq!(calls(&backend), vec![(Verb::Post, comments_path())]);
}

#[gpui_kit::test]
fn escape_closes_the_card_then_the_list(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    workspace.update(cx, |workspace, cx| workspace.toggle_page_comments(cx));
    draw(cx);
    click("page-thread-pcm_1", cx);
    assert_eq!(
        card(&workspace, cx),
        Some((CardOn::Thread("pcm_1".into()), true)),
        "the reply field has the keys"
    );

    let shown = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| workspace.page.as_ref().unwrap().comments_shown)
    };
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert_eq!(card(&workspace, cx), None, "Esc closes the card on top");
    assert!(shown(&workspace, cx), "the list stays");

    let field = cx.debug_bounds("page-comments-field").expect("the list has its field");
    cx.simulate_click(field.center(), gpui_kit::Modifiers::none());
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!shown(&workspace, cx), "then the list");
}

#[gpui_kit::test]
fn the_thread_card_hides_old_markers_and_deletes_from_its_menu(cx: &mut TestAppContext) {
    let _settings = IsolatedAppSettings::new();
    let reply = json!({
        "id": "pcm_2", "threadId": "pcm_1", "author": "Ruy", "body": "Asked Nexus to make this change.",
        "chatSessionId": "ses_1", "createdAt": "2026-12-03T10:05:00Z"
    });
    let backend = gateway(json!([pinned_thread(), reply]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin-open", "id": "pcm_1", "point": [240, 180] }),
        cx,
    );
    assert_eq!(card(&workspace, cx), Some((CardOn::Thread("pcm_1".into()), true)));
    let names = workspace.read_with(cx, |workspace, cx| {
        let (rail, _) = workspace.page.as_ref().unwrap().comments.as_ref().unwrap();
        let thread = rail.read(cx).thread("pcm_1").cloned().unwrap();
        thread
            .replies
            .iter()
            .map(super::super::page_comment_rules::byline)
            .collect::<Vec<_>>()
    });
    assert!(
        names.is_empty(),
        "an older build's Ask Nexus marker never shows: {names:?}"
    );
    assert!(
        cx.debug_bounds("page-comment-card-head").is_some(),
        "a pin's card has its breadcrumb"
    );

    // The … menu (its one item, Delete thread): the card stays while it is open.
    click("page-comment-card-more", cx);
    assert!(card(&workspace, cx).is_some());
    cx.simulate_keystrokes("down enter");
    draw(cx);
    let deleted = backend.sent.lock().unwrap().iter().any(|(verb, path, _)| {
        *verb == Verb::Delete && *path == nexus_client::page_comments::comment("pag_1", "pcm_1")
    });
    assert!(deleted, "Delete thread deleted the thread");
}

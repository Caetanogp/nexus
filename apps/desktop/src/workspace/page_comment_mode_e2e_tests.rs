//! Headless, end to end: comment mode, as Claude's artifacts have it. The header's bubble and Alt+C turn it on and off
//! for the open page, which remembers it; the page then takes no clicks, and a click or a drag comments. The doc's
//! messages arrive as its script sends them (a DevTools binding call); clicks and keys are the person's.
use super::super::Workspace;
use super::CardOn;
use super::TogglePageCommentMode;
use super::card_e2e_tests::{answer, card, click, page_says, pinned_thread};
use super::comments_e2e_tests::{comments_path, gateway, posted};
use super::page_canvas;
use super::retry_tests::{FRESH, draw, open, workspace};
use crate::gateway::Verb;
use gpui_kit::{Entity, KeyBinding, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn mode(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, _| workspace.page.as_ref().unwrap().comment_mode)
}

fn scripts(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| workspace.page_comment_scripts(cx))
}

/// A point comment on the doc's "Add one" button, as the doc's script reports a click in comment mode.
fn point_pin() -> Value {
    json!({ "board": "page", "x": 312, "y": 240, "tag": "button", "layer": "button \"Add one\"", "path": "2.1",
            "px": 0.5, "py": 0.5 })
}

#[gpui_kit::test]
fn the_bubble_and_alt_c_turn_comment_mode_on_and_off_and_the_page_remembers(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    cx.update(|_, cx| cx.bind_keys([KeyBinding::new("alt-c", TogglePageCommentMode, Some("Workspace"))]));
    open(&workspace, FRESH, cx);
    assert!(!mode(&workspace, cx), "off until the person turns it on");

    click("page-comment-mode", cx);
    assert!(mode(&workspace, cx));
    assert!(crate::paths::comment_mode("pag_1"), "remembered for this page");
    assert!(
        workspace.read_with(cx, |workspace, _| !workspace.page.as_ref().unwrap().comments_shown),
        "the mode does not open the list"
    );

    cx.simulate_keystrokes("alt-c");
    draw(cx);
    assert!(!mode(&workspace, cx), "Alt+C turns it off");
    assert!(!crate::paths::comment_mode("pag_1"));
    cx.simulate_keystrokes("alt-c");
    draw(cx);
    assert!(mode(&workspace, cx), "and on again");

    // The page opens again in the mode the person left it in.
    open(&workspace, FRESH, cx);
    assert!(mode(&workspace, cx));
}

#[gpui_kit::test]
fn the_list_opens_from_the_chevron_and_leaves_the_mode_alone(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    // Someone else's thread: the person's own comments are not news.
    let mut theirs = pinned_thread();
    theirs["mine"] = json!(false);
    let backend = gateway(json!([theirs]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    // Someone wrote since the person last looked.
    assert!(cx.debug_bounds("page-comments-unread").is_some(), "the blue dot");

    workspace.update(cx, |workspace, cx| workspace.toggle_page_comments(cx));
    draw(cx);
    assert!(cx.debug_bounds("page-comments-list").is_some());
    assert!(!mode(&workspace, cx), "opening the list does not turn the mode on");
    assert!(cx.debug_bounds("page-comments-unread").is_none(), "seen");
    assert!(
        cx.debug_bounds("page-comments-more").is_some(),
        "the chevron holds the list"
    );
}

#[gpui_kit::test]
fn mode_off_leaves_the_pages_clicks_alone(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    // What the app runs in the page: the mode first, off.
    assert_eq!(scripts(&workspace, cx).first(), Some(&page_canvas::comment_mode(false)));
    click("page-comment-mode", cx);
    assert_eq!(scripts(&workspace, cx).first(), Some(&page_canvas::comment_mode(true)));
    click("page-comment-mode", cx);
    assert_eq!(scripts(&workspace, cx).first(), Some(&page_canvas::comment_mode(false)));
}

#[gpui_kit::test]
fn the_pins_show_only_in_comment_mode(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    let shown = |scripts: Vec<String>| scripts.iter().any(|script| script.contains(r#"\"avatars\":[\"AR\"]"#));

    let off = scripts(&workspace, cx);
    assert!(!shown(off.clone()), "mode off: no pins on the page: {off:?}");
    assert!(off.iter().any(|script| script.contains(r#"\"pins\":[]"#)), "{off:?}");
    click("page-comment-mode", cx);
    assert!(shown(scripts(&workspace, cx)), "mode on: the thread's pin shows");
    click("page-comment-mode", cx);
    assert!(!shown(scripts(&workspace, cx)), "and goes with the mode");
}

#[gpui_kit::test]
fn a_pin_from_the_designs_own_comment_tool_turns_the_mode_on(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    assert!(!mode(&workspace, cx));

    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": point_pin(), "point": [312, 240] }),
        cx,
    );
    assert!(mode(&workspace, cx), "placing a pin is commenting");
    assert_eq!(card(&workspace, cx), Some((CardOn::Draft, true)));
    let pins = scripts(&workspace, cx);
    assert!(
        pins.iter().any(|script| script.contains(r#"\"id\":\"new\""#)),
        "{pins:?}"
    );
}

#[gpui_kit::test]
fn a_click_in_comment_mode_posts_a_point_comment_named_by_what_was_clicked(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    click("page-comment-mode", cx);

    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": point_pin(), "name": "button \"Add one\"",
                "point": [312, 240] }),
        cx,
    );
    assert_eq!(card(&workspace, cx), Some((CardOn::Draft, true)));
    let head = cx.debug_bounds("page-comment-card-head");
    assert!(head.is_some(), "the card names the page and the button");
    // The pin being placed is drawn pending.
    let pins = scripts(&workspace, cx);
    assert!(
        pins.iter().any(|script| script.contains(r#"\"id\":\"new\""#)),
        "{pins:?}"
    );

    cx.simulate_input("Make it bigger.");
    let thread = json!({ "id": "pcm_2", "body": "Make it bigger.", "author": "Ana Ruiz", "mine": true,
                         "pin": point_pin(), "version": 1, "createdAt": "2026-12-04T10:00:00Z" });
    answer(&backend, Verb::Post, comments_path(), thread.clone());
    answer(
        &backend,
        Verb::Get,
        comments_path(),
        json!({ "comments": [thread], "owner": false }),
    );
    click("page-comment-card-send", cx);
    assert_eq!(
        posted(&backend),
        vec![json!({ "body": "Make it bigger.", "version": 1, "pin": point_pin() })]
    );
}

#[gpui_kit::test]
fn a_drag_in_comment_mode_opens_a_passage_card_under_the_selection(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    click("page-comment-mode", cx);
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "quote-pick", "quote": "placeholder artifact", "prefix": "This is a ",
                "suffix": ".", "at": [300, 200] }),
        cx,
    );
    assert_eq!(card(&workspace, cx), Some((CardOn::Draft, true)));
    let at = cx.debug_bounds("page-comment-card").expect("the card shows");
    let page = cx.debug_bounds("page-comments").expect("the header shows").bottom();
    // The page's pixels start under the header: 8 px under the selection's end.
    assert!(at.top() > page + gpui_kit::px(200.), "{at:?}");
}

#[gpui_kit::test]
fn pins_carry_avatars_and_a_hover_shows_the_threads_preview(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([pinned_thread()]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    click("page-comment-mode", cx);
    let pins = scripts(&workspace, cx);
    assert!(
        pins.iter().any(|script| script.contains(r#"\"avatars\":[\"AR\"]"#)),
        "Ana Ruiz's pin shows her initials: {pins:?}"
    );

    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin-hover", "id": "pcm_1", "point": [260, 120] }),
        cx,
    );
    assert!(
        cx.debug_bounds("page-pin-preview").is_some(),
        "the preview opens on hover"
    );
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin-leave", "id": "pcm_1" }),
        cx,
    );
    assert!(
        cx.debug_bounds("page-pin-preview").is_none(),
        "and goes when the pointer leaves"
    );

    // A click opens the thread's card; its pin's hover then shows no preview over it.
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin-open", "id": "pcm_1", "point": [260, 120] }),
        cx,
    );
    assert_eq!(
        card(&workspace, cx).map(|(on, _)| on),
        Some(CardOn::Thread("pcm_1".into()))
    );
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin-hover", "id": "pcm_1", "point": [260, 120] }),
        cx,
    );
    assert!(cx.debug_bounds("page-pin-preview").is_none());
}

#[gpui_kit::test]
fn escape_from_the_page_closes_the_card_then_leaves_the_mode(cx: &mut TestAppContext) {
    let _settings = crate::paths::IsolatedAppSettings::new();
    let backend = gateway(json!([]));
    let (workspace, cx) = workspace(cx, &backend);
    open(&workspace, FRESH, cx);
    click("page-comment-mode", cx);
    page_says(
        &workspace,
        json!({ "nexusDesign": 1, "type": "pin", "pin": point_pin(), "point": [312, 240] }),
        cx,
    );
    assert!(card(&workspace, cx).is_some());
    page_says(&workspace, json!({ "nexusDesign": 1, "type": "escape" }), cx);
    assert_eq!(card(&workspace, cx), None);
    assert!(mode(&workspace, cx));
    page_says(&workspace, json!({ "nexusDesign": 1, "type": "escape" }), cx);
    assert!(!mode(&workspace, cx));
}

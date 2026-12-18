use super::*;
use crate::workspace::action_card::tests::{draw, with_runner};
use core::prelude::v1::test;

#[gpui_kit::test]
fn a_review_keeps_composer_focus_and_escape_only_protects_its_origin(cx: &mut TestAppContext) {
    with_runner(cx, false, |workspace, cx, sent| {
        workspace.update_in(cx, |workspace, window, cx| {
            for session in &mut workspace.projects[0].sessions {
                session.action_requests.clear();
                session.status = crate::code::Status::Running;
            }
            workspace.composer.text.focus_handle(cx).focus(window, cx);
            crate::windows::acp_review::show_test_card(workspace, window, cx);
        });
        draw(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            assert!(window_card(workspace, cx).unwrap().read(cx).presented);
            assert!(workspace.composer.text.focus_handle(cx).is_focused(window));
            let escape = Keystroke::parse("escape").unwrap();
            workspace.on_keystroke(&escape, window, cx);
            assert!(sent().is_empty(), "Esc keeps the proposing turn running");

            let View::Code(view) = &mut workspace.view else {
                unreachable!()
            };
            view.id = "other".into();
            workspace.on_keystroke(&escape, window, cx);
            assert_eq!(sent(), [serde_json::json!({"threadId": "other"})]);
        });
    });
}

//! A message the core did not take while another session is open goes back to its own session's draft. The
//! clipboard keeps what the person copied, and the open composer shows no note about another session.

use std::rc::Rc;

use gpui_kit::{ClipboardItem, TestAppContext};

use crate::code_run::CodeEvent;
use crate::workspace::first_connection_tests::{LOCAL_SCOPE, fixture};

#[gpui_kit::test]
fn an_unsent_message_goes_back_to_its_own_session_and_leaves_the_clipboard(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    let data = tempfile::tempdir().unwrap();
    let (runner, _events) = crate::code_run::test_runner(data.path().to_path_buf(), LOCAL_SCOPE);
    let (workspace, cx) = fixture(cx, "http://127.0.0.1:9", Rc::new(runner));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.local_mode.opt_in = crate::local_providers_opt_in::enabled_for_test();
        workspace.local_mode.isolated = true;
        workspace.continue_without_account(window, cx);
        workspace.runner = None;
        workspace.open_code("session-a", window, cx);
        workspace.open_code("session-b", window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value("For session B.", window, cx));
        cx.write_to_clipboard(ClipboardItem::new_string("copied by the person".into()));
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        let unsent = CodeEvent::Unsent {
            thread_id: "session-a".into(),
            message_id: None,
            text: "Hello A".into(),
            attachments: Default::default(),
            error: "Nexus is restarting for an update.".into(),
        };
        workspace.on_code_events(vec![unsent], window, cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
            Some("copied by the person"),
            "the clipboard keeps what the person copied"
        );
        assert_eq!(workspace.composer.text.read(cx).value().as_str(), "For session B.");
        assert!(
            workspace.composer.state(cx).note.is_none(),
            "no note about another session"
        );
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| workspace.open_code("session-a", window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_str(), "Hello A");
        let problem = workspace.draft_problem(cx).map(|p| p.to_string());
        assert!(
            problem
                .as_deref()
                .is_some_and(|p| p.contains("restarting for an update")),
            "{problem:?}"
        );
    });
}

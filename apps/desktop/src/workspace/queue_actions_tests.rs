use crate::code_run::CodeEvent;
use crate::workspace::View;
use crate::workspace::code_start_tests::starting;
use gpui_kit::TestAppContext;
use std::time::Duration;

const ERROR: &str = "That message is no longer waiting.";

/// A failed Send now on a queued row: the row takes presses again, and the note goes after a few seconds.
#[gpui_kit::test]
fn a_queued_rows_failure_note_goes_after_a_few_seconds(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = starting(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let View::Code(view) = &mut workspace.view else {
            panic!("the Code view is open");
        };
        view.dock.acting.insert(4);
        workspace.on_code_events(vec![CodeEvent::Failed(ERROR.into())], window, cx);
        let View::Code(view) = &workspace.view else {
            panic!("the Code view is open");
        };
        assert!(view.dock.acting.is_empty(), "the row takes presses again");
        assert_eq!(workspace.composer.state(cx).note.as_deref(), Some(ERROR));
    });
    cx.executor()
        .advance_clock(nexus_desktop_composer::PASSING_NOTE_FOR + Duration::from_millis(100));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert_eq!(workspace.composer.state(cx).note, None, "the note went");
    });
}

/// A Send now that went through: the row is not left dimmed and deaf while it waits for its turn.
#[gpui_kit::test]
fn an_answered_queue_action_lets_the_rows_take_presses_again(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = starting(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        let View::Code(view) = &mut workspace.view else {
            panic!("the Code view is open");
        };
        view.dock.acting.insert(4);
        workspace.on_code_events(vec![CodeEvent::Changed], window, cx);
        let View::Code(view) = &workspace.view else {
            panic!("the Code view is open");
        };
        assert!(view.dock.acting.is_empty());
    });
}

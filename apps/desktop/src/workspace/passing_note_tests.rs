//! Notes over the composer: the answer to one action passes after a few seconds (`ComposerFrame::pass_note`); a note
//! about what still holds stays until the person types or its state changes.
use super::code_start_tests::starting;
use super::slash::Action;
use crate::code_run::CodeEvent;
use gpui_kit::TestAppContext;
use nexus_desktop_composer::PASSING_NOTE_FOR;
use std::time::Duration;

const ERROR: &str = "The session could not be renamed.";

/// A failed command (approve, stop, rename): its note goes after a few seconds, with no key pressed.
#[gpui_kit::test]
fn a_failed_commands_note_goes_after_a_few_seconds(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = starting(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.on_code_events(vec![CodeEvent::Failed(ERROR.into())], window, cx);
        assert_eq!(workspace.composer.state(cx).note.as_deref(), Some(ERROR));
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(PASSING_NOTE_FOR - Duration::from_millis(100));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.state(cx).note.as_deref(),
            Some(ERROR),
            "it shows for a while"
        );
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert_eq!(workspace.composer.state(cx).note, None, "then it goes");
    });
}

/// A note that came after a passing one is not taken away with it.
#[gpui_kit::test]
fn a_later_note_outlives_the_passing_one(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = starting(cx);
    for _ in 0..2 {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.on_code_events(vec![CodeEvent::Failed(ERROR.into())], window, cx);
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3));
    }
    // The first note's time is up (6 s), the second's is not (3 s).
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert_eq!(
            workspace.composer.state(cx).note.as_deref(),
            Some(ERROR),
            "the second note keeps its own few seconds"
        );
    });
}

/// A send blocked until the person acts (no session to compact yet, or a turn still running): its note stays.
#[gpui_kit::test]
fn a_blocked_commands_note_stays(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let (workspace, cx, _) = starting(cx);
    let note = workspace.update(cx, |workspace, cx| {
        workspace.session_command(Action::Compact, None, cx);
        workspace.composer.state(cx).note.clone()
    });
    assert!(note.is_some(), "the refused command says why");
    cx.executor().advance_clock(PASSING_NOTE_FOR * 3);
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert_eq!(workspace.composer.state(cx).note, note, "the note stays");
    });
}

//! The chat's transcript is a cached pane of its own: a caret blink in the composer leaves it be, and a change to
//! the chat draws it again.
use super::{Probe, ask, complete, delta, fixture, named};
use crate::workspace::View;
use crate::workspace::pane::{Region, drawn};
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn a_caret_blink_draws_the_composer_and_not_the_transcript(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An answer");
    complete(&probe, &a, "An answer");
    cx.run_until_parked();
    let composer = workspace.read_with(cx, |workspace, _| {
        assert!(matches!(workspace.view, View::Chat));
        workspace.composer.text.clone()
    });
    let transcript = drawn::count(Region::ChatTranscript);
    let center = drawn::count(Region::Center);
    assert!(transcript > 0, "the chat drew its transcript pane");

    // A blink: the composer's text box draws again.
    composer.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        drawn::count(Region::Center) > center,
        "the main area around the composer draws again"
    );
    assert_eq!(
        drawn::count(Region::ChatTranscript),
        transcript,
        "a blink keeps the transcript"
    );

    // A change to the Workspace draws the transcript again.
    workspace.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let transcript_after_change = drawn::count(Region::ChatTranscript);
    assert!(
        transcript_after_change > transcript,
        "a Workspace change draws the transcript"
    );

    // So does the main area told to draw again on its own, as a streamed answer is.
    let center = workspace.read_with(cx, |workspace, _| workspace.panes.clone().expect("panes"));
    center.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        drawn::count(Region::ChatTranscript) > transcript_after_change,
        "the main area's own redraw reaches its transcript"
    );

    // And so does a change to the chat's entries alone, with no Workspace or main area notify.
    // GPUI also draws a notified view's parents, so the main area draws again too.
    let transcript = drawn::count(Region::ChatTranscript);
    let entries = workspace.read_with(cx, |workspace, _| workspace.open_chat.entries_entity().clone());
    entries.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        drawn::count(Region::ChatTranscript) > transcript,
        "the transcript follows its entries"
    );
}

/// The transcript holds the chat's entries while it draws (`transcript/view.rs`). A row with the message editor open
/// counts the answers after it from those entries; reading them through the Workspace there would panic.
#[gpui_kit::test]
fn a_sent_question_opened_for_an_edit_draws_its_editor(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An answer");
    complete(&probe, &a, "An answer");
    cx.run_until_parked();
    let transcript = drawn::count(Region::ChatTranscript);
    workspace.update_in(cx, |workspace, window, cx| {
        let question = workspace.open_chat.entries(cx)[0].id;
        workspace.start_chat_edit(question, window, cx);
        assert!(workspace.chat_edits.rewind.is_some(), "the editor opened");
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    assert!(
        drawn::count(Region::ChatTranscript) > transcript,
        "the transcript drew the open editor"
    );
}

/// The chat's list follows its entries where the transcript draws (`Workspace::sync_chat_list`): an entry added with
/// no Workspace notify still gets its row, and the tail stays last.
#[gpui_kit::test]
fn an_entry_added_alone_gets_its_row_in_the_list(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An answer");
    complete(&probe, &a, "An answer");
    cx.run_until_parked();
    let (items, entries) = workspace.read_with(cx, |workspace, cx| {
        (
            workspace.chat_list.list.item_count(),
            workspace.open_chat.entries(cx).len(),
        )
    });
    assert_eq!(items, entries + 1, "one row per entry, then the tail");

    // Only the entries change (no Workspace notify): the transcript draws again and its list takes the new entry.
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat.push_new(cx, |id, _| {
            crate::workspace::transcript::Entry::user(id, "Another question".into())
        });
    });
    cx.run_until_parked();
    let (items, entries_now) = workspace.read_with(cx, |workspace, cx| {
        (
            workspace.chat_list.list.item_count(),
            workspace.open_chat.entries(cx).len(),
        )
    });
    assert_eq!(entries_now, entries + 1);
    assert_eq!(items, entries_now + 1, "the new entry has its row");
}

/// A streamed token reaches the transcript through the answer's text view once its text is parsed, not through the
/// chat's entries and not by telling the main area to draw again. GPUI draws the transcript's parents with it, so the
/// main area still draws the frame.
#[gpui_kit::test]
fn a_streamed_token_tells_the_answer_and_not_the_entries_or_the_main_area(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    // Held still, the new chat's handover, the caret and the composer's looping marks draw nothing on the wall clock:
    // the frames below are the tokens' alone (`the_composers_marks_tick_without_the_composer` covers the marks).
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    cx.run_until_parked();
    // The first frame the composer draws cached lays it out once, to keep; the tokens after it reuse that.
    delta(&probe, &a, " answer");
    cx.run_until_parked();
    let (center, entries) = workspace.read_with(cx, |workspace, _| {
        (
            workspace.panes.clone().expect("panes"),
            workspace.open_chat.entries_entity().clone(),
        )
    });
    let told = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let _watch = cx.update(|_, cx| {
        let (main, entries_told) = (told.clone(), told.clone());
        (
            cx.observe(&center, move |_, _| main.set((main.get().0 + 1, main.get().1))),
            cx.observe(&entries, move |_, _| {
                entries_told.set((entries_told.get().0, entries_told.get().1 + 1))
            }),
        )
    });
    let transcript = drawn::count(Region::ChatTranscript);
    let main = drawn::count(Region::Center);
    let composer = drawn::count(Region::Composer);

    delta(&probe, &a, " here");
    cx.run_until_parked();
    let (main_told, entries_told) = told.get();
    assert_eq!(main_told, 0, "the token does not tell the main area");
    assert_eq!(
        entries_told, 0,
        "the token only adds text: the answer's text view tells the transcript"
    );
    assert_eq!(
        drawn::count(Region::ChatTranscript),
        transcript + 1,
        "the transcript draws the token once, with its text parsed"
    );
    assert!(
        drawn::count(Region::Center) > main,
        "the main area draws with it, as its parent"
    );
    assert_eq!(
        drawn::count(Region::Composer),
        composer,
        "the composer did not change: it keeps its cached layout and paint"
    );
    let shown = workspace.read_with(cx, |workspace, cx| {
        workspace
            .open_chat
            .entries(cx)
            .last()
            .map(|entry| entry.streamed.clone())
    });
    assert_eq!(shown.as_deref(), Some("An answer here"));
}

/// A token that changes more than the answer's text still tells the entries: the first text after a web search ends
/// the search's line.
#[gpui_kit::test]
fn a_token_that_ends_a_web_search_tells_the_entries(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    probe.reply(&a, crate::gateway::Event::SearchingWeb { turn: a.turn });
    cx.run_until_parked();
    let entries = workspace.read_with(cx, |workspace, _| workspace.open_chat.entries_entity().clone());
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let _watch = cx.update(|_, cx| {
        let told = told.clone();
        cx.observe(&entries, move |_, _| told.set(told.get() + 1))
    });

    delta(&probe, &a, " answer");
    cx.run_until_parked();
    assert!(told.get() > 0, "the entries are told the search ended");
    let searching = workspace.read_with(cx, |workspace, cx| {
        workspace.open_chat.entries(cx).last().map(|entry| entry.searching_web)
    });
    assert_eq!(searching, Some(false));
}

/// The transcript follows the streaming answer's text view, and lets it go when the answer ends.
#[gpui_kit::test]
fn the_transcript_follows_only_the_streaming_answer(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    cx.run_until_parked();
    let following = |workspace: &gpui_kit::Entity<crate::workspace::Workspace>,
                     cx: &mut gpui_kit::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.transcripts.chat_follows_answer(cx))
    };
    assert!(following(&workspace, cx), "the streaming answer is followed");
    complete(&probe, &a, "An answer");
    cx.run_until_parked();
    assert!(!following(&workspace, cx), "an ended answer is not");
}

/// A cached composer still draws when what it shows changes: the Workspace's state, or its own text.
#[gpui_kit::test]
fn the_cached_composer_draws_when_the_workspace_or_its_text_changes(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    cx.run_until_parked();

    let composer = drawn::count(Region::Composer);
    workspace.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        drawn::count(Region::Composer) > composer,
        "a Workspace change draws the composer"
    );

    let composer = drawn::count(Region::Composer);
    let height =
        |cx: &mut gpui_kit::VisualTestContext| cx.debug_bounds("composer-stack").expect("the composer").size.height;
    let one_line = height(cx);
    let text = workspace.read_with(cx, |workspace, _| workspace.composer.text.clone());
    cx.update(|window, cx| text.update(cx, |text, cx| text.set_value("one\ntwo\nthree\nfour", window, cx)));
    cx.run_until_parked();
    assert!(
        drawn::count(Region::Composer) > composer,
        "typed text draws the composer"
    );
    assert!(height(cx) > one_line, "the composer grows with its text");
}

/// While a chat answers, the activity pill's dot breathes and Stop's arc turns. In the chat's dock their own view paints
/// them over the composer's places, so a tick draws that view and the composer keeps its cached layout and paint.
#[gpui_kit::test]
fn the_composers_marks_tick_without_the_composer(cx: &mut TestAppContext) {
    use crate::workspace::composer_marks::Mark;
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    let a = ask(&workspace, cx, &probe, "Question");
    named(&probe, &a, "a");
    delta(&probe, &a, "An");
    cx.run_until_parked();
    // Each tick told only the marks' view: the composer draws for none of them.
    let marks = workspace.read_with(cx, |workspace, _| workspace.composer.marks_view.clone());
    let tick = |cx: &mut gpui_kit::VisualTestContext| {
        marks.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    };
    // The new chat's handover moves the composer on the wall clock, and hides the pill for its first part. The caret
    // blinks on the wall clock too. Let the one end and take the focus from the other. The composer then draws in its
    // final state, and the activity pill then opens in width on the wall clock (`motion::reveal_width`), asking for a
    // frame while it moves. Tick, a little apart, until it stops drawing.
    std::thread::sleep(std::time::Duration::from_secs_f32(
        2. * crate::workspace::launch_motion::END,
    ));
    cx.update(|window, cx| window.blur(cx));
    let mut settled = false;
    for _ in 0..60 {
        let before = drawn::count(Region::Composer);
        std::thread::sleep(std::time::Duration::from_millis(25));
        tick(cx);
        if drawn::count(Region::Composer) == before {
            settled = true;
            break;
        }
    }
    assert!(settled, "the composer settles after the handover");
    let (dot, arc) = workspace.read_with(cx, |workspace, _| {
        (
            workspace.composer.marks.placed(Mark::Dot),
            workspace.composer.marks.placed(Mark::Arc),
        )
    });
    let composer = cx.debug_bounds("composer-stack").expect("the composer");
    assert!(
        dot.is_some_and(|dot| composer.contains(&dot.center())),
        "the breathing dot is left to its own view, over the composer"
    );
    assert!(
        arc.is_some_and(|arc| composer.contains(&arc.center())),
        "and so is Stop's turning arc"
    );

    let drawn = drawn::count(Region::Composer);
    for _ in 0..3 {
        tick(cx);
    }
    assert_eq!(
        drawn::count(Region::Composer),
        drawn,
        "a tick of the marks draws their view, not the composer"
    );
}

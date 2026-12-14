//! A streamed token lays out only the answer it grows: the settled messages above it keep their cached views
//! (`transcript/settled_row.rs`). Anything else that changes the window draws them again.
use super::{Probe, ask, delta, fixture, named};
use crate::workspace::Entry;
use crate::workspace::pane::{Region, drawn};
use gpui_kit::TestAppContext;

const HISTORY: usize = 6;

#[gpui_kit::test]
fn a_streamed_token_leaves_the_settled_messages_cached(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let (workspace, cx) = fixture(cx, &probe);
    // Motion reduced: the new question's arrival does not animate its row while the tokens come.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    workspace.update(cx, |workspace, cx| {
        let entries = (1..=HISTORY)
            .map(|id| {
                if id % 2 == 1 {
                    Entry::user(id, format!("Question {id}"))
                } else {
                    Entry::answer(
                        id,
                        &format!("An answer with `code` and a [link](https://example.test/{id})."),
                        false,
                        cx,
                    )
                }
            })
            .collect();
        workspace.open_chat.set_entries(entries, cx);
        workspace.open_chat.set_next_id(HISTORY, cx);
    });
    let asked = ask(&workspace, cx, &probe, "Question");
    named(&probe, &asked, "a");
    delta(&probe, &asked, "w");
    cx.run_until_parked();
    // A few tokens first, so every settled message is measured at the list's width.
    for _ in 0..3 {
        delta(&probe, &asked, "w");
        cx.run_until_parked();
    }
    let rows = workspace.read_with(cx, |workspace, cx| workspace.transcripts.chat_settled_rows(cx));
    assert!(rows > HISTORY, "the history and the new question are settled: {rows}");
    let (settled, transcript) = (drawn::count(Region::SettledRow), drawn::count(Region::ChatTranscript));

    // Tokens that grow one word keep the answer's height, so the messages above it keep their place.
    for _ in 0..10 {
        delta(&probe, &asked, "w");
        cx.run_until_parked();
    }
    assert!(
        drawn::count(Region::ChatTranscript) >= transcript + 10,
        "each token draws the transcript"
    );
    assert_eq!(
        drawn::count(Region::SettledRow),
        settled,
        "a token draws no settled message again"
    );
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.open_chat.entries(cx).last().expect("answer").streamed,
            "w".repeat(14)
        );
    });

    // A change to the Workspace (the theme, a copy check, the find bar) can change any message: they all draw again.
    workspace.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        drawn::count(Region::SettledRow) >= settled + rows,
        "a Workspace change draws the settled messages again"
    );
}

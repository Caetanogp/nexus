use nexus_resources::breakdown::Usage;

use super::*;
use crate::host::SessionRow;
use crate::session_list::State;

#[test]
fn a_click_picks_and_drops() {
    let mut selection = Selection::default();
    selection.toggle("a");
    assert!(selection.has("a"));
    selection.toggle("a");
    assert!(selection.is_empty());
}

#[test]
fn shift_click_picks_the_range_from_the_last_click() {
    let shown = ["a", "b", "c", "d"];
    let mut selection = Selection::default();
    selection.toggle("d");
    selection.range("b", &shown);
    assert_eq!(
        selection.picked.iter().map(String::as_str).collect::<Vec<_>>(),
        vec!["b", "c", "d"]
    );
    // With no anchor in view, a Shift-click picks only its row.
    let mut fresh = Selection::default();
    fresh.range("c", &shown);
    assert_eq!(fresh.picked.len(), 1);
}

#[test]
fn the_header_box_picks_all_then_none() {
    let shown = ["a", "b"];
    let mut selection = Selection::default();
    assert_eq!(selection.header(&shown), HeaderBox::None);
    selection.toggle("a");
    assert_eq!(selection.header(&shown), HeaderBox::Mixed);
    selection.header_click(&shown);
    assert_eq!(selection.header(&shown), HeaderBox::All);
    selection.header_click(&shown);
    assert!(selection.is_empty());
}

#[test]
fn rows_that_leave_the_list_leave_the_selection() {
    let mut selection = Selection::default();
    selection.toggle("a");
    selection.toggle("gone");
    selection.keep_only(&["a", "b"]);
    assert_eq!(selection.picked.len(), 1);
    assert_eq!(selection.anchor, None);
}

fn line(id: &str, state: State, rss_mb: u32, worktree: Option<u64>) -> Line {
    Line {
        row: SessionRow {
            id: id.into(),
            ..SessionRow::default()
        },
        state,
        detail: String::new(),
        usage: Usage {
            rss_mb,
            ..Usage::default()
        },
        worktree,
        ..Line::default()
    }
}

#[test]
fn the_bar_says_what_stopping_frees_and_what_the_worktrees_hold() {
    let loaded = line("a", State::Loaded(None), 1024, Some(2 * 1024 * 1024 * 1024));
    let stopped = line("b", State::Stopped, 0, Some(1024 * 1024 * 1024));
    assert_eq!(
        bar_words(&[&loaded, &stopped]),
        (
            "2 selected".to_string(),
            "Stopping frees 1.0 GB of memory · their worktrees hold 3.0 GB".to_string()
        )
    );
    assert_eq!(bar_words(&[&stopped]).1, "their worktrees hold 1.0 GB");
}

use std::time::{Duration, Instant};

use super::*;

fn rows(keys: &[&str]) -> Vec<(String, String)> {
    keys.iter().map(|key| (key.to_string(), key.to_string())).collect()
}

fn keys(entries: &[Entry<String>]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Here(key) => key.clone(),
            Entry::Going(key, _) => format!("-{key}"),
        })
        .collect()
}

#[test]
fn a_row_that_leaves_stays_where_it_was_until_it_has_gone() {
    let start = Instant::now();
    let mut list = Leaving::default();
    assert!(!list.update("all", rows(&["a", "b", "c"]), start, true));
    assert!(list.update("all", rows(&["a", "c"]), start, true));
    assert_eq!(keys(&list.entries()), ["a", "-b", "c"]);
    let later = start + leave_time() + Duration::from_millis(1);
    assert!(!list.update("all", rows(&["a", "c"]), later, true));
    assert_eq!(keys(&list.entries()), ["a", "c"]);
}

#[test]
fn a_new_view_or_less_motion_lets_rows_go_at_once() {
    let start = Instant::now();
    let mut list = Leaving::default();
    list.update("all", rows(&["a", "b"]), start, true);
    assert!(!list.update("working", rows(&["a"]), start, true));
    assert_eq!(keys(&list.entries()), ["a"]);
    list.update("working", rows(&["a", "b"]), start, false);
    assert!(!list.update("working", rows(&["a"]), start, false));
    assert_eq!(keys(&list.entries()), ["a"]);
}

#[test]
fn a_row_that_comes_back_is_not_also_leaving() {
    let start = Instant::now();
    let mut list = Leaving::default();
    list.update("all", rows(&["a", "b"]), start, true);
    list.update("all", rows(&["a"]), start, true);
    list.update("all", rows(&["a", "b"]), start, true);
    assert_eq!(keys(&list.entries()), ["a", "b"]);
}

#[test]
fn a_leaving_row_fades_then_folds() {
    assert_eq!(leave_shape(0.), (1., 1.));
    let fade = nexus_desktop_ui::motion::UI_EXIT.as_secs_f32() / leave_time().as_secs_f32();
    let (opacity, height) = leave_shape(fade);
    assert_eq!(opacity, 0.);
    assert_eq!(height, 1., "the fold starts once the fade ends");
    assert_eq!(leave_shape(1.), (0., 0.));
}

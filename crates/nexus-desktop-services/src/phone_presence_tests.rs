use std::time::{Duration, Instant};

use super::*;

fn seen(idle_secs: u64, locked: bool) -> Option<Seen> {
    Some(Seen {
        idle: Duration::from_secs(idle_secs),
        locked,
    })
}

#[test]
fn the_person_is_here_after_recent_input_on_an_unlocked_screen() {
    assert_eq!(active(seen(5, false)), Some(true));
    assert_eq!(active(seen(119, false)), Some(true));
    assert_eq!(active(seen(120, false)), Some(false), "two minutes without input");
    assert_eq!(active(seen(5, true)), Some(false), "a locked screen");
    assert_eq!(active(None), None, "the OS does not say");
}

#[test]
fn a_person_who_comes_is_told_at_once_and_again_each_minute() {
    let start = Instant::now();
    assert_eq!(next(Told::Nothing, Some(true), start), Some(true));
    assert_eq!(next(Told::Away, Some(true), start), Some(true), "back after leaving");
    let told = after(Told::Nothing, true, true, start);
    assert_eq!(next(told, Some(true), start + Duration::from_secs(45)), None);
    assert_eq!(
        next(told, Some(true), start + REPEAT),
        Some(true),
        "before Gateway's hold ends"
    );
}

#[test]
fn a_person_who_leaves_is_told_once_and_then_nothing() {
    let start = Instant::now();
    let here = Told::Active { at: start };
    assert_eq!(next(here, Some(false), start), Some(false));
    let told = after(here, false, true, start);
    assert_eq!(next(told, Some(false), start + REPEAT * 5), None);
    // A failed `false` is not sent again: Gateway's hold of the `true` ends by itself.
    assert_eq!(after(here, false, false, start), Told::Away);
}

#[test]
fn a_true_that_failed_goes_again_at_the_next_check() {
    let start = Instant::now();
    let told = after(Told::Nothing, true, false, start);
    assert_eq!(told, Told::Nothing);
    assert_eq!(next(told, Some(true), start + POLL), Some(true));
}

#[test]
fn nothing_is_told_where_the_os_does_not_say() {
    let start = Instant::now();
    assert_eq!(next(Told::Nothing, None, start), None);
    assert_eq!(
        next(Told::Active { at: start }, None, start),
        Some(false),
        "unknown is never active"
    );
}

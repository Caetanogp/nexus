// Not `super::*`: GPUI's prelude brings its own `test` attribute.
use std::time::Duration;

use super::{is_cut, timing};
use crate::motion::{TOOLTIP_DELAY, TOOLTIP_HANDOFF};

#[test]
fn the_first_tooltip_waits_about_a_second() {
    assert_eq!(TOOLTIP_DELAY, Duration::from_secs(1));
    assert_eq!(timing().delay(None, None), TOOLTIP_DELAY);
}

#[test]
fn the_next_tooltip_shows_at_once_while_one_shows() {
    assert_eq!(timing().delay(None, Some(Duration::ZERO)), Duration::ZERO);
}

#[test]
fn the_handoff_lasts_a_moment_after_a_tooltip_hides() {
    let just_inside = TOOLTIP_HANDOFF - Duration::from_millis(1);
    assert_eq!(timing().delay(None, Some(just_inside)), Duration::ZERO);
    assert_eq!(timing().delay(None, Some(TOOLTIP_HANDOFF)), TOOLTIP_DELAY);
    assert_eq!(timing().delay(None, Some(Duration::from_secs(10))), TOOLTIP_DELAY);
}

#[test]
fn a_control_of_its_own_delay_keeps_it_but_still_hands_off() {
    let own = Some(Duration::from_millis(200));
    assert_eq!(timing().delay(own, None), Duration::from_millis(200));
    assert_eq!(timing().delay(own, Some(Duration::ZERO)), Duration::ZERO);
}

#[test]
fn gpuis_default_has_no_handoff() {
    let upstream = gpui_kit::TooltipTiming::default();
    assert_eq!(upstream.delay(None, Some(Duration::ZERO)), Duration::from_millis(500));
}

#[test]
fn only_cut_text_gets_its_full_text() {
    assert!(!is_cut("nexus-desktop", "nexus-desktop"));
    assert!(is_cut("nexus-des…", "nexus-desktop"));
    assert!(!is_cut("", ""));
}

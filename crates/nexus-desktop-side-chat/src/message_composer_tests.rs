use super::send_shown;
// `super::*` in the parent brings GPUI's own `test` attribute; this file uses the standard one.
use core::prelude::v1::test;

#[test]
fn at_rest_send_waits_for_something_to_send() {
    assert!(!send_shown(false, false, false));
    assert!(send_shown(false, true, false), "typed but blocked: Send shows, faded");
    assert!(send_shown(false, true, true));
}

#[test]
fn while_a_turn_runs_send_now_shows_once_it_can_send() {
    assert!(!send_shown(true, true, false));
    assert!(send_shown(true, true, true));
}

use core::prelude::v1::test;

use super::next_stop;

#[test]
fn a_step_goes_to_the_prompt_before_or_after_the_top_item() {
    let stops = [2, 7, 12];
    // Between two prompts.
    assert_eq!(next_stop(&stops, 9, -1), Some(7));
    assert_eq!(next_stop(&stops, 9, 1), Some(12));
    // On a prompt: it is where the reader is, so a step leaves it.
    assert_eq!(next_stop(&stops, 7, -1), Some(2));
    assert_eq!(next_stop(&stops, 7, 1), Some(12));
    // More than one at a time.
    assert_eq!(next_stop(&stops, 13, -3), Some(2));
    assert_eq!(next_stop(&stops, 0, 2), Some(7));
}

#[test]
fn a_step_past_either_end_has_nowhere_to_go() {
    let stops = [2, 7, 12];
    assert_eq!(next_stop(&stops, 2, -1), None);
    assert_eq!(next_stop(&stops, 0, -1), None);
    assert_eq!(next_stop(&stops, 12, 1), None);
    assert_eq!(next_stop(&stops, 13, -4), None);
    assert_eq!(next_stop(&stops, 7, 0), None);
    assert_eq!(next_stop(&[], 4, -1), None);
    // Following the end, the top item may be the tail after the last block.
    assert_eq!(next_stop(&stops, 20, -1), Some(12));
}

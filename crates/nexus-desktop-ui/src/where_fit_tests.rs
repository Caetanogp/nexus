// Not `super::*`: GPUI's prelude brings its own `test` attribute.
use super::{CHIP_MAX, ICON_CHIP, SLACK, Step, name_width, next};

const MACHINE: f32 = 90.;

#[test]
fn naming_a_chip_adds_its_name() {
    // 8 + 14 + 6 + name + 8, less the 28 square.
    assert_eq!(name_width(80.), 116. - ICON_CHIP);
}

#[test]
fn a_long_name_adds_no_more_than_the_widest_chip() {
    assert_eq!(name_width(1_000.), CHIP_MAX - ICON_CHIP);
}

#[test]
fn a_full_line_sheds_the_machine_then_the_project_truncates() {
    assert_eq!(next(Step::FULL, 0., MACHINE), Step::MACHINE);
    assert_eq!(
        next(Step::MACHINE, 0., MACHINE),
        Step::MACHINE,
        "then the project truncates"
    );
    assert!(Step::MACHINE.machine_icon() && !Step::FULL.machine_icon());
}

#[test]
fn a_line_with_room_keeps_every_name() {
    assert_eq!(next(Step::FULL, 1., MACHINE), Step::FULL);
    assert_eq!(next(Step::FULL, 500., MACHINE), Step::FULL);
}

#[test]
fn the_name_comes_back_with_room_and_slack() {
    assert_eq!(
        next(Step::MACHINE, MACHINE + SLACK - 1., MACHINE),
        Step::MACHINE,
        "short of the slack: it stays an icon"
    );
    assert_eq!(next(Step::MACHINE, MACHINE + SLACK, MACHINE), Step::FULL);
    // Named again with the least room it needs, the spacer still has SLACK past its minimum, so the name stays.
    assert_eq!(next(Step::FULL, SLACK, MACHINE), Step::FULL);
}

// Not `super::*`: GPUI's prelude brings its own `test` attribute.
use super::{CHIP_MAX, Extras, ICON_CHIP, SLACK, Step, name_width, next};

const EXTRAS: Extras = Extras {
    machine: 90.,
    section: 60.,
};

#[test]
fn naming_a_menu_chip_adds_its_name_and_chevron() {
    // 8 + 14 + 6 + name + 6 + 14 + 8, less the 28 square.
    assert_eq!(name_width(80., true), 136. - ICON_CHIP);
    assert_eq!(name_width(80., false), 116. - ICON_CHIP);
}

#[test]
fn a_long_name_adds_no_more_than_the_widest_chip() {
    assert_eq!(name_width(1_000., true), CHIP_MAX - ICON_CHIP);
}

#[test]
fn a_full_line_sheds_the_machine_then_the_section() {
    assert_eq!(next(Step::FULL, 0., EXTRAS), Step::MACHINE);
    assert_eq!(next(Step::MACHINE, 0., EXTRAS), Step::SECTION);
    assert_eq!(
        next(Step::SECTION, 0., EXTRAS),
        Step::SECTION,
        "then the project truncates"
    );
    assert!(Step::MACHINE.machine_icon() && !Step::MACHINE.section_icon());
    assert!(Step::SECTION.machine_icon() && Step::SECTION.section_icon());
}

#[test]
fn a_line_with_room_keeps_every_name() {
    assert_eq!(next(Step::FULL, 1., EXTRAS), Step::FULL);
    assert_eq!(next(Step::FULL, 500., EXTRAS), Step::FULL);
}

#[test]
fn names_come_back_in_reverse_with_room_and_slack() {
    assert_eq!(
        next(Step::SECTION, EXTRAS.section, EXTRAS),
        Step::SECTION,
        "exactly its width: it stays an icon"
    );
    assert_eq!(next(Step::SECTION, EXTRAS.section + SLACK, EXTRAS), Step::MACHINE);
    assert_eq!(next(Step::MACHINE, EXTRAS.machine + SLACK - 1., EXTRAS), Step::MACHINE);
    assert_eq!(next(Step::MACHINE, EXTRAS.machine + SLACK, EXTRAS), Step::FULL);
}

#[test]
fn coming_back_does_not_flicker() {
    // Named again with the least room it needs, the spacer still has SLACK past its minimum, so the name stays.
    let spare = EXTRAS.section + SLACK;
    assert_eq!(next(Step::SECTION, spare, EXTRAS), Step::MACHINE);
    assert_eq!(next(Step::MACHINE, spare - EXTRAS.section, EXTRAS), Step::MACHINE);
}

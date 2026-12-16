use super::*;
use core::prelude::v1::test;

fn clickable(choices: [Choice; 3]) -> Vec<StartPlace> {
    choices
        .into_iter()
        .filter(|choice| choice.clickable)
        .map(|choice| choice.place)
        .collect()
}

#[test]
fn the_saved_place_is_picked_and_the_others_save() {
    let row = choices(StartPlace::Agent, false, false);
    assert_eq!(
        row.iter()
            .filter(|choice| choice.picked)
            .map(|choice| choice.place)
            .collect::<Vec<_>>(),
        [StartPlace::Agent]
    );
    assert_eq!(clickable(row), [StartPlace::Local, StartPlace::Cloud]);
    assert!(row.iter().all(|choice| !choice.greyed));
}

#[test]
fn cloud_that_cannot_start_is_greyed_but_stays_picked_when_saved() {
    let row = choices(StartPlace::Cloud, true, false);
    let cloud = row[1];
    assert_eq!(cloud.place, StartPlace::Cloud);
    assert!(cloud.greyed && cloud.picked && !cloud.clickable);
    assert_eq!(clickable(row), [StartPlace::Local, StartPlace::Agent]);

    assert_eq!(clickable(choices(StartPlace::Local, true, false)), [StartPlace::Agent]);
}

#[test]
fn a_locked_page_saves_nothing() {
    assert!(clickable(choices(StartPlace::Local, false, true)).is_empty());
}

#[test]
fn cloud_is_closed_only_when_gateway_says_so_with_its_reason() {
    assert_eq!(cloud_closed(true, None), None);
    assert_eq!(
        cloud_closed(false, Some("not_allowed")),
        Some(nexus_desktop_sessions::cloud::words::unavailable_line(Some(
            "not_allowed"
        )))
    );
}

#[test]
fn a_pick_reaches_the_subsession_settings_the_workbench_gets() {
    let mut settings = Settings::default();
    assert_eq!(settings.subsessions().runs_on, StartPlace::Agent);
    save_place(StartPlace::Cloud)(&mut settings);
    assert_eq!(settings.subsessions().runs_on, StartPlace::Cloud);
    save_place(StartPlace::Local)(&mut settings);
    assert_eq!(settings.subsessions().runs_on, StartPlace::Local);
}

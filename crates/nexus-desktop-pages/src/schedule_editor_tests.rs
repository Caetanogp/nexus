use super::*;

#[::core::prelude::v1::test]
fn a_schedule_offers_this_computers_zone_utc_and_its_own() {
    assert_eq!(zone_choices("Europe/Lisbon", "Europe/Lisbon"), ["Europe/Lisbon", "UTC"]);
    assert_eq!(zone_choices("UTC", "UTC"), ["UTC"]);
    assert_eq!(
        zone_choices("Europe/Lisbon", "America/New_York"),
        ["Europe/Lisbon", "UTC", "America/New_York"]
    );
}

#[::core::prelude::v1::test]
fn the_next_runs_are_known_only_for_this_computers_zone_and_utc() {
    assert!(now_in("UTC", "Europe/Lisbon").is_some());
    assert!(now_in("Europe/Lisbon", "Europe/Lisbon").is_some());
    assert!(now_in("America/New_York", "Europe/Lisbon").is_none());
}

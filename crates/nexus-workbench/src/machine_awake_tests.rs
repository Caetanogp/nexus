use super::*;

const MIN: i64 = 60_000;
const NOW: i64 = 1_800_000_000_000;

fn awake() -> (tempfile::TempDir, MachineAwake) {
    let dir = tempfile::tempdir().expect("temp dir");
    let awake = MachineAwake::load(&dir.path().join("keep-awake.json"));
    (dir, awake)
}

#[test]
fn a_question_counts_as_work_for_the_chosen_wait_then_as_idle() {
    let default = Settings::default();
    assert!(default.answer_counts(NOW, NOW + 59 * MIN));
    assert!(!default.answer_counts(NOW, NOW + 60 * MIN));
    let none = Settings::with_answer_wait(Some(0)).expect("0 is allowed");
    assert!(!none.answer_counts(NOW, NOW));
    let long = Settings::with_answer_wait(Some(240)).expect("240 is allowed");
    assert!(long.answer_counts(NOW, NOW + 239 * MIN));
    assert!(Settings::with_answer_wait(Some(241)).is_err());
}

#[test]
fn a_hold_lasts_at_most_eight_hours_and_a_shorter_one_never_ends_it_sooner() {
    let (_dir, awake) = awake();
    let day = Duration::from_secs(24 * 60 * 60);
    let hold = awake.keep_awake(day, HeldBy::Person, "", "", NOW).expect("held");
    assert_eq!(hold.until, NOW + 8 * 60 * MIN);
    let shorter = awake
        .keep_awake(Duration::from_secs(600), HeldBy::Agent, "build", "s1", NOW + MIN)
        .expect("kept");
    assert_eq!(shorter, hold, "the person's longer hold stays");
    assert!(awake.keep_awake(Duration::ZERO, HeldBy::Agent, "", "s1", NOW).is_err());
}

#[test]
fn a_hold_ends_by_itself_or_when_the_person_lets_the_machine_sleep() {
    let (_dir, awake) = awake();
    awake
        .keep_awake(Duration::from_secs(3600), HeldBy::Agent, "deploy", "s1", NOW)
        .expect("held");
    assert!(awake.hold(NOW + 59 * MIN).is_some());
    assert_eq!(awake.hold(NOW + 60 * MIN), None, "it ended at its time");
    let ended = awake.release(NOW + 10 * MIN).expect("released");
    assert_eq!(ended.map(|hold| hold.reason), Some("deploy".into()));
    assert_eq!(awake.hold(NOW + 11 * MIN), None);
    assert_eq!(awake.release(NOW + 12 * MIN).expect("nothing to release"), None);
}

#[test]
fn the_hold_and_the_settings_outlast_a_restart() {
    let (dir, awake) = awake();
    let settings = Settings::with_answer_wait(Some(15)).expect("valid");
    awake.set_settings(settings).expect("saved");
    let hold = awake
        .keep_awake(Duration::from_secs(3600), HeldBy::Person, "", "", NOW)
        .expect("held");
    let again = MachineAwake::load(&dir.path().join("keep-awake.json"));
    assert_eq!(again.settings(), settings);
    assert_eq!(again.hold(NOW), Some(hold));
}

#[test]
fn a_hold_that_cannot_be_saved_is_refused_and_changes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let awake = MachineAwake::load(&dir.path().join("missing-folder").join("keep-awake.json"));
    assert!(
        awake
            .keep_awake(Duration::from_secs(60), HeldBy::Person, "", "", NOW)
            .is_err()
    );
    assert_eq!(awake.hold(NOW), None);
}

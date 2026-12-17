use serde_json::json;

use super::*;

const SECOND: Duration = Duration::from_secs(1);

/// A host's answer: each step's id, start and end, in milliseconds on its own clock.
fn answer(now: i64, steps: &[(&str, i64, Option<i64>)]) -> Value {
    let steps: Vec<Value> = steps
        .iter()
        .map(|(id, started, finished)| json!({ "id": id, "label": id, "startedAt": started, "finishedAt": finished }))
        .collect();
    json!({ "state": "cloning", "start": { "version": 1, "now": now, "steps": steps } })
}

#[test]
fn the_row_names_the_running_step_and_folds_the_finished_ones_with_their_times() {
    let began = Instant::now();
    let mut steps = Steps::default();
    steps.begin(&[], began);
    steps.machine_ready(began + 41 * SECOND);
    steps.nexus_ready(began + 59 * SECOND);
    // A host with no steps: the row keeps its one label.
    steps.read(&json!({ "state": "cloning" }), began);
    assert_eq!(steps.shown(began), Shown::default());

    // The machine's clock is far from this computer's: only its own numbers and the time since its answer count.
    let clock = 1_000_000_000;
    let said = [("code", clock, Some(clock + 86_000)), ("setup", clock + 86_000, None)];
    let answered = began + 150 * SECOND;
    steps.read(&answer(clock + 90_000, &said), answered);
    let shown = Shown {
        running: Some(("Running the setup", 6 * SECOND)),
        done: vec![
            ("Machine ready", 41 * SECOND),
            ("Nexus installed", 18 * SECOND),
            ("Got the code", 86 * SECOND),
        ],
        next: Some(StepKind::Agent),
    };
    assert_eq!(steps.shown(answered + 2 * SECOND), shown);
    // A call that failed keeps the last answer.
    steps.read(&Value::Null, answered);
    assert_eq!(steps.shown(answered + 2 * SECOND), shown);

    // A step of a later host is skipped, and nothing is said to follow it.
    steps.read(&answer(clock, &[("warm", clock, None)]), answered);
    assert_eq!(steps.shown(answered).running, None);
    assert_eq!(steps.shown(answered).next, None);
}

#[test]
fn only_the_hosts_bounded_steps_hold_a_start_open_and_only_while_it_answers() {
    let now = Instant::now();
    let mut steps = Steps::default();
    assert!(!steps.host_works(now));
    steps.read(&answer(5, &[("code", 1, Some(2)), ("setup", 2, None)]), now);
    assert!(steps.host_works(now));
    assert!(!steps.host_works(now + FRESH), "the host no longer answers");
    steps.read(&answer(9, &[("setup", 2, Some(8)), ("agent", 8, None)]), now);
    assert!(!steps.host_works(now), "the agent's step has no limit of its own");
}

#[test]
fn the_usual_time_waits_for_three_starts_and_follows_the_last_three() {
    assert_eq!(usual(&[]), None);
    assert_eq!(usual(&[240, 250]), None);
    assert_eq!(usual(&[240, 1_900, 200]), Some(4), "one slow start does not move it");
    assert_eq!(usual(&[9_000, 20, 25, 30]), Some(1), "never zero");
    assert_eq!(with_time(vec![1, 2, 3], 4 * SECOND), [2, 3, 4]);
}

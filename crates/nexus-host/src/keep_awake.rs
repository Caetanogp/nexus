//! The person's keep-awake calls on a cloud machine ([`nexus_workbench::machine_awake`]):
//!
//! - `host_keep_awake` reads the hold, the answer wait, and the questions that wait for the person.
//! - `host_keep_awake_set` takes `{ "holdMinutes": n }` to keep the machine awake, `{ "release": true }` to let it
//!   sleep, and `{ "answerWaitMinutes": n | null }` for how long a question to the person counts as work. One call may
//!   carry several; the settings go first.
//!
//! A host that is not a cloud machine refuses both.

use std::time::Duration;

use nexus_workbench::Workbench;
use nexus_workbench::machine_awake::{
    DEFAULT_ANSWER_WAIT_MINUTES, HeldBy, MAX_ANSWER_WAIT_MINUTES, MAX_HOLD, MachineAwake, Settings,
};
use serde::Deserialize;
use serde_json::{Value, json};

pub const READ_CALL: &str = "host_keep_awake";
pub const SET_CALL: &str = "host_keep_awake_set";

const NOT_CLOUD: &str = "Only a cloud machine keeps itself awake on request.";

/// A `host_keep_awake_set` body.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    #[serde(default)]
    hold_minutes: Option<u64>,
    #[serde(default)]
    release: bool,
    /// Absent: unchanged. `null`: back to the default.
    #[serde(default, deserialize_with = "present")]
    answer_wait_minutes: Option<Option<u32>>,
}

/// A field that is present, `null` included: absent stays None through `default`.
fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<u32>>, D::Error> {
    Option::<u32>::deserialize(value).map(Some)
}

/// What `host_keep_awake` answers.
pub fn read(awake: &MachineAwake, asking: &[(String, i64)], now: i64) -> Value {
    let settings = awake.settings();
    json!({
        "hold": awake.hold(now),
        "answerWaitMinutes": settings.answer_wait_minutes,
        "defaultAnswerWaitMinutes": DEFAULT_ANSWER_WAIT_MINUTES,
        "maxAnswerWaitMinutes": MAX_ANSWER_WAIT_MINUTES,
        "maxHoldMinutes": MAX_HOLD.as_secs() / 60,
        "asking": asking
            .iter()
            .map(|(thread, since)| json!({
                "thread": thread,
                "since": since,
                "counts": settings.answer_counts(*since, now),
            }))
            .collect::<Vec<_>>(),
    })
}

/// Applies a `host_keep_awake_set` body, then answers as [`read`] does.
pub fn set(awake: &MachineAwake, args: Value, asking: &[(String, i64)], now: i64) -> Result<Value, String> {
    let change: Change = serde_json::from_value(args).map_err(|error| format!("Not a keep-awake change: {error}."))?;
    if change.release && change.hold_minutes.is_some() {
        return Err("Pass holdMinutes or release, not both.".into());
    }
    if let Some(minutes) = change.answer_wait_minutes {
        awake.set_settings(Settings::with_answer_wait(minutes)?)?;
    }
    if let Some(minutes) = change.hold_minutes {
        let max = MAX_HOLD.as_secs() / 60;
        if !(1..=max).contains(&minutes) {
            return Err(format!("holdMinutes is a whole number from 1 to {max}."));
        }
        awake.keep_awake(Duration::from_secs(minutes * 60), HeldBy::Person, "", "", now)?;
    }
    if change.release {
        awake.release(now)?;
    }
    Ok(read(awake, asking, now))
}

/// The cloud machine's state, or the refusal off one.
pub fn of(workbench: &Workbench) -> Result<std::sync::Arc<MachineAwake>, String> {
    workbench.machine_awake().ok_or_else(|| NOT_CLOUD.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn the_person_holds_releases_and_sets_the_answer_wait_in_one_call() {
        let dir = tempfile::tempdir().expect("temp dir");
        let awake = MachineAwake::load(&dir.path().join("keep-awake.json"));
        let asking = [("s1".to_string(), NOW - 20 * 60_000)];
        let held = set(
            &awake,
            json!({ "holdMinutes": 60, "answerWaitMinutes": 15 }),
            &asking,
            NOW,
        )
        .expect("set");
        assert_eq!(held["hold"]["until"], NOW + 60 * 60_000);
        assert_eq!(held["hold"]["by"], "person");
        assert_eq!(held["answerWaitMinutes"], 15);
        assert_eq!(
            held["asking"][0]["counts"], false,
            "asked 20 minutes ago, past a 15 minute wait"
        );
        let released = set(
            &awake,
            json!({ "release": true, "answerWaitMinutes": null }),
            &asking,
            NOW,
        )
        .expect("set");
        assert_eq!(released["hold"], Value::Null);
        assert_eq!(released["answerWaitMinutes"], Value::Null);
        assert_eq!(released["asking"][0]["counts"], true, "the default wait is 60 minutes");
    }

    #[test]
    fn a_change_out_of_range_or_unknown_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let awake = MachineAwake::load(&dir.path().join("keep-awake.json"));
        for bad in [
            json!({ "holdMinutes": 0 }),
            json!({ "holdMinutes": 481 }),
            json!({ "answerWaitMinutes": 241 }),
            json!({ "holdMinutes": 60, "release": true }),
            json!({ "sleepAfter": 30 }),
        ] {
            assert!(set(&awake, bad.clone(), &[], NOW).is_err(), "{bad}");
        }
        assert_eq!(awake.hold(NOW), None);
    }
}

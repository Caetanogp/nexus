use std::time::Duration;

use serde_json::json;

use super::*;
use crate::event::Wake;

const GRACE: Duration = Duration::from_secs(180);

fn summary(status: &str) -> ThreadSummary {
    serde_json::from_value(json!({
        "id": "t", "projectId": "p", "title": "t", "agent": "claude", "model": null,
        "permissionMode": "default", "via": "nexus", "status": status, "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null,
        "createdAt": 0, "updatedAt": 0, "archived": false
    }))
    .expect("a summary")
}

fn kinds(holds: &[Hold]) -> Vec<Activity> {
    holds.iter().map(|hold| hold.activity).collect()
}

#[test]
fn an_idle_session_holds_nothing_and_a_turn_holds_as_a_turn() {
    assert!(of_summary(&summary("idle"), 0, GRACE).is_empty());
    for status in ["starting", "running", "approval"] {
        assert_eq!(
            kinds(&of_summary(&summary(status), 0, GRACE)),
            vec![Activity::Turn],
            "{status}"
        );
    }
}

#[test]
fn a_turn_waiting_on_linked_sessions_is_the_wait_unless_it_asks_the_person() {
    let mut waiting = summary("running");
    waiting.waits_on = vec!["child".into()];
    assert_eq!(kinds(&of_summary(&waiting, 0, GRACE)), vec![Activity::Linked]);
    waiting.status = ThreadStatus::Approval;
    assert_eq!(kinds(&of_summary(&waiting, 0, GRACE)), vec![Activity::Turn]);
    waiting.status = ThreadStatus::Idle;
    assert_eq!(kinds(&of_summary(&waiting, 0, GRACE)), vec![Activity::Linked]);
}

#[test]
fn background_work_holds_by_its_kind_with_its_title_and_start() {
    let mut idle = summary("idle");
    idle.background = vec![
        BackgroundWork {
            kind: BackgroundKind::Shell,
            title: "cargo test".into(),
            started_at: Some(10),
            waits: true,
        },
        BackgroundWork {
            kind: BackgroundKind::Agent,
            title: "Explore".into(),
            started_at: None,
            waits: true,
        },
    ];
    idle.in_background = true;
    let holds = of_summary(&idle, 0, GRACE);
    // The listed sub-agent is the agent's hold: no second one for `in_background`.
    assert_eq!(kinds(&holds), vec![Activity::Command, Activity::Subagent]);
    assert_eq!((holds[0].title.as_str(), holds[0].since), ("cargo test", Some(10)));

    idle.background.clear();
    assert_eq!(kinds(&of_summary(&idle, 0, GRACE)), vec![Activity::Subagent]);
}

#[test]
fn a_wake_up_holds_until_its_grace_past_its_time() {
    let mut idle = summary("idle");
    idle.wake = Some(Wake {
        at: 60_000,
        set_at: 1_000,
        reason: "watching CI run".into(),
    });
    let holds = of_summary(&idle, 10_000, GRACE);
    assert_eq!(kinds(&holds), vec![Activity::Wakeup]);
    assert_eq!(holds[0].session, "t", "a hold names its session");
    assert_eq!(holds[0].since, Some(1_000));
    assert_eq!(holds[0].until, Some(240_000));
    assert_eq!(holds[0].title, "watching CI run");
    assert!(of_summary(&idle, 239_999, GRACE).len() == 1);
    assert!(
        of_summary(&idle, 240_000, GRACE).is_empty(),
        "a missed wake-up holds no more"
    );
}

#[test]
fn a_key_names_the_same_activity_across_reads_and_tells_others_apart() {
    let a = Hold {
        since: Some(5),
        title: "cargo test".into(),
        ..Hold::new("t", Activity::Command)
    };
    assert_eq!(a.key(), a.clone().key());
    let started_later = Hold {
        since: Some(6),
        ..a.clone()
    };
    assert_ne!(a.key(), started_later.key());
    let other_kind = Hold {
        activity: Activity::Subagent,
        ..a.clone()
    };
    assert_ne!(a.key(), other_kind.key());
}

#[test]
fn holds_round_trip_as_the_host_sends_them() {
    let hold = Hold {
        until: Some(9),
        ..Hold::new("t", Activity::Wakeup)
    };
    let value = serde_json::to_value(&hold).expect("serializes");
    assert_eq!(value, json!({"thread": "t", "activity": "wakeup", "until": 9}));
    assert_eq!(serde_json::from_value::<Hold>(value).expect("parses"), hold);
}

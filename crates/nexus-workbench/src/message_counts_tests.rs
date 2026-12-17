use std::time::{Duration, Instant};

use super::*;
use crate::event::{Sender, TurnStatus, Via};

const DAY: i64 = 86_400_000;
/// 2026-12-17 10:00:00 UTC.
const T0: i64 = 1_797_501_600_000;

fn at(seq: i64, at: i64, event: WbEvent) -> StoredEvent {
    StoredEvent {
        thread_id: "t".into(),
        seq,
        at,
        event,
    }
}

fn person(seq: i64, time: i64) -> StoredEvent {
    at(
        seq,
        time,
        WbEvent::User {
            text: "words that never leave".into(),
            images: vec![],
            from: None,
            inbox_ids: vec![],
        },
    )
}

fn from_session(seq: i64, time: i64) -> StoredEvent {
    at(
        seq,
        time,
        WbEvent::User {
            text: "a parent's words".into(),
            images: vec![],
            from: Some(Sender::Session {
                thread_id: "t_parent".into(),
                title: "Quartz title".into(),
            }),
            inbox_ids: vec![],
        },
    )
}

fn inbox_turn(seq: i64, time: i64) -> StoredEvent {
    at(
        seq,
        time,
        WbEvent::User {
            text: "a peer's words".into(),
            images: vec![],
            from: None,
            inbox_ids: vec![7],
        },
    )
}

fn session(seq: i64, time: i64, id: &str) -> StoredEvent {
    at(
        seq,
        time,
        WbEvent::Session {
            nexus_session_id: Some(id.into()),
            native_id: None,
            model: None,
            via: Via::Nexus,
            resumed: false,
        },
    )
}

fn turn_end(seq: i64, time: i64) -> StoredEvent {
    at(
        seq,
        time,
        WbEvent::TurnEnd {
            turn_id: format!("turn{seq}"),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        },
    )
}

fn day(counts: &Counts, session: &str, day: &str) -> Day {
    counts.sessions[session].days[day]
}

#[test]
fn the_days_are_utc_dates() {
    assert_eq!(day_of(0), "1970-01-01");
    assert_eq!(day_of(T0), "2026-12-17");
    assert_eq!(day_of(T0 + 14 * 3_600_000 - 1), "2026-12-17");
    assert_eq!(day_of(T0 + 14 * 3_600_000), "2026-12-18");
    assert_eq!(day_of(-1), "1969-12-31");
    assert_eq!(day_of(1_709_164_800_000), "2024-02-29");
}

#[test]
fn a_person_and_an_agent_talking_count_one_each_per_turn() {
    let mut counts = Counts::default();
    // The first message is logged before the agent starts, as the workbench logs it.
    counts.fold_events(&[
        person(1, T0),
        session(2, T0 + 1, "sess_a"),
        at(
            3,
            T0 + 2,
            WbEvent::Text {
                id: "x".into(),
                text: "hi".into(),
                parent: None,
            },
        ),
        turn_end(4, T0 + 3),
        person(5, T0 + 10),
        person(6, T0 + 11),
        turn_end(7, T0 + 12),
    ]);
    let today = day(&counts, "sess_a", "2026-12-17");
    assert_eq!((today.person_to_agent, today.agent_to_person), (3, 2));
    assert_eq!(counts.sessions["sess_a"].as_of, T0 + 12);
}

#[test]
fn a_turn_a_linked_session_or_the_inbox_started_is_not_for_the_person() {
    let mut counts = Counts::default();
    counts.fold_events(&[
        session(1, T0, "sess_c"),
        from_session(2, T0 + 1),
        turn_end(3, T0 + 2),
        inbox_turn(4, T0 + 3),
        turn_end(5, T0 + 4),
    ]);
    // Nothing was counted for the session at all.
    assert!(counts.sessions.is_empty());
    assert!(counts.body("sess_c", None).is_none());
}

#[test]
fn a_person_message_before_a_new_launch_belongs_to_the_launch_that_ran_it() {
    let mut counts = Counts::default();
    counts.fold_events(&[
        session(1, T0, "sess_old"),
        person(2, T0 + 1),
        turn_end(3, T0 + 2),
        // The agent stopped; the next message starts a new launch, whose `Session` row follows it.
        person(4, T0 + 10),
        session(5, T0 + 11, "sess_new"),
        turn_end(6, T0 + 12),
    ]);
    assert_eq!(day(&counts, "sess_old", "2026-12-17").person_to_agent, 1);
    assert_eq!(day(&counts, "sess_new", "2026-12-17").person_to_agent, 1);
    assert_eq!(day(&counts, "sess_new", "2026-12-17").agent_to_person, 1);
}

#[test]
fn messages_before_any_gateway_session_wait_for_one() {
    let mut counts = Counts::default();
    counts.fold_events(&[person(1, T0), turn_end(2, T0 + 1)]);
    assert!(counts.sessions.is_empty());
    counts.fold_events(&[person(3, T0 + 2), session(4, T0 + 3, "sess_late")]);
    // Both messages waited: none is lost, and a turn that ended with no session counts no answer.
    let counted = day(&counts, "sess_late", "2026-12-17");
    assert_eq!((counted.person_to_agent, counted.agent_to_person), (2, 0));
}

#[test]
fn utc_midnight_splits_a_session_into_two_days() {
    let midnight = T0 + 14 * 3_600_000;
    let mut counts = Counts::default();
    counts.fold_events(&[
        session(1, midnight - 2, "sess_m"),
        person(2, midnight - 1),
        turn_end(3, midnight),
        person(4, midnight + 1),
        turn_end(5, midnight + 2),
    ]);
    let before = day(&counts, "sess_m", "2026-12-17");
    let after = day(&counts, "sess_m", "2026-12-18");
    assert_eq!((before.person_to_agent, before.agent_to_person), (1, 0));
    // The first turn began before midnight and ended after it: its answer is the new day's.
    assert_eq!((after.person_to_agent, after.agent_to_person), (1, 2));
}

#[test]
fn a_parent_with_two_local_children_counts_what_it_sent_and_started() {
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0, "sess_parent")]);
    counts.fold_children(&[("t_a".into(), T0 + 5), ("t_b".into(), T0 + 6)]);
    counts.fold_inbox(&[
        // Two messages to children, one to a peer.
        Sent {
            id: 1,
            at: T0 + 7,
            relation: InboxRelation::Parent,
        },
        Sent {
            id: 2,
            at: T0 + 8,
            relation: InboxRelation::Parent,
        },
        Sent {
            id: 3,
            at: T0 + 9,
            relation: InboxRelation::Peer,
        },
        // Nexus's own notice about a bounce is nobody's message.
        Sent {
            id: 4,
            at: T0 + 9,
            relation: InboxRelation::Notice,
        },
    ]);
    let counted = day(&counts, "sess_parent", "2026-12-17");
    assert_eq!(counted.subsessions_started, 2);
    // Two start prompts and two messages.
    assert_eq!(counted.to_subsessions, 4);
    assert_eq!(counted.to_other_sessions, 1);
    assert_eq!(counted.to_parent, 0);
    assert_eq!(counted.person_to_agent, 0);
}

#[test]
fn a_child_reporting_to_its_parent_counts_its_reports_and_its_messages_to_it() {
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0, "sess_child")]);
    counts.fold_reports(&[10, 11], T0 + 20);
    counts.fold_inbox(&[Sent {
        id: 5,
        at: T0 + 21,
        relation: InboxRelation::Child,
    }]);
    let counted = day(&counts, "sess_child", "2026-12-17");
    assert_eq!(counted.to_parent, 3);
    assert_eq!(counted.to_subsessions, 0);
    // Reading the same rows again changes nothing.
    counts.fold_reports(&[10, 11], T0 + 90);
    counts.fold_inbox(&[Sent {
        id: 5,
        at: T0 + 21,
        relation: InboxRelation::Child,
    }]);
    assert_eq!(day(&counts, "sess_child", "2026-12-17").to_parent, 3);
}

#[test]
fn a_message_from_outside_is_not_split_out_and_not_sent_as_zero() {
    // A script's `nexus sessions send` logs a `User` row like the person's: the workbench cannot tell them apart.
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0, "sess_o"), person(2, T0 + 1), turn_end(3, T0 + 2)]);
    let (body, _) = counts.body("sess_o", None).expect("body");
    let counted = &body["days"]["2026-12-17"];
    assert_eq!(counted["personToAgent"], 1);
    assert!(counted.get("fromOutside").is_none(), "not measured, so not sent");
}

#[test]
fn a_child_reached_through_gateway_is_counted_by_gateway_not_here() {
    // Such a child is no local thread of this session and no inbox row: no fact reaches the counts.
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0, "sess_p")]);
    counts.fold_children(&[]);
    counts.fold_inbox(&[]);
    assert!(counts.sessions.is_empty());
    assert!(counts.body("sess_p", None).is_none());
}

#[test]
fn a_restart_in_the_middle_neither_resets_nor_doubles_the_counts() {
    let events = [
        session(1, T0, "sess_r"),
        person(2, T0 + 1),
        turn_end(3, T0 + 2),
        person(4, T0 + 3),
        turn_end(5, T0 + 4),
    ];
    let mut once = Counts::default();
    once.fold_events(&events);

    let mut restarted = Counts::default();
    restarted.fold_events(&events[..3]);
    restarted.fold_inbox(&[Sent {
        id: 1,
        at: T0 + 3,
        relation: InboxRelation::Peer,
    }]);
    // The app stops and starts: the saved counts come back, and the whole log is read again.
    let saved = serde_json::to_string(&restarted).expect("saved");
    let mut restarted: Counts = serde_json::from_str(&saved).expect("read");
    restarted.fold_events(&events);
    restarted.fold_inbox(&[Sent {
        id: 1,
        at: T0 + 3,
        relation: InboxRelation::Peer,
    }]);
    assert_eq!(day(&restarted, "sess_r", "2026-12-17").person_to_agent, 2);
    assert_eq!(day(&restarted, "sess_r", "2026-12-17").agent_to_person, 2);
    assert_eq!(day(&restarted, "sess_r", "2026-12-17").to_other_sessions, 1);
    assert_eq!(
        restarted.sessions["sess_r"].days["2026-12-17"].person_to_agent,
        once.sessions["sess_r"].days["2026-12-17"].person_to_agent
    );
}

#[test]
fn each_send_replaces_every_day_and_never_adds() {
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0, "sess_s"), person(2, T0 + 1), turn_end(3, T0 + 2)]);
    let first = counts.body("sess_s", Some("sess_parent")).expect("body");
    // Building the body again, and reading the same rows again, gives the same body.
    counts.fold_events(&[person(2, T0 + 1), turn_end(3, T0 + 2)]);
    assert_eq!(counts.body("sess_s", Some("sess_parent")), Some(first.clone()));
    assert_eq!(first.0["parentSessionId"], "sess_parent");
    assert_eq!(first.0["asOf"], T0 + 2);
    assert_eq!(first.1, T0 + 2);
    // A top-level session has no parent.
    assert_eq!(
        counts.body("sess_s", None).expect("body").0["parentSessionId"],
        serde_json::Value::Null
    );
}

#[test]
fn a_body_keeps_the_newest_sixty_days() {
    let mut counts = Counts::default();
    counts.fold_events(&[session(1, T0 - 80 * DAY, "sess_l")]);
    let days: Vec<i64> = (0..70).map(|offset| T0 - (70 - offset) * DAY).collect();
    let rows: Vec<StoredEvent> = days
        .iter()
        .enumerate()
        .map(|(i, time)| person(2 + i as i64, *time))
        .collect();
    counts.fold_events(&rows);
    counts.fold_events(&[turn_end(100, T0)]);
    let (body, _) = counts.body("sess_l", None).expect("body");
    let kept = body["days"].as_object().expect("days");
    assert_eq!(kept.len(), MAX_DAYS);
    assert!(kept.contains_key(&day_of(days[69])));
    assert!(!kept.contains_key(&day_of(days[0])));
}

#[test]
fn a_gateway_without_the_route_is_asked_once_per_session_and_a_minute_apart() {
    let mut uploads = Uploads::default();
    let start = Instant::now();
    assert!(uploads.due("sess_u", start, false));
    // A second turn within the minute waits; a final send does not.
    assert!(!uploads.due("sess_u", start + Duration::from_secs(59), false));
    assert!(uploads.due("sess_u", start + Duration::from_secs(61), false));
    assert!(uploads.due("sess_u", start + Duration::from_secs(62), true));
    // Nothing new since the last send is not worth another.
    assert!(uploads.news("sess_u", 5));
    uploads.record("sess_u", 5, CountsUpload::Sent);
    assert!(!uploads.news("sess_u", 5));
    assert!(uploads.news("sess_u", 6));
    // A Gateway that answered 404: never again for this session, not even at its end; another session asks anew.
    uploads.record("sess_u", 6, CountsUpload::NotSupported);
    assert!(!uploads.due("sess_u", start + Duration::from_secs(600), false));
    assert!(!uploads.due("sess_u", start + Duration::from_secs(600), true));
    assert!(uploads.due("sess_v", start + Duration::from_secs(600), false));
    // A failure is the next send's to retry.
    uploads.record("sess_v", 1, CountsUpload::Failed);
    assert!(uploads.news("sess_v", 1));
}

#[test]
fn the_saved_counts_hold_numbers_and_ids_only() {
    let mut counts = Counts::default();
    counts.fold_events(&[
        session(1, T0, "sess_n"),
        person(2, T0 + 1),
        from_session(3, T0 + 2),
        turn_end(4, T0 + 3),
    ]);
    let saved = serde_json::to_string(&counts).expect("saved");
    assert!(!saved.contains("words"));
    assert!(!saved.contains("Quartz"));
}

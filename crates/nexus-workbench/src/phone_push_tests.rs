use std::time::{Duration, Instant};

use serde_json::json;

use super::*;

fn approval() -> WbEvent {
    WbEvent::Approval {
        request_id: "r".into(),
        tool_use_id: None,
        tool: "AskUserQuestion".into(),
        input: json!({}),
        description: None,
        suggestions: vec![],
        parent: None,
    }
}

fn turn_end(status: TurnStatus) -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "t".into(),
        status,
        cost_usd: None,
        duration_ms: 1,
        error: None,
        cursor: None,
    }
}

/// A session only this computer sees, with the person away.
fn ours() -> Gate {
    Gate {
        serves_sessions: false,
        control_on: true,
        phone_sees: true,
        person_active: Some(false),
        paused: false,
    }
}

#[test]
fn a_question_and_a_finished_turn_are_pushed_and_nothing_else() {
    assert_eq!(decide(&approval(), &ours()), Some(Kind::NeedsYou));
    assert_eq!(decide(&turn_end(TurnStatus::Completed), &ours()), Some(Kind::Finished));
    assert_eq!(decide(&turn_end(TurnStatus::Error), &ours()), None);
    assert_eq!(
        decide(&turn_end(TurnStatus::Interrupted), &ours()),
        None,
        "the person stopped it"
    );
    assert_eq!(decide(&WbEvent::Notice { text: "hi".into() }, &ours()), None);
}

#[test]
fn gateway_pushes_the_sessions_this_computer_serves_it() {
    let served = Gate {
        serves_sessions: true,
        ..ours()
    };
    assert_eq!(decide(&approval(), &served), None);
}

#[test]
fn no_push_for_a_session_no_phone_sees() {
    let off = Gate {
        control_on: false,
        ..ours()
    };
    assert_eq!(decide(&approval(), &off), None, "Remote control off");
    let unsynced = Gate {
        phone_sees: false,
        ..ours()
    };
    assert_eq!(decide(&approval(), &unsynced), None);
}

#[test]
fn no_push_while_the_person_is_at_this_computer_and_one_when_not_known() {
    let here = Gate {
        person_active: Some(true),
        ..ours()
    };
    assert_eq!(decide(&approval(), &here), None);
    let unknown = Gate {
        person_active: None,
        ..ours()
    };
    assert_eq!(decide(&approval(), &unknown), Some(Kind::NeedsYou), "Gateway checks");
}

#[test]
fn a_paused_gateway_gets_no_push() {
    let paused = Gate { paused: true, ..ours() };
    assert_eq!(decide(&approval(), &paused), None);
}

fn answered(status: u16) -> nexus_client::Error {
    nexus_client::error::core_error(status, &json!({})).into()
}

#[test]
fn a_404_or_503_stops_the_calls_for_an_hour_and_other_failures_do_not() {
    let now = Instant::now();
    let pause = Pause::default();
    assert!(!pause.failed(&answered(500), now));
    assert!(!pause.failed(
        &nexus_client::Error::Transport(nexus_client::error::Transport::Timeout),
        now
    ));
    assert!(!pause.holds(now));
    assert!(pause.failed(&answered(404), now));
    assert!(pause.holds(now + Duration::from_secs(59 * 60)));
    assert!(!pause.holds(now + PAUSE), "an hour on, the calls go again");
    let pause = Pause::default();
    assert!(pause.failed(&answered(503), now));
    assert!(pause.holds(now));
}

#[test]
fn a_push_names_the_moment_and_carries_no_content() {
    let push = Push {
        kind: Kind::NeedsYou,
        computer_id: "c-1".into(),
        session_id: "s-1".into(),
        seq: 7,
    };
    assert_eq!(
        serde_json::to_value(&push).ok(),
        Some(json!({"kind": "needs_you", "computerId": "c-1", "sessionId": "s-1", "seq": 7}))
    );
}

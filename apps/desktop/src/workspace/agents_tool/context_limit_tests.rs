use super::*;

const MODEL: &str = "claude-fable-5-2";
const REPLY: &str = "Auto-compact window for Fable 5.2 set to 400k tokens";

fn reported_events() -> Vec<StoredEvent> {
    events(vec![
        WbEvent::Session {
            nexus_session_id: None,
            native_id: None,
            model: Some(MODEL.into()),
            via: nexus_workbench::event::Via::Subscription,
            resumed: false,
        },
        user("/autocompact 400k"),
        text(REPLY, None),
        end(TurnStatus::Completed),
    ])
}

fn events(events: Vec<WbEvent>) -> Vec<StoredEvent> {
    events
        .into_iter()
        .enumerate()
        .map(|(seq, event)| StoredEvent {
            thread_id: "fixture".into(),
            seq: seq as i64 + 1,
            at: seq as i64 + 1,
            event,
        })
        .collect()
}

fn user(value: &str) -> WbEvent {
    WbEvent::User {
        text: value.into(),
        images: vec![],
        from: None,
        inbox_ids: vec![],
    }
}

fn text(value: &str, parent: Option<&str>) -> WbEvent {
    WbEvent::Text {
        id: "reply".into(),
        text: value.into(),
        parent: parent.map(str::to_string),
    }
}

fn end(status: TurnStatus) -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "turn".into(),
        status,
        cost_usd: None,
        duration_ms: 1,
        error: None,
        cursor: None,
    }
}

fn limit(reports: &Reports) -> Option<u64> {
    reports.limit(SessionAgent::Claude, Some(MODEL))
}

#[test]
fn only_a_successful_matching_response_confirms_the_limit() {
    let events = reported_events();
    let mut reports = Reports::default();
    for event in &events[..3] {
        reports.push(std::slice::from_ref(event));
        assert_eq!(limit(&reports), None);
    }
    reports.push(&events[3..]);
    assert_eq!(limit(&reports), Some(400_000));
    assert_eq!(
        reports.limit(SessionAgent::Claude, Some("anthropic/claude-fable-5-2")),
        Some(400_000)
    );
    assert_eq!(
        reports.limit(SessionAgent::Claude, Some("anthropic/claude-fable-5.2")),
        Some(400_000)
    );
    assert_eq!(reports.limit(SessionAgent::Codex, Some(MODEL)), None);
    assert_eq!(reports.limit(SessionAgent::Claude, Some("claude-opus-5-5")), None);
    assert_eq!(reports.limit(SessionAgent::Claude, None), Some(400_000));
    let mut replay = Reports::default();
    replay.push(&events);
    assert_eq!(limit(&replay), limit(&reports));
}

#[test]
fn rejected_interrupted_unrelated_and_child_responses_do_not_confirm() {
    for (prompt, reply, parent, status) in [
        ("/autocompact 400k", REPLY, None, TurnStatus::Error),
        ("/autocompact 400k", REPLY, None, TurnStatus::Interrupted),
        ("/autocompact 200k", REPLY, None, TurnStatus::Completed),
        ("/autocompact 400k", REPLY, Some("child"), TurnStatus::Completed),
        ("Explain /autocompact 400k", REPLY, None, TurnStatus::Completed),
        ("/autocompact 400k", "That command failed.", None, TurnStatus::Completed),
    ] {
        let mut stream = reported_events();
        stream.truncate(1);
        stream.extend(events(vec![user(prompt), text(reply, parent), end(status)]));
        let mut reports = Reports::default();
        reports.push(&stream);
        assert_eq!(limit(&reports), None, "{prompt}: {reply}");
    }
}

#[test]
fn failure_keeps_the_previous_limit_and_successful_reset_removes_it() {
    let mut reports = Reports::default();
    reports.push(&reported_events());
    reports.push(&events(vec![user("/autocompact 200k")]));
    assert_eq!(limit(&reports), None, "a pending change is not confirmed");
    reports.push(&events(vec![end(TurnStatus::Error)]));
    assert_eq!(limit(&reports), Some(400_000));
    reports.push(&events(vec![user("/autocompact auto all"), end(TurnStatus::Completed)]));
    assert_eq!(limit(&reports), None, "never keep a stale fixed limit after a reset");
}

#[test]
fn compaction_preserves_reports_and_an_agent_switch_discards_them() {
    let mut reports = Reports::default();
    reports.push(&reported_events());
    reports.push(&events(vec![WbEvent::Notice {
        text: "Claude Code compacted the conversation to fit its context window.".into(),
    }]));
    assert_eq!(limit(&reports), Some(400_000));
    reports.push(&events(vec![WbEvent::AgentSwitched {
        from: SessionAgent::Claude,
        to: SessionAgent::Codex,
        text: "Switched agent".into(),
        left: None,
    }]));
    assert_eq!(limit(&reports), None);
}

#[test]
fn cancellation_and_a_new_prompt_discard_a_pending_confirmation() {
    for boundary in [WbEvent::QueueCancel { seq: 2 }, user("Continue")] {
        let mut reports = Reports::default();
        let stream = reported_events();
        reports.push(&stream[..2]);
        reports.push(&events(vec![boundary, text(REPLY, None), end(TurnStatus::Completed)]));
        assert_eq!(limit(&reports), None);
    }
}

#[test]
fn a_process_restart_discards_an_unfinished_command_but_keeps_confirmed_history() {
    let stream = reported_events();
    let mut reports = Reports::default();
    reports.push(&stream);
    reports.push(&events(vec![user("/autocompact 200k")]));
    reports.push(&stream[..1]);
    reports.push(&events(vec![
        text("Auto-compact window for Fable 5.2 set to 200k tokens", None),
        end(TurnStatus::Completed),
    ]));
    assert_eq!(limit(&reports), Some(400_000));
}

#[test]
fn a_new_limit_replaces_only_that_models_report() {
    let mut reports = Reports::default();
    reports.push(&reported_events());
    reports.push(&events(vec![
        user("/autocompact 200k"),
        text("Auto-compact window for Fable 5.2 set to 200k tokens", None),
        end(TurnStatus::Completed),
    ]));
    assert_eq!(limit(&reports), Some(200_000));
    let other = WbEvent::Session {
        nexus_session_id: None,
        native_id: None,
        model: Some("claude-opus-5-5".into()),
        via: nexus_workbench::event::Via::Subscription,
        resumed: true,
    };
    reports.push(&events(vec![other]));
    assert_eq!(reports.limit(SessionAgent::Claude, None), None);
    assert_eq!(limit(&reports), Some(200_000));
}

#[test]
fn accepts_token_units_and_rejects_empty_zero_overflow_and_prose() {
    assert_eq!(command("/autocompact 400000"), Some(Some(400_000)));
    assert_eq!(command("/autocompact 400K"), Some(Some(400_000)));
    assert_eq!(command("/autocompact 1m"), Some(Some(1_000_000)));
    for value in ["", "0", "-1", "1.5k", "18446744073709551615m", "400k tokens"] {
        assert_eq!(command(&format!("/autocompact {value}")), Some(None), "{value}");
    }
    assert_eq!(confirmation(&format!("Example: {REPLY}")), None);
}

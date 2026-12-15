use super::*;
use serde_json::{Value, json};

fn wire(draft: &TriggerDraft) -> Value {
    serde_json::to_value(draft.request().expect("checks out")).expect("serializes")
}

#[test]
fn a_schedule_saves_one_cron_line_in_its_own_time_zone() {
    let mut schedule = ScheduleDraft::new("Europe/Lisbon");
    schedule.at = "09:30".into();
    let weekdays = TriggerDraft::Schedule {
        schedule: schedule.clone(),
        prompt: " Summarize yesterday ".into(),
    };
    assert_eq!(
        wire(&weekdays),
        json!({ "kind": "time", "prompt": "Summarize yesterday",
                "schedule": { "cron": "30 9 * * 1-5", "timezone": "Europe/Lisbon" } })
    );
    assert_eq!(weekdays.title(), "Weekdays at 09:30");
    assert_eq!(weekdays.detail(), "Schedule · Europe/Lisbon · Summarize yesterday");

    schedule.at = "25:00".into();
    let bad = TriggerDraft::Schedule {
        schedule: schedule.clone(),
        prompt: "Look".into(),
    };
    assert_eq!(bad.request(), Err(TriggerError::BadSchedule));

    schedule.switch(crate::bot_schedule::Mode::Cron);
    schedule.cron = "* * * * *".into();
    let too_often = TriggerDraft::Schedule {
        schedule,
        prompt: "Look".into(),
    };
    assert_eq!(
        too_often.request(),
        Err(TriggerError::BadSchedule),
        "60 an hour is over 20"
    );
}

#[test]
fn a_github_event_saves_its_filter_and_says_where() {
    let draft = TriggerDraft::Github {
        event: GithubEvent::CheckFails,
        branch: " main ".into(),
        repos: "gateway, , desktop".into(),
        prompt: "Find the cause".into(),
    };
    assert_eq!(
        wire(&draft),
        json!({ "kind": "github", "prompt": "Find the cause",
                "filter": { "event": "check_run", "action": "failure", "branch": "main",
                            "repositories": ["gateway", "desktop"] } })
    );
    assert_eq!(draft.title(), "A check fails on main");
    assert_eq!(draft.detail(), "GitHub · gateway, desktop · Find the cause");

    let push = TriggerDraft::Github {
        event: GithubEvent::Push,
        branch: String::new(),
        repos: String::new(),
        prompt: "Check".into(),
    };
    assert_eq!(wire(&push)["filter"], json!({ "event": "push" }));
    assert_eq!(push.title(), "A push");
}

#[test]
fn slack_needs_a_channel_webhook_needs_nothing_and_every_kind_needs_a_prompt() {
    let slack = TriggerDraft::Slack {
        channel: "#ci".into(),
        prompt: "Answer".into(),
    };
    assert_eq!(wire(&slack)["filter"], json!({ "channel": "ci" }));
    assert_eq!(slack.title(), "A message in #ci");
    let no_channel = TriggerDraft::Slack {
        channel: " # ".into(),
        prompt: "Answer".into(),
    };
    assert_eq!(no_channel.request(), Err(TriggerError::NoChannel));

    let hook = TriggerDraft::Webhook {
        prompt: "Deploy".into(),
    };
    assert_eq!(wire(&hook), json!({ "kind": "webhook", "prompt": "Deploy" }));

    for kind in AddKind::ALL {
        assert_eq!(TriggerDraft::empty(kind).request(), Err(TriggerError::NoPrompt));
        assert_eq!(TriggerDraft::empty(kind).kind(), kind);
    }
}

#[test]
fn times_read_only_as_hours_and_minutes() {
    assert_eq!(parse_time("09:00"), Some((9, 0)));
    assert_eq!(parse_time(" 7:05 "), Some((7, 5)));
    for bad in ["", "9", "24:00", "12:60", "a:b", "12:00:00"] {
        assert_eq!(parse_time(bad), None, "{bad}");
    }
}

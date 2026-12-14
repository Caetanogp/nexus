use super::*;
use serde_json::{Value, json};

fn wire(draft: &TriggerDraft) -> Value {
    serde_json::to_value(draft.request("Europe/Lisbon").expect("checks out")).expect("serializes")
}

#[test]
fn a_schedule_saves_a_cron_on_this_computers_clock_or_every_hour() {
    let weekdays = TriggerDraft::Schedule {
        every: Every::Weekdays,
        at: "09:30".into(),
        prompt: " Summarize yesterday ".into(),
    };
    assert_eq!(
        wire(&weekdays),
        json!({ "kind": "time", "prompt": "Summarize yesterday",
                "schedule": { "cron": "30 9 * * 1-5", "timezone": "Europe/Lisbon" } })
    );
    assert_eq!(weekdays.title(), "Weekdays at 09:30");
    assert_eq!(weekdays.detail(), "Schedule · Summarize yesterday");

    let hourly = TriggerDraft::Schedule {
        every: Every::Hour,
        at: "nonsense".into(),
        prompt: "Look".into(),
    };
    assert_eq!(wire(&hourly)["schedule"]["everySeconds"], 3600);
    assert_eq!(hourly.title(), "Every hour");

    let bad = TriggerDraft::Schedule {
        every: Every::Day,
        at: "25:00".into(),
        prompt: "Look".into(),
    };
    assert_eq!(bad.request("UTC"), Err(TriggerError::BadTime));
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
    assert_eq!(no_channel.request("UTC"), Err(TriggerError::NoChannel));

    let hook = TriggerDraft::Webhook {
        prompt: "Deploy".into(),
    };
    assert_eq!(wire(&hook), json!({ "kind": "webhook", "prompt": "Deploy" }));

    for kind in AddKind::ALL {
        assert_eq!(TriggerDraft::empty(kind).request("UTC"), Err(TriggerError::NoPrompt));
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

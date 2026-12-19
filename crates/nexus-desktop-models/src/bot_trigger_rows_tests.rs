use chrono::FixedOffset;
use nexus_client::bot_triggers::TriggerSchedule;

use super::*;

fn schedule(cron: &str, zone: &str) -> BotTrigger {
    BotTrigger {
        id: "trg_1".into(),
        kind: TriggerKind::Time,
        prompt: "Check CI".into(),
        schedule: Some(TriggerSchedule {
            cron: Some(cron.into()),
            timezone: zone.into(),
            ..Default::default()
        }),
        enabled: true,
        ..Default::default()
    }
}

/// Tuesday, December 15 2026, 10:00 in Paris (09:00 UTC).
fn now() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339("2026-12-15T10:00:00+01:00").expect("a time")
}

#[test]
fn a_schedule_reads_in_plain_words_and_another_trigger_by_its_kind() {
    assert_eq!(title(&schedule("0 9 * * 1-5", "UTC"), &[]), "Weekdays at 09:00");
    let github = BotTrigger {
        kind: TriggerKind::Github,
        ..Default::default()
    };
    assert_eq!(title(&github, &[]), "A GitHub event");
    let check = BotTrigger {
        kind: TriggerKind::Github,
        filter: Some(serde_json::json!({ "kind": "ci_failed", "branch": "main", "repo": "acme/web" })),
        ..Default::default()
    };
    assert_eq!(title(&check, &[]), "A check fails on main");
    let comment = BotTrigger {
        kind: TriggerKind::Github,
        filter: Some(serde_json::json!({ "kind": "comment" })),
        ..Default::default()
    };
    assert_eq!(title(&comment, &[]), "A comment");
}

#[test]
fn a_slack_row_names_its_channel_from_the_list_and_else_as_saved() {
    let slack = |filter| BotTrigger {
        kind: TriggerKind::Slack,
        filter: Some(filter),
        ..Default::default()
    };
    let channels = [SlackChannel {
        id: "C1".into(),
        name: "eng".into(),
        ..Default::default()
    }];
    let mention = slack(serde_json::json!({ "channel": "C1", "kind": "mention" }));
    assert_eq!(title(&mention, &channels), "An @-mention in #eng");
    assert_eq!(title(&mention, &[]), "An @-mention in #C1", "the list is not in yet");
    let old = slack(serde_json::json!({ "channel": "eng-alerts" }));
    assert_eq!(title(&old, &channels), "A message in #eng-alerts");
}

#[test]
fn gateways_next_run_shows_on_this_computers_clock() {
    let mut trigger = schedule("0 9 * * 1-5", "America/New_York");
    trigger.next_run_at = Some("2026-12-15T14:00:00Z".into());
    assert_eq!(when(&trigger, &now(), "Europe/Paris"), "Next: Today 15:00");
    trigger.enabled = false;
    assert_eq!(when(&trigger, &now(), "Europe/Paris"), "Off");
}

#[test]
fn without_gateways_time_the_line_gives_it_where_the_clock_is_known() {
    let local = schedule("0 9 * * 1-5", "Europe/Paris");
    assert_eq!(when(&local, &now(), "Europe/Paris"), "Next: Wed, Dec 16, 09:00");
    let utc = schedule("30 9 * * *", "UTC");
    assert_eq!(when(&utc, &now(), "Europe/Paris"), "Next: Today 09:30 UTC");
    let elsewhere = schedule("0 9 * * *", "Asia/Tokyo");
    assert_eq!(when(&elsewhere, &now(), "Europe/Paris"), "");
}

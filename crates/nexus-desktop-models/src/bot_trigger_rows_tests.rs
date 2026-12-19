use chrono::FixedOffset;
use nexus_client::bot_triggers::TriggerSchedule;
use nexus_client::connector_reads::{LinearTeam, SlackChannel};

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
    let none = Known::default();
    assert_eq!(title(&schedule("0 9 * * 1-5", "UTC"), none), "Weekdays at 09:00");
    let github = BotTrigger {
        kind: TriggerKind::Github,
        ..Default::default()
    };
    assert_eq!(title(&github, none), "A GitHub event");
    let check = BotTrigger {
        kind: TriggerKind::Github,
        filter: Some(serde_json::json!({ "kind": "ci_failed", "branch": "main", "repo": "acme/web" })),
        ..Default::default()
    };
    assert_eq!(title(&check, none), "A check fails on main");
    let comment = BotTrigger {
        kind: TriggerKind::Github,
        filter: Some(serde_json::json!({ "kind": "comment" })),
        ..Default::default()
    };
    assert_eq!(title(&comment, none), "A comment");
}

fn with_filter(kind: TriggerKind, filter: serde_json::Value) -> BotTrigger {
    BotTrigger {
        kind,
        filter: Some(filter),
        ..Default::default()
    }
}

#[test]
fn a_slack_row_names_its_channel_from_the_list_and_else_as_saved() {
    let channels = [SlackChannel {
        id: "C1".into(),
        name: "eng".into(),
        ..Default::default()
    }];
    let known = Known {
        channels: &channels,
        ..Default::default()
    };
    let mention = with_filter(
        TriggerKind::Slack,
        serde_json::json!({ "channel": "C1", "kind": "mention" }),
    );
    assert_eq!(title(&mention, known), "An @-mention in #eng");
    assert_eq!(
        title(&mention, Known::default()),
        "An @-mention in #C1",
        "the list is not in yet"
    );
    let old = with_filter(TriggerKind::Slack, serde_json::json!({ "channel": "eng-alerts" }));
    assert_eq!(title(&old, known), "A message in #eng-alerts");
}

#[test]
fn a_linear_row_names_its_team_and_an_unknown_shape_shows_its_kind() {
    let teams = [LinearTeam {
        id: "team_1".into(),
        name: "Engineering".into(),
        ..Default::default()
    }];
    let known = Known {
        teams: &teams,
        ..Default::default()
    };
    let created = with_filter(
        TriggerKind::Linear,
        serde_json::json!({ "kind": "issue", "action": "create", "teamId": "team_1" }),
    );
    assert_eq!(title(&created, known), "A new issue in Engineering");
    let comment = with_filter(
        TriggerKind::Linear,
        serde_json::json!({ "kind": "comment", "action": "create" }),
    );
    assert_eq!(title(&comment, known), "A Linear comment");
    let other = with_filter(TriggerKind::Linear, serde_json::json!({ "kind": "project" }));
    assert_eq!(title(&other, known), "A Linear event");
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

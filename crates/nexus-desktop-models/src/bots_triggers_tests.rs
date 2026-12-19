use super::*;
use serde_json::{Value, json};

fn wire(draft: &TriggerDraft) -> Value {
    let [request] = &draft.requests(&[]).expect("checks out")[..] else {
        panic!("one request");
    };
    serde_json::to_value(request).expect("serializes")
}

fn request(draft: &TriggerDraft) -> Result<(), TriggerError> {
    draft.requests(&[]).map(|_| ())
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
    assert_eq!(request(&bad), Err(TriggerError::BadSchedule));

    schedule.switch(crate::bot_schedule::Mode::Cron);
    schedule.cron = "* * * * *".into();
    let too_often = TriggerDraft::Schedule {
        schedule,
        prompt: "Look".into(),
    };
    assert_eq!(
        request(&too_often),
        Err(TriggerError::BadSchedule),
        "60 an hour is over 20"
    );
}

#[test]
fn a_github_event_saves_one_trigger_per_repository_and_says_where() {
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let draft = TriggerDraft::Github {
        event: GithubEvent::CheckFails,
        branch: " main ".into(),
        repos: names(&["acme/gateway", "acme/desktop"]),
        prompt: "Find the cause".into(),
    };
    let saved: Vec<Value> = draft
        .requests(&names(&["acme/other"]))
        .expect("checks out")
        .iter()
        .map(|request| serde_json::to_value(request).expect("serializes"))
        .collect();
    assert_eq!(
        saved,
        vec![
            json!({ "kind": "github", "prompt": "Find the cause",
                    "filter": { "kind": "ci_failed", "branch": "main", "repo": "acme/gateway" } }),
            json!({ "kind": "github", "prompt": "Find the cause",
                    "filter": { "kind": "ci_failed", "branch": "main", "repo": "acme/desktop" } }),
        ],
        "the picked repositories, not every one"
    );
    assert_eq!(draft.title(), "A check fails on main");
    assert_eq!(draft.detail(), "GitHub · acme/gateway, acme/desktop · Find the cause");

    let every = TriggerDraft::Github {
        event: GithubEvent::Push,
        branch: String::new(),
        repos: Vec::new(),
        prompt: "Check".into(),
    };
    let repos: Vec<Value> = every
        .requests(&names(&["acme/web", "acme/api"]))
        .expect("checks out")
        .into_iter()
        .map(|request| request.filter.expect("filter")["repo"].clone())
        .collect();
    assert_eq!(
        repos,
        vec![json!("acme/web"), json!("acme/api")],
        "every repository it works in"
    );
    assert_eq!(
        wire(&every)["filter"],
        json!({ "kind": "push" }),
        "no project: any repository"
    );
    assert_eq!(every.title(), "A push");
    assert_eq!(every.detail(), "GitHub · Check");

    let review = TriggerDraft::Github {
        event: GithubEvent::Review,
        branch: "main".into(),
        repos: names(&["a/a", "a/b", "a/c"]),
        prompt: "Answer".into(),
    };
    assert_eq!(review.title(), "A review", "a review has no branch");
    assert_eq!(review.detail(), "GitHub · 3 repositories · Answer");
}

#[test]
fn slack_saves_the_channel_id_in_both_modes_and_every_kind_needs_a_prompt() {
    let slack = |mentions| TriggerDraft::Slack {
        channel: "C024BE91L".into(),
        name: "ci".into(),
        mentions,
        prompt: "Answer".into(),
    };
    assert_eq!(wire(&slack(false))["filter"], json!({ "channel": "C024BE91L" }));
    assert_eq!(slack(false).title(), "A message in #ci");
    assert_eq!(
        wire(&slack(true))["filter"],
        json!({ "channel": "C024BE91L", "kind": "mention" })
    );
    assert_eq!(slack(true).title(), "An @-mention in #ci");
    let no_channel = TriggerDraft::Slack {
        channel: " ".into(),
        name: String::new(),
        mentions: false,
        prompt: "Answer".into(),
    };
    assert_eq!(request(&no_channel), Err(TriggerError::NoChannel));

    for kind in AddKind::ALL {
        assert_eq!(request(&TriggerDraft::empty(kind)), Err(TriggerError::NoPrompt));
        assert_eq!(TriggerDraft::empty(kind).kind(), kind);
    }
}

#[test]
fn linear_saves_its_event_and_team_and_names_the_team_in_its_row() {
    let linear = |event, team: &str, team_name: &str| TriggerDraft::Linear {
        event,
        team: team.into(),
        team_name: team_name.into(),
        prompt: "Triage".into(),
    };
    let created = linear(LinearEvent::IssueCreated, "team_1", "Engineering");
    assert_eq!(
        wire(&created),
        json!({ "kind": "linear", "prompt": "Triage",
                "filter": { "kind": "issue", "action": "create", "teamId": "team_1" } })
    );
    assert_eq!(created.title(), "A new issue in Engineering");
    assert_eq!(created.detail(), "Linear · Triage");
    let comment = linear(LinearEvent::Comment, "team_1", "Engineering");
    assert_eq!(
        wire(&comment)["filter"],
        json!({ "kind": "comment", "action": "create" }),
        "a comment carries no team"
    );
    assert_eq!(comment.title(), "A Linear comment");
}

#[test]
fn times_read_only_as_hours_and_minutes() {
    assert_eq!(parse_time("09:00"), Some((9, 0)));
    assert_eq!(parse_time(" 7:05 "), Some((7, 5)));
    for bad in ["", "9", "24:00", "12:60", "a:b", "12:00:00"] {
        assert_eq!(parse_time(bad), None, "{bad}");
    }
}

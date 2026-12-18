use super::*;
use nexus_client::bot_triggers::{TriggerNotify, TriggerSchedule};
use serde_json::json;

use crate::bot_github::{GithubEvent, NO_PR_OPENS, filter};

fn trigger(id: &str, kind: TriggerKind, filter: Option<Value>) -> BotTrigger {
    BotTrigger {
        id: id.into(),
        kind,
        prompt: "Look".into(),
        filter,
        enabled: true,
        ..Default::default()
    }
}

fn github(id: &str, repo: &str) -> BotTrigger {
    trigger(
        id,
        TriggerKind::Github,
        Some(filter(GithubEvent::Push, "main", Some(repo))),
    )
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

fn every(repos: &[String]) -> Known<'_> {
    Known {
        every: repos,
        ..Default::default()
    }
}

#[test]
fn only_triggers_that_cannot_run_get_a_line() {
    let line = |kind, filter| never_line(&trigger("t", kind, filter));
    assert_eq!(line(TriggerKind::Webhook, None), Some(WEBHOOK_NEVER));
    assert_eq!(line(TriggerKind::Manual, None), Some(MANUAL_NEVER));
    assert_eq!(line(TriggerKind::Mention, None), Some(MENTION_NEVER));
    assert_eq!(
        line(TriggerKind::Github, Some(json!({ "event": "pull_request" }))),
        Some(NO_PR_OPENS),
        "an old GitHub shape that never fired"
    );
    assert_eq!(line(TriggerKind::Github, Some(json!({ "kind": "push" }))), None);
    assert_eq!(line(TriggerKind::Time, None), None);
    assert_eq!(line(TriggerKind::Slack, Some(json!({ "channel": "C024BE91L" }))), None);
    assert_eq!(
        line(TriggerKind::Slack, Some(json!({ "channel": "eng-alerts" }))),
        Some(bot_slack::NAME_NEVER),
        "Slack events carry the channel id, never its name"
    );
}

#[test]
fn a_schedule_reads_back_into_the_schedule_it_saves() {
    let schedule = TriggerSchedule {
        cron: Some("30 9 * * 1-5".into()),
        timezone: "Europe/Lisbon".into(),
        ..Default::default()
    };
    let saved = BotTrigger {
        schedule: Some(schedule.clone()),
        ..trigger("t", TriggerKind::Time, None)
    };
    let draft = draft_of(std::slice::from_ref(&saved), Known::default()).expect("opens");
    let [request] = &draft.requests(&[]).expect("checks out")[..] else {
        panic!("one request");
    };
    assert_eq!(request.schedule, Some(schedule));
    assert_eq!(request.prompt, "Look");
    let no_schedule = trigger("t", TriggerKind::Time, None);
    assert_eq!(draft_of(&[no_schedule], Known::default()), None);
}

#[test]
fn a_github_row_reads_back_its_repositories_and_every_repository_reads_as_none_picked() {
    let row = [github("a", "acme/web"), github("b", "acme/api")];
    let Some(TriggerDraft::Github {
        event, branch, repos, ..
    }) = draft_of(&row, every(&names(&["acme/other"])))
    else {
        panic!("a GitHub form");
    };
    assert_eq!((event, branch.as_str()), (GithubEvent::Push, "main"));
    assert_eq!(repos, names(&["acme/web", "acme/api"]));
    let both = names(&["acme/api", "acme/web"]);
    let Some(TriggerDraft::Github { repos, .. }) = draft_of(&row, every(&both)) else {
        panic!("a GitHub form");
    };
    assert!(repos.is_empty(), "every repository it works in");
    let other = trigger("c", TriggerKind::Github, Some(json!({ "kind": "deploy" })));
    assert_eq!(
        draft_of(&[other], Known::default()),
        None,
        "a filter this app never writes"
    );
}

#[test]
fn a_slack_row_reads_its_channel_id_and_mode_and_an_old_name_opens_with_none_picked() {
    let channels = [SlackChannel {
        id: "C1".into(),
        name: "eng".into(),
        ..Default::default()
    }];
    let known = Known {
        channels: &channels,
        ..Default::default()
    };
    let slack = |filter| trigger("s", TriggerKind::Slack, Some(filter));
    assert_eq!(
        draft_of(&[slack(json!({ "channel": "C1", "kind": "mention" }))], known),
        Some(TriggerDraft::Slack {
            channel: "C1".into(),
            name: "eng".into(),
            mentions: true,
            prompt: "Look".into()
        })
    );
    assert_eq!(
        draft_of(&[slack(json!({ "channel": "eng-alerts" }))], known),
        Some(TriggerDraft::Slack {
            channel: String::new(),
            name: String::new(),
            mentions: false,
            prompt: "Look".into()
        }),
        "a name never matched: pick the channel again"
    );
    let more = slack(json!({ "channel": "C1", "user": "U1" }));
    assert_eq!(draft_of(&[more], known), None, "the form would drop the user");
    for kind in [
        TriggerKind::Webhook,
        TriggerKind::Manual,
        TriggerKind::Mention,
        TriggerKind::Linear,
    ] {
        assert_eq!(draft_of(&[trigger("t", kind, None)], known), None, "{kind:?}");
    }
}

#[test]
fn a_linear_row_reads_its_event_and_team_and_another_shape_does_not_open() {
    let teams = [LinearTeam {
        id: "team_1".into(),
        name: "Engineering".into(),
        ..Default::default()
    }];
    let known = Known {
        teams: &teams,
        ..Default::default()
    };
    let linear = |filter| trigger("l", TriggerKind::Linear, Some(filter));
    assert_eq!(
        draft_of(
            &[linear(
                json!({ "kind": "issue", "action": "update", "teamId": "team_1" })
            )],
            known
        ),
        Some(TriggerDraft::Linear {
            event: bot_linear::LinearEvent::IssueChanged,
            team: "team_1".into(),
            team_name: "Engineering".into(),
            prompt: "Look".into()
        })
    );
    assert_eq!(
        draft_of(&[linear(json!({ "kind": "issue", "action": "remove" }))], known),
        None,
        "a shape the form never writes"
    );
}

#[test]
fn saving_a_github_row_replaces_kept_repositories_adds_new_ones_and_deletes_dropped_ones() {
    let mut web = github("a", "acme/web");
    web.notify = Some(TriggerNotify::OnChange);
    web.enabled = false;
    let row = [web, github("b", "acme/api")];
    let form = TriggerDraft::Github {
        event: GithubEvent::CheckFails,
        branch: "dev".into(),
        repos: names(&["acme/api", "acme/docs"]),
        prompt: "Fix it".into(),
    };
    let requests = form.requests(&[]).expect("checks out");
    let writes = writes(&row, requests.clone());
    let put = BotTriggerRequest {
        enabled: Some(true),
        ..requests[0].clone()
    };
    let post = BotTriggerRequest {
        notify: Some(TriggerNotify::OnChange),
        enabled: Some(false),
        ..requests[1].clone()
    };
    assert_eq!(
        writes,
        vec![
            TriggerWrite::Put("b".into(), put),
            TriggerWrite::Post(post),
            TriggerWrite::Delete("a".into()),
        ],
        "the new repository takes the row's first trigger's settings"
    );
}

#[test]
fn saving_a_schedule_replaces_it_and_keeps_its_other_settings() {
    let mut old = trigger("t", TriggerKind::Time, None);
    old.notify = Some(TriggerNotify::Digest);
    let mut schedule = ScheduleDraft::new("UTC");
    schedule.at = "08:00".into();
    let form = TriggerDraft::Schedule {
        schedule,
        prompt: "Report".into(),
    };
    let requests = form.requests(&[]).expect("checks out");
    let [TriggerWrite::Put(id, request)] = &writes(&[old], requests.clone())[..] else {
        panic!("one replace");
    };
    assert_eq!(id, "t");
    assert_eq!(request.schedule, requests[0].schedule);
    assert_eq!(request.prompt, "Report");
    assert_eq!(request.notify, Some(TriggerNotify::Digest));
}

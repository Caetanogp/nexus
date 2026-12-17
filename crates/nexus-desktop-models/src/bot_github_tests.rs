use super::*;
use serde_json::json;

fn github(id: &str, filter: Value, prompt: &str) -> BotTrigger {
    BotTrigger {
        id: id.into(),
        kind: TriggerKind::Github,
        prompt: prompt.into(),
        filter: Some(filter),
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn a_filter_names_the_events_kind_its_branch_where_it_has_one_and_one_repository() {
    assert_eq!(
        filter(GithubEvent::CheckFails, " main ", Some("acme/web")),
        json!({ "kind": "ci_failed", "branch": "main", "repo": "acme/web" })
    );
    assert_eq!(
        filter(GithubEvent::Push, "main", None),
        json!({ "kind": "push", "ref": "refs/heads/main" })
    );
    assert_eq!(
        filter(GithubEvent::Comment, "main", Some(" ")),
        json!({ "kind": "comment" }),
        "a comment has no branch, and a blank repository is any"
    );
    assert_eq!(
        filter(GithubEvent::Review, "", Some("acme/api")),
        json!({ "kind": "review", "repo": "acme/api" })
    );
}

#[test]
fn a_filter_reads_back_and_another_shape_does_not() {
    for event in GithubEvent::ALL {
        let watch = read(&filter(event, "main", Some("acme/web"))).expect("reads");
        assert_eq!(watch.event, event);
        assert_eq!(watch.repo.as_deref(), Some("acme/web"));
        assert_eq!(watch.branch, if event.has_branch() { "main" } else { "" });
    }
    assert_eq!(read(&json!({ "event": "check_run", "action": "failure" })), None);
    assert_eq!(read(&json!({ "kind": "ci_failed", "action": "failure" })), None);
    assert_eq!(read(&json!({ "kind": "deploy" })), None);
}

#[test]
fn a_row_names_two_repositories_then_counts_them() {
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(repos_line(&[]), "");
    assert_eq!(repos_line(&names(&["acme/web"])), "acme/web");
    assert_eq!(repos_line(&names(&["acme/web", "acme/api"])), "acme/web, acme/api");
    assert_eq!(repos_line(&names(&["a/a", "a/b", "a/c"])), "3 repositories");
}

#[test]
fn triggers_that_differ_only_in_repository_are_one_row() {
    let on =
        |id: &str, repo: &str, prompt: &str| github(id, filter(GithubEvent::CheckFails, "main", Some(repo)), prompt);
    let schedule = BotTrigger {
        id: "t_time".into(),
        kind: TriggerKind::Time,
        prompt: "Fix".into(),
        enabled: true,
        ..Default::default()
    };
    let mut off = on("t_off", "acme/docs", "Fix");
    off.enabled = false;
    let triggers = vec![
        on("t_web", "acme/web", "Fix"),
        schedule,
        on("t_api", "acme/api", "Fix"),
        on("t_other", "acme/web", "Something else"),
        off,
        github("t_any", filter(GithubEvent::CheckFails, "main", None), "Fix"),
    ];
    assert_eq!(groups(&triggers), vec![vec![0, 2], vec![1], vec![3], vec![4], vec![5]]);
    assert_eq!(repos_of([&triggers[0], &triggers[2]]), vec!["acme/web", "acme/api"]);
}

#[test]
fn an_old_trigger_is_rewritten_per_repository_or_said_to_never_run() {
    let old = github(
        "t_old",
        json!({ "event": "check_run", "action": "failure", "branch": "main",
                "repositories": ["acme/web", " ", "acme/api"] }),
        "Find the cause",
    );
    let Some(Upgrade::Rewrite(writes)) = upgrade(&old) else {
        panic!("a check trigger is rewritten");
    };
    let filters: Vec<_> = writes
        .iter()
        .map(|write| write.filter.clone().expect("filter"))
        .collect();
    assert_eq!(
        filters,
        vec![
            json!({ "kind": "ci_failed", "branch": "main", "repo": "acme/web" }),
            json!({ "kind": "ci_failed", "branch": "main", "repo": "acme/api" }),
        ]
    );
    assert!(
        writes
            .iter()
            .all(|write| write.prompt == "Find the cause" && write.enabled == Some(true))
    );

    let push = github("t_push", json!({ "event": "push" }), "Check");
    assert_eq!(
        upgrade(&push),
        Some(Upgrade::Rewrite(vec![BotTriggerRequest {
            filter: Some(json!({ "kind": "push" })),
            ..push.request()
        }]))
    );
    let pr = github("t_pr", json!({ "event": "pull_request", "action": "opened" }), "Review");
    assert_eq!(upgrade(&pr), Some(Upgrade::Never(NO_PR_OPENS)));
    let issue = github("t_issue", json!({ "event": "issues", "action": "opened" }), "Triage");
    assert_eq!(upgrade(&issue), Some(Upgrade::Never(NO_ISSUE_OPENS)));

    let current = github("t_new", filter(GithubEvent::Push, "", Some("acme/web")), "Check");
    assert_eq!(upgrade(&current), None);
    assert_eq!(upgrade(&github("t_x", json!({ "event": "deployment" }), "x")), None);
}

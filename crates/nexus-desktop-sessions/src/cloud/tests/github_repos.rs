use super::*;

#[tokio::test]
async fn github_connection_recovers_then_starts_a_session_without_local_gh_or_a_token() {
    use serde_json::json;
    let dir = Scratch::new("github-start");
    let (_boat, gateway) = rig().await;
    let (machines, env, cloud, _) = device(dir.path(), &gateway, LAPTOP);
    assert_eq!(
        cloud.repos(None).await,
        Err(nexus_cloud::desktop::GITHUB_NOT_CONNECTED.into())
    );
    gateway.set_connections(vec![
        json!({"connector":"github", "scope":"user", "status":"active", "name":"ada"}),
    ]);
    assert!(cloud.account().await.github.connected);
    let repo = |name: &str, year: u16| {
        json!({
            "fullName": name, "url": format!("https://github.com/{name}"), "private": true,
            "pushedAt": format!("{year}-01-01T00:00:00Z")
        })
    };
    gateway.set_own_repositories(vec![
        vec![
            repo("ada/old", 2024),
            repo("acme/api", 2025),
            json!({"fullName":"no-url"}),
        ],
        vec![repo("acme/api", 2026), repo("ada/mid", 2025)],
        vec![repo("ada/third", 2027)],
    ]);
    let repos = cloud.repos(None).await.expect("list after Connect");
    assert_eq!(
        repos.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["acme/api", "ada/mid", "ada/old"]
    );
    assert!(repos[0].private && repos[0].pushed_at > repos[1].pushed_at);
    let repo = repos[0].url.clone();
    let mut plan = start(SESSION_1);
    plan.repo = repo.clone();
    plan.run = crate::cloud::run_of(&repo);
    project_start::start(&machines, &cloud, &|| env.settings(), &plan)
        .await
        .expect("start");
    let calls = gateway.calls();
    let pages: Vec<_> = calls
        .iter()
        .filter(|c| c.path == "/connections/github/repositories")
        .map(|c| c.query.as_str())
        .collect();
    assert_eq!(pages, ["", "", "cursor=page%3D1"]);
    let session = calls
        .iter()
        .find(|c| c.path == "/sessions" && c.method == "POST")
        .expect("session");
    assert!(!session.github_token);
    assert_eq!(session.body["repo"], "acme/api");
}

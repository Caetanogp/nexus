use super::*;

const REPOS: &str = "/connections/github/repositories";

fn connected(gateway: &FakeGateway) {
    gateway.set_connections(vec![json!({
        "connector": "github", "scope": "user", "account": "a1", "status": "active"
    })]);
}

fn repo(name: &str, year: u16) -> Value {
    json!({
        "fullName": name, "url": format!("https://github.com/{name}"),
        "private": true, "pushedAt": format!("{year}-01-01T00:00:00Z")
    })
}

#[tokio::test]
async fn discovery_uses_the_connector_even_with_a_saved_token() {
    let gateway = fake().await;
    connected(&gateway);
    let (env, cloud) = cloud_with(
        &gateway,
        Options {
            github_api: "http://127.0.0.1:1".into(),
            ..Options::default()
        },
    )
    .await;
    keep_token(&env);
    let empty = cloud.repository_list(None).await.expect("connected but empty");
    assert!(empty.complete && empty.repos.is_empty());
    gateway.set_own_repositories(vec![
        vec![repo("ada/api", 2024), repo("ada/web", 2025)],
        vec![
            repo("Ada/API", 2026),
            json!({"fullName":"ada/docs", "url":"https://github.com/ada/docs", "private":false}),
        ],
        vec![repo("ada/third", 2027)],
    ]);
    let list = cloud.repository_list(None).await.expect("the connector list");
    assert!(!list.complete, "a third page remains after deduplication");
    let repos = list.repos;
    assert_eq!(
        repos.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["Ada/API", "ada/web", "ada/docs"]
    );
    assert_eq!(repos[0].pushed_at, parse_time("2026-01-01T00:00:00Z"));
    assert!(repos[0].private && !repos[2].private);
    assert_eq!(repos[2].pushed_at, None);
    let pages = calls_to(&gateway, REPOS);
    assert!(pages.iter().all(|call| !call.github_token));
    assert_eq!(
        pages.iter().map(|call| call.query.as_str()).collect::<Vec<_>>(),
        ["", "", "cursor=page%3D1"]
    );
}

#[tokio::test]
async fn a_filtered_row_cannot_prove_that_other_repositories_are_unreadable() {
    let gateway = fake().await;
    connected(&gateway);
    gateway.set_own_repositories(vec![vec![json!({"fullName":"ada/invalid"}), repo("ada/web", 2026)]]);
    let (_env, cloud) = cloud(&gateway).await;
    let list = cloud.repository_list(None).await.expect("valid rows");
    assert_eq!(list.repos.len(), 1);
    assert!(!list.complete);
}

#[tokio::test]
async fn connector_refusals_do_not_trigger_fallback_or_disable_machines() {
    let gateway = fake().await;
    let (_env, cloud) = cloud(&gateway).await;
    cloud.sync().await.expect("machines");
    let owner = cloud.inner.owner().expect("signed in");
    for (status, code) in [
        (403, "forbidden"),
        (409, "other_conflict"),
        (502, "github_unavailable"),
        (503, "provider_down"),
    ] {
        gateway.refuse_path(REPOS, Some((status, code)));
        let error = cloud.repos(None).await.expect_err("connector refusal");
        assert_ne!(error, GITHUB_NOT_CONNECTED, "{code}");
        assert!(cloud.account_now().availability.available, "{code}");
        cloud.inner.still(owner).expect("same sign-in");
    }
    gateway.refuse_path(REPOS, Some((401, "unauthorized")));
    assert_ne!(cloud.repos(None).await.expect_err("401"), GITHUB_NOT_CONNECTED);
    assert!(cloud.inner.still(owner).is_err(), "401 revokes the sign-in");
}

#[tokio::test]
async fn a_sign_in_change_after_the_first_page_stops_discovery() {
    let gateway = Arc::new(fake().await);
    connected(&gateway);
    gateway.set_own_repositories(vec![vec![repo("ada/old", 2024)], vec![repo("ada/next", 2026)]]);
    let (env, cloud) = cloud(&gateway).await;
    let observer = {
        let gateway = gateway.clone();
        let env = Arc::downgrade(&env);
        nexus_client::Observer::new(move |answer| {
            if answer.path == nexus_client::connectors::GITHUB_REPOSITORIES {
                sign_in(&env.upgrade().expect("device"), &gateway, TOKEN_OTHER);
            }
        })
    };
    let client = env.gateway().expect("signed in").observed(observer);
    *env.gateway.lock().expect("Gateway") = Some(client);
    assert_eq!(cloud.repos(None).await, Err(CHANGED.into()));
    assert_eq!(calls_to(&gateway, REPOS).len(), 1);
}

/// Serve one GitHub API page. A second request means a former sign-in used its token again.
async fn local_page(listener: &tokio::net::TcpListener, rows: usize, before_reply: impl FnOnce()) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (mut stream, _) = listener.accept().await.expect("local GitHub request");
    let mut lines = BufReader::new(&mut stream).lines();
    let request = lines.next_line().await.expect("request").expect("request line");
    assert!(request.starts_with("GET /user/repos?") && request.contains("&page=1 "));
    let mut authorized = false;
    while let Some(line) = lines.next_line().await.expect("header") {
        if line.is_empty() {
            break;
        }
        authorized |= line.eq_ignore_ascii_case("authorization: Bearer gho_local");
    }
    assert!(authorized, "the local API needs the saved token");
    before_reply();
    let body = json!(vec![
        json!({"full_name":"local/web", "html_url":"https://github.com/local/web"});
        rows
    ])
    .to_string();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(reply.as_bytes()).await.expect("reply");
}

async fn local_fallback(gateway: &FakeGateway) -> (Arc<TestEnv>, Cloud, tokio::net::TcpListener) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let (env, cloud) = cloud_with(
        gateway,
        Options {
            github_api: format!("http://{}", listener.local_addr().expect("address")),
            ..Options::default()
        },
    )
    .await;
    keep_token(&env);
    (env, cloud, listener)
}

#[tokio::test]
async fn missing_connection_or_route_uses_only_the_saved_tokens_list() {
    for refusal in [
        None,
        Some((404, "not_found")),
        Some((409, "github_connection_required")),
    ] {
        let gateway = Arc::new(fake().await);
        let (env, cloud, listener) = local_fallback(&gateway).await;
        // On the coded 409 the connection disappears between pages.
        if matches!(refusal, Some((409, _))) {
            connected(&gateway);
            gateway.set_own_repositories(vec![vec![repo("ada/first", 2024)], vec![repo("ada/next", 2026)]]);
            let gateway = gateway.clone();
            let observer = nexus_client::Observer::new(move |_| gateway.refuse_path(REPOS, refusal));
            let client = env.gateway().expect("signed in").observed(observer);
            *env.gateway.lock().expect("Gateway") = Some(client);
        } else {
            gateway.refuse_path(REPOS, refusal);
        }
        let (repos, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(cloud.repos(None), local_page(&listener, 1, || {}))
        })
        .await
        .expect("fallback request");
        let repos = repos.expect("local list");
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].name, "local/web");
        let pages = calls_to(&gateway, REPOS);
        assert_eq!(pages.len(), if matches!(refusal, Some((409, _))) { 2 } else { 1 });
        assert!(pages.iter().all(|call| !call.github_token));
    }
}

#[tokio::test]
async fn local_github_pages_stop_when_the_sign_in_changes() {
    let gateway = fake().await;
    let (env, cloud, listener) = local_fallback(&gateway).await;
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let read = cloud.repos(None);
        tokio::pin!(read);
        tokio::select! {
            () = local_page(&listener, 100, || sign_in(&env, &gateway, TOKEN_OTHER)) => (),
            answer = &mut read => panic!("no local request: {answer:?}"),
        }
        tokio::select! {
            answer = read => answer,
            _ = listener.accept() => panic!("requested page two after sign-in changed"),
        }
    })
    .await
    .expect("local fallback");
    assert_eq!(result, Err(CHANGED.into()));
}

#[tokio::test]
async fn a_remaining_cursor_not_the_visible_row_count_makes_a_list_partial() {
    let gateway = fake().await;
    connected(&gateway);
    let (_env, cloud) = cloud(&gateway).await;
    let pages = vec![vec![repo("Ada/API", 2024)], vec![repo("ada/api", 2026)]];
    let mut more = pages.clone();
    more.push(vec![repo("ada/only-on-page-three", 2025)]);
    gateway.set_own_repositories(more);
    let partial = cloud.repository_list(None).await.expect("partial");
    assert!(!partial.complete);
    assert_eq!(partial.repos.len(), 1);
    assert_eq!(partial.repos[0].name, "ada/api");
    assert_eq!(calls_to(&gateway, REPOS).len(), 2);
    gateway.set_own_repositories(pages);
    let full = cloud.repository_list(None).await.expect("complete");
    assert!(full.complete);
    assert_eq!(full.repos, partial.repos);
    assert_eq!(calls_to(&gateway, REPOS).len(), 4);
}

#[tokio::test]
async fn a_second_page_provider_error_neither_leaks_partial_results_nor_uses_local_github() {
    let gateway = Arc::new(fake().await);
    connected(&gateway);
    gateway.set_own_repositories(vec![vec![repo("ada/private", 2024)], vec![repo("ada/next", 2026)]]);
    let (env, cloud, listener) = local_fallback(&gateway).await;
    cloud.sync().await.expect("machines");
    let observer = {
        let gateway = gateway.clone();
        nexus_client::Observer::new(move |answer| {
            if answer.path == nexus_client::connectors::GITHUB_REPOSITORIES {
                gateway.refuse_path(REPOS, Some((503, "provider_down")));
            }
        })
    };
    // Count page requests, not the transport's retries of a 503.
    let mut options = env.gateway().expect("signed in").options().clone();
    options.retry = false;
    *env.gateway.lock().expect("Gateway") = Some(Client::new(options).observed(observer));
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            result = cloud.repos(None) => result,
            _ = listener.accept() => panic!("503 must not use the saved token"),
        }
    })
    .await
    .expect("bounded repository read");
    let error = result.expect_err("do not return page one as a complete list");
    assert_ne!(error, GITHUB_NOT_CONNECTED);
    assert!(cloud.account_now().availability.available);
    let calls = calls_to(&gateway, REPOS);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].query, "");
    assert_eq!(calls[1].query, "cursor=page%3D1");
    assert!(calls.iter().all(|call| !call.github_token));
}

#[tokio::test]
async fn a_start_sends_only_a_locally_saved_token() {
    let gateway = fake().await;
    connected(&gateway);
    let (env, cloud) = cloud(&gateway).await;
    assert!(cloud.account().await.github.connected);
    // The fake refuses this project. We only need the request headers.
    let start = sessions::SessionStart {
        target: sessions::Target::Project("prj_abcdefabcdef".into()),
        agent: "codex".into(),
        model: None,
        permission_mode: "default".into(),
        effort: None,
        prompt: "Fix the login".into(),
        title: "Fix the login".into(),
        key: "req-1".into(),
        payer: "nexus",
        app_creation_id: None,
        account: None,
    };
    let _ = cloud.start_session(&start).await;
    keep_token(&env);
    let _ = cloud.start_session(&start).await;
    let sent = calls_to(&gateway, "/sessions");
    assert_eq!(
        sent.iter().map(|call| call.github_token).collect::<Vec<_>>(),
        [false, true]
    );
}

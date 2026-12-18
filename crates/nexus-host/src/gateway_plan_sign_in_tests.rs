//! A plan launch on a cloud machine before the app delivered the person's sign-in. Gateway starts the session as soon
//! as the machine's own setup is ready, and the app may write `agent.env` seconds later.

use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

const TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

/// A Gateway that allows personal plans and opens agent sessions.
async fn gateway() -> String {
    nexus_client::install_tls();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut request = vec![0u8; 64 * 1024];
                let read = stream.read(&mut request).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&request[..read]).into_owned();
                let (status, body) = match head.split_whitespace().nth(1).unwrap_or("/") {
                    "/v1/orgs/settings" => (200, json!({ "agentSubscriptions": true })),
                    "/v1/agents/sessions" => (200, json!({ "id": "ses_1" })),
                    "/v1/models?status=all" => (200, json!({ "data": [] })),
                    _ => (404, json!({})),
                };
                let body = body.to_string();
                let answer = format!(
                    "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    url
}

/// The machine once its setup is ready: `cloud.json`, and no `agent.env` yet.
async fn machine(wait: Duration) -> (tempfile::TempDir, Arc<HeadlessHost>, String) {
    let dir = tempfile::tempdir().expect("host folder");
    std::fs::write(
        dir.path().join("cloud.json"),
        r#"{"machineId":"bx_1","setup":{"repo":"acme/web","grant":"gr_1"}}"#,
    )
    .expect("cloud.json");
    std::fs::write(dir.path().join("setup.json"), r#"{"repo":"acme/web","state":"ready"}"#).expect("setup.json");
    let claude = dir.path().join("claude");
    nexus_workbench::process::write_fake_script(&claude, "#!/bin/sh\nexit 0\n");
    let gateway = gateway().await;
    // The machine's own key: the launch asks for the project's secrets with it, and the fake answers none (404).
    let key = json!({ "gateway": gateway, "token": "nx_test", "label": "bx_1" }).to_string();
    nexus_client::config::write_private(
        &dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE),
        key.as_bytes(),
    )
    .expect("the machine's key");
    let credentials = crate::files::Credentials {
        gateway: gateway.clone(),
        token: "nx_test".into(),
        org: Some("acme".into()),
        label: "test".into(),
    };
    let mut host = HeadlessHost::new(
        Some(&credentials),
        dir.path().to_path_buf(),
        Hub::new(),
        Shell::sh(),
        true,
        LocalProvidersOptIn::Disabled,
    );
    host.plan_sign_in_wait = wait;
    let home = dir.path().join("home").to_string_lossy().into_owned();
    host.plan_sign_in_env = Some(HashMap::from([("HOME".into(), home)]));
    let _ = host.program_override.set(claude);
    (dir, Arc::new(host), gateway)
}

fn request(gateway: &str, dir: &Path, via: Via) -> LaunchRequest {
    LaunchRequest {
        thread_id: "t".into(),
        agent: SessionAgent::Claude,
        cwd: dir.to_path_buf(),
        model: None,
        via,
        required_payer: None,
        provider: None,
        account_dir: None,
        args: Vec::new(),
        scope: format!("{gateway}|acme").into(),
        prompt_counts: None,
        memory_sharing: nexus_agent_memory::Sharing::Off,
    }
}

/// Setup ready, the launch comes, then the app's next poll writes `agent.env`: the agent starts signed in.
#[tokio::test]
async fn a_plan_launch_before_agent_env_waits_and_starts_signed_in() {
    let (dir, host, gateway) = machine(Duration::from_secs(20)).await;
    let launch = tokio::spawn(host.launch(request(&gateway, dir.path(), Via::Subscription)));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!launch.is_finished(), "the launch did not wait for the sign-in");
    nexus_client::config::write_private(
        &dir.path().join("agent.env"),
        format!("{TOKEN}=fixture-plan\n").as_bytes(),
    )
    .expect("agent.env");
    let launch = launch.await.expect("launch task").expect("launched");
    assert_eq!(launch.spawn.env.get(TOKEN).map(String::as_str), Some("fixture-plan"));
}

/// No sign-in comes: the launch is refused with what to do, never started signed out.
#[tokio::test]
async fn a_plan_launch_with_no_sign_in_is_refused_after_the_wait() {
    let (dir, host, gateway) = machine(Duration::from_millis(300)).await;
    let Err(refused) = host.launch(request(&gateway, dir.path(), Via::Subscription)).await else {
        panic!("started signed out");
    };
    assert!(
        refused.contains("plan sign-in") && refused.contains("Settings › Cloud") && refused.contains("Team API"),
        "{refused}"
    );
}

/// Nexus pays, an extra account has its own folder, and a person who signed in on the machine needs no token: none of
/// these waits.
#[tokio::test]
async fn a_launch_that_needs_no_token_does_not_wait() {
    let (dir, host, gateway) = machine(Duration::from_secs(60)).await;
    let soon = |request| tokio::time::timeout(Duration::from_secs(20), host.launch(request));
    soon(request(&gateway, dir.path(), Via::Nexus))
        .await
        .expect("a run paid by Nexus waited")
        .expect("launched");

    let account = LaunchRequest {
        account_dir: Some(dir.path().join("account")),
        ..request(&gateway, dir.path(), Via::Subscription)
    };
    soon(account).await.expect("an extra account waited").expect("launched");

    let claude = dir.path().join("home/.claude");
    std::fs::create_dir_all(&claude).expect("Claude's folder");
    std::fs::write(claude.join(".credentials.json"), "{}").expect("the machine's own sign-in");
    soon(request(&gateway, dir.path(), Via::Subscription))
        .await
        .expect("the machine's own sign-in waited")
        .expect("launched");
}

/// Codex on the ChatGPT plan: the launch waits while the person enters the device code, then starts once Codex wrote
/// its own `auth.json` on the machine. Nothing of it comes from `agent.env`.
#[tokio::test]
async fn a_codex_plan_launch_waits_for_the_machines_own_sign_in() {
    let (dir, mut host, gateway) = machine(Duration::from_secs(60)).await;
    Arc::get_mut(&mut host).expect("one host").device_sign_in_wait = Duration::from_secs(20);
    let codex = LaunchRequest {
        agent: SessionAgent::Codex,
        ..request(&gateway, dir.path(), Via::Subscription)
    };
    let launch = tokio::spawn(host.launch(codex));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!launch.is_finished(), "the launch did not wait for Codex's sign-in");
    let folder = dir.path().join("home/.codex");
    std::fs::create_dir_all(&folder).expect("Codex's folder");
    std::fs::write(folder.join("auth.json"), r#"{"tokens":{}}"#).expect("the machine's own sign-in");
    let launch = launch.await.expect("launch task").expect("launched");
    assert!(!launch.spawn.env.contains_key(TOKEN));
}

/// Nobody enters the code: the launch is refused after the wait with what to do, never started signed out.
#[tokio::test]
async fn a_codex_plan_launch_with_no_sign_in_is_refused_after_the_wait() {
    let (dir, mut host, gateway) = machine(Duration::from_secs(60)).await;
    Arc::get_mut(&mut host).expect("one host").device_sign_in_wait = Duration::from_millis(300);
    let codex = LaunchRequest {
        agent: SessionAgent::Codex,
        ..request(&gateway, dir.path(), Via::Subscription)
    };
    let Err(refused) = host.launch(codex).await else {
        panic!("started signed out");
    };
    assert!(
        refused.contains("not signed in on this cloud machine") && refused.contains("new code"),
        "{refused}"
    );
}

/// A session on a token account starts with that account's token, not the default one, and keeps `~/.claude`.
#[tokio::test]
async fn a_token_account_swaps_the_token_and_keeps_the_config_folder() {
    let (dir, host, gateway) = machine(Duration::from_secs(60)).await;
    nexus_client::config::write_private(
        &dir.path().join("agent.env"),
        format!("{TOKEN}=fixture-own\n").as_bytes(),
    )
    .expect("agent.env");
    let picked = nexus_workbench::provision::PlanAccount {
        agent: SessionAgent::Claude,
        id: "c_7".into(),
        token: Some("fixture-picked".into()),
    };
    crate::plan_accounts::apply(dir.path(), &[picked]);
    let account = dir.path().join("accounts/claude/c_7");
    let request = || LaunchRequest {
        account_dir: Some(account.clone()),
        ..request(&gateway, dir.path(), Via::Subscription)
    };
    let launch = host.launch(request()).await.expect("launched");
    assert_eq!(launch.spawn.env.get(TOKEN).map(String::as_str), Some("fixture-picked"));
    let config = launch.spawn.env.get("CLAUDE_CONFIG_DIR");
    assert!(config.is_none_or(|dir| !dir.contains("c_7")), "{config:?}");
    assert!(launch.spawn.args.iter().all(|arg| !arg.contains("fixture-picked")));

    // A file others can read is no sign-in: the launch is refused, not moved to the default account.
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(account.join("agent.env"), std::fs::Permissions::from_mode(0o644)).expect("mode");
    assert!(
        host.launch(request())
            .await
            .is_err_and(|error| error.contains("plan sign-in"))
    );
}

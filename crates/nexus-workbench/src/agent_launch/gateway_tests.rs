use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;
use crate::agent_launch::tests::{auto_request, fake_gateway};
use crate::event::SessionAgent;

#[tokio::test]
async fn codex_launch_keeps_each_hosts_tools_and_checks_web_policy_where_available() {
    nexus_client::install_tls();
    let root = std::env::temp_dir().join(format!("gateway-launch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("test root");
    let codex = root.join("codex");
    crate::process::write_fake_script(
        &codex,
        r#"#!/bin/sh
if [ "$1 $2" = "debug models" ]; then
    printf '%s' '{"models":[]}'
else
    printf '%s\n' "$TOOLS"
    printf '%s\n' "$@"
fi
"#,
    );
    let mut request = auto_request(Via::Nexus);
    request.agent = SessionAgent::Codex;
    request.cwd = root.clone();
    request.model = Some("gpt-example".into());
    request.args = Vec::new();

    for (kind, tool_names, engine, blocked) in [
        ("desktop", &["nexus", "nexus_browser"][..], Some("borrowed"), false),
        ("cloud", &["nexus"][..], Some("borrowed"), false),
        ("cloud", &["nexus"][..], Some("off"), true),
        ("cloud", &["nexus"][..], None, true),
        ("headless", &[][..], Some("borrowed"), true),
        ("cli", &[][..], Some("borrowed"), true),
    ] {
        let settings_read = Arc::new(AtomicBool::new(false));
        let read = settings_read.clone();
        let (gateway, server) = fake_gateway(move |path, _| match path {
            "/v1/orgs/settings" => {
                read.store(true, Ordering::Relaxed);
                match engine {
                    Some(engine) => (200, json!({"webSearch.engine": engine})),
                    None => (503, json!({})),
                }
            }
            "/v1/agents/sessions" => (200, json!({"id": "sess_launch", "team": "team", "access": "nexus"})),
            "/v1/models?status=all" => (200, json!({"data": []})),
            _ => (404, json!({})),
        })
        .await;
        let client = Client::new(nexus_client::ClientOptions::new(&gateway));
        let prices = RwLock::new(Catalog::default());
        let configure = |session_id: String, args| async move {
            assert_eq!(session_id, "sess_launch");
            Ok(HostSetup {
                args,
                env: HashMap::from([("TOOLS".into(), tool_names.join(","))]),
                configured_mcp: Some(tool_names.iter().map(|name| (*name).to_owned()).collect()),
                ..HostSetup::default()
            })
        };
        let placement = match kind {
            "desktop" => Placement::Desktop {
                usage_data: false,
                configure,
            },
            "cloud" => Placement::Cloud { configure },
            "headless" => Placement::Headless { configure },
            _ => Placement::CliServe { configure },
        };
        let started = Start {
            client: &client,
            gateway: &gateway,
            token: "test-token",
            data: &root,
            program: &codex,
            request: &request,
            launch_env: HashMap::new(),
            launch_home: None,
            auto: None,
            prices: &prices,
        }
        .run(placement, |_, _| {})
        .await
        .expect("launch");
        assert_eq!(started.nexus_session.as_deref(), Some("sess_launch"));
        let output = crate::process::async_command(&started.spawn.program)
            .args(&started.spawn.args)
            .env_clear()
            .envs(&started.spawn.env)
            .current_dir(&started.spawn.cwd)
            .output()
            .await
            .expect("fake Codex");
        assert!(output.status.success());
        let received = String::from_utf8(output.stdout).expect("fake Codex output");
        assert_eq!(received.lines().next(), Some(tool_names.join(",").as_str()), "{kind}");
        assert_eq!(
            received.contains("web_search=\"disabled\""),
            blocked,
            "{kind}: {received}"
        );
        assert_eq!(
            settings_read.load(Ordering::Relaxed),
            matches!(kind, "desktop" | "cloud")
        );
        server.abort();
    }
    std::fs::remove_dir_all(root).expect("test cleanup");
}

#[tokio::test]
async fn cloud_launch_omits_plan_telemetry_even_when_the_tier_is_known() {
    nexus_client::install_tls();
    let root = std::env::temp_dir().join(format!("gateway-launch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("test root");
    let account = root.join("known-codex-account");
    let codex = root.join("codex");
    crate::process::write_fake_script(&codex, "#!/bin/sh\nprintf '%s' '{\"models\":[]}'\n");
    crate::plan_tier::remember(SessionAgent::Codex, Some(&account), Some("plus"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let received = seen.clone();
    let (gateway, server) = fake_gateway(move |path, body| match path {
        "/v1/agents/sessions" => {
            let body = serde_json::from_str::<Value>(body).expect("session JSON");
            received.lock().expect("session requests").push(body);
            (200, json!({"id": "sess_plan", "access": "nexus"}))
        }
        "/v1/models?status=all" => (200, json!({"data": []})),
        _ => (404, json!({})),
    })
    .await;
    let client = Client::new(nexus_client::ClientOptions::new(&gateway));
    let prices = RwLock::new(Catalog::default());
    let mut request = auto_request(Via::Nexus);
    request.agent = SessionAgent::Codex;
    request.cwd = root.clone();
    request.account_dir = Some(account.clone());
    request.model = Some("gpt-example".into());
    request.args = Vec::new();

    let configure = |_, args| async {
        Ok(HostSetup {
            args,
            ..HostSetup::default()
        })
    };
    for placement in [
        Placement::Cloud { configure },
        Placement::Desktop {
            usage_data: true,
            configure,
        },
    ] {
        Start {
            client: &client,
            gateway: &gateway,
            token: "test-token",
            data: &root,
            program: &codex,
            request: &request,
            launch_env: HashMap::new(),
            launch_home: None,
            auto: None,
            prices: &prices,
        }
        .run(placement, |_, _| {})
        .await
        .expect("launch");
    }
    let bodies = seen.lock().expect("requests");
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].get("plan").is_none());
    assert_eq!(bodies[1]["plan"], "plus");
    crate::plan_tier::forget(SessionAgent::Codex, Some(&account));
    server.abort();
    std::fs::remove_dir_all(root).expect("test cleanup");
}

#[tokio::test]
async fn each_launch_names_its_thread_as_the_conversation() {
    nexus_client::install_tls();
    let root = std::env::temp_dir().join(format!("gateway-conversation-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("test root");
    let codex = root.join("codex");
    crate::process::write_fake_script(&codex, "#!/bin/sh\nprintf '%s' '{\"models\":[]}'\n");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let received = seen.clone();
    let (gateway, server) = fake_gateway(move |path, body| match path {
        "/v1/agents/sessions" => {
            let body = serde_json::from_str::<Value>(body).expect("session JSON");
            received.lock().expect("session requests").push(body);
            (200, json!({"id": "sess_conversation", "access": "nexus"}))
        }
        "/v1/models?status=all" => (200, json!({"data": []})),
        _ => (404, json!({})),
    })
    .await;
    let client = Client::new(nexus_client::ClientOptions::new(&gateway));
    let prices = RwLock::new(Catalog::default());
    let configure = |_, args| async {
        Ok(HostSetup {
            args,
            ..HostSetup::default()
        })
    };
    let long = format!("t_{}", "x".repeat(127));
    // The same thread twice (a restart opens a new session), another thread, then IDs Gateway would refuse.
    let threads = ["t_a1", "t_a1", "t_b2", "", "t bad", "t_\u{e9}", long.as_str()];
    for (index, thread) in threads.iter().enumerate() {
        let mut request = auto_request(Via::Nexus);
        request.agent = SessionAgent::Codex;
        request.cwd = root.clone();
        request.model = Some("gpt-example".into());
        request.args = Vec::new();
        request.thread_id = (*thread).into();
        let placement = if index % 2 == 0 {
            Placement::Desktop {
                usage_data: false,
                configure,
            }
        } else {
            Placement::Cloud { configure }
        };
        Start {
            client: &client,
            gateway: &gateway,
            token: "test-token",
            data: &root,
            program: &codex,
            request: &request,
            launch_env: HashMap::new(),
            launch_home: None,
            auto: None,
            prices: &prices,
        }
        .run(placement, |_, _| {})
        .await
        .expect("launch");
    }
    let bodies = seen.lock().expect("requests");
    let conversations: Vec<Option<&str>> = bodies.iter().map(|body| body["conversation"].as_str()).collect();
    assert_eq!(
        conversations,
        [Some("t_a1"), Some("t_a1"), Some("t_b2"), None, None, None, None]
    );
    for body in &bodies[3..] {
        assert!(body.get("conversation").is_none(), "{body}");
    }
    server.abort();
    std::fs::remove_dir_all(root).expect("test cleanup");
}

#[tokio::test]
async fn session_key_mint_controls_launch_and_closes_refused_sessions() {
    nexus_client::install_tls();
    let root = std::env::temp_dir().join(format!("session-key-mint-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("test root");
    let program = root.join("claude");
    let mut request = auto_request(Via::Nexus);
    request.model = Some("claude-example".into());

    let error = |status, code, message| Some((status, json!({"error": {"code": code, "message": message}})));
    let cases = [
        ("minted", Some((200, json!({"token": "nxa_test"}))), true, true),
        (
            "scope",
            error(403, "machine_token_scope", "outside machine scope"),
            false,
            true,
        ),
        ("forbidden", error(403, "permission_error", "forbidden"), false, true),
        ("disabled", error(404, "not_found", "no such endpoint"), true, true),
        ("missing route", Some((404, json!({}))), true, true),
        (
            "missing session",
            error(404, "not_found", "no agent session sess_mint"),
            false,
            true,
        ),
        ("wrong method", Some((405, json!({}))), true, true),
        ("rate limit", error(429, "rate_limited", "try again"), false, false),
        (
            "unavailable",
            error(503, "unavailable", "Gateway unavailable"),
            false,
            false,
        ),
        ("transport error", None, false, false),
    ];

    for (case, answer, cloud_starts, local_starts) in cases {
        for (kind, starts) in [
            ("cloud", cloud_starts),
            ("desktop", local_starts),
            ("headless", local_starts),
            ("cli", local_starts),
        ] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let received = calls.clone();
            let answer = answer.clone();
            let (gateway, server) = fake_gateway(move |path, _| {
                received.lock().expect("Gateway requests").push(path.to_owned());
                match path {
                    "/v1/agents/sessions" => Some((200, json!({"id": "sess_mint"}))),
                    "/v1/agents/sessions/sess_mint/token" => answer.clone(),
                    "/v1/agents/sessions/sess_mint/end" => Some((200, json!({}))),
                    _ => Some((404, json!({}))),
                }
            })
            .await;
            let mut options = nexus_client::ClientOptions::new(&gateway);
            options.retry = false;
            let client = Client::new(options);
            let configure = |_, args| async move {
                assert!(starts, "{kind} {case} reached host setup");
                Ok(HostSetup {
                    args,
                    ..HostSetup::default()
                })
            };
            let placement = match kind {
                "cloud" => Placement::Cloud { configure },
                "desktop" => Placement::Desktop {
                    usage_data: false,
                    configure,
                },
                "headless" => Placement::Headless { configure },
                _ => Placement::CliServe { configure },
            };

            let started = Start {
                client: &client,
                gateway: &gateway,
                token: "nx_test",
                data: &root,
                program: &program,
                request: &request,
                launch_env: HashMap::new(),
                launch_home: None,
                auto: None,
                prices: &RwLock::new(Catalog::default()),
            }
            .run(placement, |key, _| {
                assert!(starts, "{kind} {case} prepared an agent environment");
                if case == "minted" {
                    assert!(key.session().is_some(), "{kind} did not use the issued key");
                } else {
                    assert_eq!(*key, AgentKey::SignIn, "{kind} {case}");
                }
            })
            .await;

            let calls = calls.lock().expect("Gateway requests");
            assert!(calls.iter().any(|path| path.ends_with("/token")), "{kind} {case}");
            assert_eq!(
                calls.iter().any(|path| path.ends_with("/end")),
                !starts,
                "{kind} {case}"
            );
            if starts {
                assert!(started.is_ok(), "{kind} {case} did not start");
            } else {
                let message = started.expect_err("refused launch");
                assert!(message.contains("session key"), "{kind} {case}: {message}");
                if kind == "cloud" && local_starts {
                    assert!(message.contains("Start a local session"), "{case}: {message}");
                }
            }
            server.abort();
        }
    }
    std::fs::remove_dir_all(root).expect("test cleanup");
}

#[test]
fn forwards_the_chosen_model_to_opencode_config() {
    assert_eq!(model_for_launch(Agent::Opencode, Some("m1"), Some("m1")), Some("m1"));
    for agent in [Agent::Claude, Agent::Codex, Agent::Antigravity] {
        assert_eq!(model_for_launch(agent, Some("m1"), Some("m1")), None);
        assert_eq!(model_for_launch(agent, None, Some("m1")), Some("m1"));
    }
}

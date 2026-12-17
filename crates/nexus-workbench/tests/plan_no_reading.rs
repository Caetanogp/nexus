use std::collections::HashMap;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::harness::{PlanDepth, PlanProbe, harness};
use nexus_workbench::plan_tier;
use nexus_workbench::plans::{NoReading, claude, codex};

#[tokio::test]
async fn claude_process_failure_returns_a_failed_reason() {
    let dir = tempfile::tempdir().expect("create a Claude fixture");
    let home = dir.path().to_string_lossy().into_owned();
    plan_tier::remember(SessionAgent::Claude, Some(dir.path()), Some("max"));
    let env = HashMap::from([
        ("HOME".into(), home.clone()),
        ("USERPROFILE".into(), home),
        ("FAKE_CLAUDE_FAIL_START".into(), "1".into()),
    ]);
    let plan = claude(
        env!("CARGO_BIN_EXE_fake-claude").into(),
        env,
        None,
        Some(dir.path().to_owned()),
    )
    .await;
    assert_eq!(plan.no_reading, Some(NoReading::Failed));
    assert!(!plan.signed_in && plan.limits.is_empty() && plan.error.is_some());
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), Some("max"));
    plan_tier::forget(SessionAgent::Claude, Some(dir.path()));
}

#[tokio::test]
async fn claude_init_failure_keeps_the_last_tier() {
    let dir = tempfile::tempdir().expect("create a Claude fixture");
    let read = |key: &str, value: &str| {
        claude(
            env!("CARGO_BIN_EXE_fake-claude").into(),
            HashMap::from([(key.into(), value.into())]),
            None,
            Some(dir.path().to_owned()),
        )
    };
    let initial = read("FAKE_CLAUDE_INIT_ACCOUNT", r#"{"subscriptionType":"max"}"#).await;
    assert!(initial.signed_in);
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), Some("max"));

    let failed = read("FAKE_CLAUDE_FAIL_INIT", "1").await;
    assert_eq!(failed.no_reading, Some(NoReading::Failed));
    assert!(!failed.signed_in && failed.limits.is_empty() && failed.error.is_none());
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), Some("max"));

    let ambiguous = read("FAKE_CLAUDE_INIT_ACCOUNT", r#"{"tokenSource":"ANTHROPIC_AUTH_TOKEN"}"#).await;
    assert_eq!(ambiguous.no_reading, None);
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), Some("max"));

    let signed_out = read("FAKE_CLAUDE_INIT_ACCOUNT", r#"{"tokenSource":"none"}"#).await;
    assert_eq!(signed_out.no_reading, Some(NoReading::SignedOut));
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), None);

    let signed_in = read("FAKE_CLAUDE_INIT_ACCOUNT", r#"{"subscriptionType":"max"}"#).await;
    assert!(signed_in.signed_in);
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), Some("max"));
    let api_key = read("FAKE_CLAUDE_INIT_ACCOUNT", r#"{"authMethod":"api_key"}"#).await;
    assert_eq!(api_key.no_reading, Some(NoReading::ApiKey));
    assert_eq!(plan_tier::known(SessionAgent::Claude, Some(dir.path())), None);
}

#[tokio::test]
async fn codex_failed_account_reads_keep_the_last_tier() {
    let dir = tempfile::tempdir().expect("create a Codex fixture");
    let read = |env| {
        codex(
            env!("CARGO_BIN_EXE_fake-codex").into(),
            env,
            None,
            Some(dir.path().to_owned()),
        )
    };
    let initial = read(HashMap::new()).await;
    assert!(initial.signed_in && !initial.limits.is_empty());
    assert_eq!(plan_tier::known(SessionAgent::Codex, Some(dir.path())), Some("pro"));

    let ambiguous = read(HashMap::from([(
        "FAKE_CODEX_ACCOUNT_REPLY".into(),
        r#"{"result":{"account":null,"requiresOpenaiAuth":false}}"#.into(),
    )]))
    .await;
    assert_eq!(ambiguous.no_reading, None);
    assert!(!ambiguous.signed_in && ambiguous.limits.is_empty());
    assert_eq!(plan_tier::known(SessionAgent::Codex, Some(dir.path())), Some("pro"));

    // The limits reply reports Free even when the account read fails.
    for (reply, reason, tier) in [
        (
            r#"{"error":{"code":-32000,"message":"account unavailable"}}"#,
            NoReading::Failed,
            Some("pro"),
        ),
        (
            r#"{"error":{"code":-32601,"message":"method not found"}}"#,
            NoReading::Unsupported,
            Some("pro"),
        ),
        (
            r#"{"result":{"account":{"type":"apiKey","planType":"free"}}}"#,
            NoReading::ApiKey,
            None,
        ),
    ] {
        let plan = read(HashMap::from([("FAKE_CODEX_ACCOUNT_REPLY".into(), reply.into())])).await;
        assert_eq!(plan.no_reading, Some(reason), "{reply}");
        assert!(
            !plan.signed_in && plan.limits.is_empty() && plan.error.is_none(),
            "{reply}"
        );
        assert_eq!(plan_tier::known(SessionAgent::Codex, Some(dir.path())), tier, "{reply}");
    }

    let signed_in = read(HashMap::new()).await;
    assert!(signed_in.signed_in);
    assert_eq!(plan_tier::known(SessionAgent::Codex, Some(dir.path())), Some("pro"));
    let signed_out = read(HashMap::from([(
        "FAKE_CODEX_ACCOUNT_REPLY".into(),
        r#"{"result":{"account":null,"requiresOpenaiAuth":true}}"#.into(),
    )]))
    .await;
    assert_eq!(signed_out.no_reading, Some(NoReading::SignedOut));
    assert!(!signed_out.signed_in && signed_out.limits.is_empty());
    assert_eq!(plan_tier::known(SessionAgent::Codex, Some(dir.path())), None);
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_log_without_auth_evidence_keeps_the_last_tier() {
    let dir = tempfile::tempdir().expect("create a Grok fixture");
    plan_tier::remember(SessionAgent::Grok, Some(dir.path()), Some("SuperGrok"));
    let plan = harness(SessionAgent::Grok)
        .read_plan(
            PlanProbe {
                program: dir.path().join("not-installed"),
                env: HashMap::from([("GROK_HOME".into(), dir.path().to_string_lossy().into_owned())]),
                account: None,
                dir: None,
                cwd: Some(dir.path().to_owned()),
            },
            PlanDepth::CachedOnly,
        )
        .expect("Grok log reader")
        .await;
    assert_eq!(plan.no_reading, None);
    assert!(!plan.signed_in && plan.limits.is_empty());
    assert_eq!(
        plan_tier::known(SessionAgent::Grok, Some(dir.path())),
        Some("supergrok")
    );
    plan_tier::forget(SessionAgent::Grok, Some(dir.path()));
}

#[tokio::test]
async fn claude_tier_requires_explicit_api_key_evidence() {
    let dir = tempfile::tempdir().expect("create a Claude tier fixture");
    for (status, reason, signed_in) in [
        (
            r#"{"loggedIn":true,"authMethod":"api_key"}"#,
            Some(NoReading::ApiKey),
            false,
        ),
        (
            r#"{"loggedIn":true,"authMethod":"console"}"#,
            Some(NoReading::ApiKey),
            false,
        ),
        (r#"{"loggedIn":true}"#, None, false),
        (r#"{"loggedIn":true,"authMethod":"unknown"}"#, None, false),
        (r#"{"loggedIn":true,"authMethod":"oauth_token"}"#, None, true),
        (
            r#"{"loggedIn":false,"authMethod":"none"}"#,
            Some(NoReading::SignedOut),
            false,
        ),
    ] {
        let plan = harness(SessionAgent::Claude)
            .read_plan(
                PlanProbe {
                    program: env!("CARGO_BIN_EXE_fake-claude").into(),
                    env: HashMap::from([("FAKE_CLAUDE_AUTH_STATUS".into(), status.into())]),
                    account: None,
                    dir: Some(dir.path().to_owned()),
                    cwd: Some(dir.path().to_owned()),
                },
                PlanDepth::TierOnly,
            )
            .expect("Claude tier reader")
            .await;
        assert_eq!(plan.no_reading, reason, "{status}");
        assert_eq!(plan.signed_in, signed_in, "{status}");
        assert!(plan.limits.is_empty() && plan.error.is_none(), "{status}");
    }
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_distinguishes_failed_reads_required_auth_and_unsupported_builds() {
    let dir = tempfile::tempdir().expect("create a Grok fixture");
    let home = dir.path().to_string_lossy().into_owned();
    let probe = |program| PlanProbe {
        program,
        env: HashMap::from([
            ("GROK_HOME".into(), home.clone()),
            ("FAKE_GROK_DIR".into(), home.clone()),
        ]),
        account: None,
        dir: None,
        cwd: Some(dir.path().to_owned()),
    };
    let read = |program| {
        harness(SessionAgent::Grok)
            .read_plan(probe(program), PlanDepth::Limits)
            .expect("Grok billing reader")
    };
    let advance = || async {
        tokio::time::pause();
        tokio::time::advance(std::time::Duration::from_secs(300)).await;
        tokio::time::resume();
    };
    let preflight = read(dir.path().join("not-installed")).await;
    assert_eq!(preflight.no_reading, Some(NoReading::Failed));
    assert!(!preflight.signed_in && preflight.limits.is_empty() && preflight.error.is_none());
    advance().await;

    let fake = std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake-agy"));
    let init_exit = dir.path().join("billing-init-eof");
    std::fs::write(&init_exit, "").expect("make the fake Grok close before it initializes");
    let eof = read(fake.clone()).await;
    assert_eq!(eof.no_reading, Some(NoReading::Failed));
    assert!(!eof.signed_in && eof.limits.is_empty() && eof.error.is_none());
    std::fs::remove_file(init_exit).expect("clear the fake's initialize setting");
    advance().await;

    let initial = read(fake.clone()).await;
    assert!(initial.signed_in && !initial.limits.is_empty());
    assert_eq!(plan_tier::known(SessionAgent::Grok, Some(dir.path())), Some("free"));
    advance().await;

    std::fs::write(dir.path().join("billing-mode"), "server-error").expect("set a bare -32000 reply");
    let failed = read(fake.clone()).await;
    assert_eq!(failed.no_reading, Some(NoReading::Failed));
    assert_eq!(plan_tier::known(SessionAgent::Grok, Some(dir.path())), Some("free"));
    advance().await;

    for (mode, reason, tier) in [
        ("failed", NoReading::Failed, Some("free")),
        ("malformed", NoReading::Failed, Some("free")),
        ("server-error", NoReading::Failed, Some("free")),
        ("auth", NoReading::SignedOut, None),
        ("failed", NoReading::Failed, None),
        ("missing", NoReading::Unsupported, Some("supergrok")),
    ] {
        if mode == "missing" {
            plan_tier::remember(SessionAgent::Grok, Some(dir.path()), Some("SuperGrok"));
        }
        std::fs::write(dir.path().join("billing-mode"), mode).expect("set the fake Grok reply");
        let plan = read(fake.clone()).await;
        assert_eq!(plan.no_reading, Some(reason), "{mode}");
        assert!(!plan.signed_in && plan.limits.is_empty() && plan.error.is_none());
        assert_eq!(plan_tier::known(SessionAgent::Grok, Some(dir.path())), tier, "{mode}");
        advance().await;
    }
    #[cfg(not(windows))]
    assert_eq!(
        read(fake).await.no_reading,
        None,
        "a known unsupported build skips billing"
    );
    plan_tier::forget(SessionAgent::Grok, Some(dir.path()));
}

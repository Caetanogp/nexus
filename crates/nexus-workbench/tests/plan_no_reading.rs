use std::collections::HashMap;

use nexus_workbench::event::SessionAgent;
use nexus_workbench::harness::{PlanDepth, PlanProbe, harness};
use nexus_workbench::plans::{NoReading, claude};

#[tokio::test]
async fn claude_process_failure_returns_a_failed_reason() {
    let dir = tempfile::tempdir().expect("create a Claude fixture");
    let home = dir.path().to_string_lossy().into_owned();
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

    for (mode, reason) in [
        ("failed", NoReading::Failed),
        ("malformed", NoReading::Failed),
        ("server-error", NoReading::Failed),
        ("auth", NoReading::SignedOut),
        ("failed", NoReading::Failed),
        ("missing", NoReading::Unsupported),
    ] {
        std::fs::write(dir.path().join("billing-mode"), mode).expect("set the fake Grok reply");
        let plan = read(fake.clone()).await;
        assert_eq!(plan.no_reading, Some(reason), "{mode}");
        assert!(!plan.signed_in && plan.limits.is_empty() && plan.error.is_none());
        advance().await;
    }
    #[cfg(not(windows))]
    assert_eq!(
        read(fake).await.no_reading,
        None,
        "a known unsupported build skips billing"
    );
}

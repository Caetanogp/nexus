use serde_json::json;

use super::*;

fn assert_reason(plan: &PlanUsage, reason: Option<NoReading>, has_error: bool) {
    assert_eq!(plan.no_reading, reason, "{plan:?}");
    assert_eq!(plan.error.is_some(), has_error, "{plan:?}");
    if reason.is_some() {
        assert!(plan.limits.is_empty(), "{plan:?}");
        assert!(!plan.google_cloud && !plan.unavailable, "{plan:?}");
    }
}

#[test]
fn claude_distinguishes_an_unsupported_request_from_a_failed_read() {
    let account = json!({"account": {"subscriptionType": "Claude Max"}});
    let no_plan = json!({"account": {"tokenSource": "none"}});
    let api_key = json!({"account": {"authMethod": "api_key"}});
    let console = json!({"account": {"authMethod": "console"}});
    let oauth_no_plan = json!({"account": {"authMethod": "oauth_token"}});
    let unknown_method = json!({"account": {"authMethod": "unknown"}});
    let empty = json!({});
    let failed_init = json!({"error": "could not initialize"});
    let failed_usage = json!({"error": "request failed"});
    let older = json!({"error": "Unknown control request subtype: get_usage"});
    let mid_turn = json!({"rate_limits_available": false});
    let success = json!({
        "rate_limits_available": true,
        "rate_limits": {"five_hour": {"utilization": 15}}
    });
    for (init, usage, reason, has_error) in [
        (&no_plan, None, Some(NoReading::SignedOut), false),
        (&api_key, None, Some(NoReading::ApiKey), false),
        (&console, None, Some(NoReading::ApiKey), false),
        (&oauth_no_plan, None, None, false),
        (&unknown_method, None, None, false),
        (&empty, None, None, false),
        (&failed_init, None, Some(NoReading::Failed), false),
        (&account, None, Some(NoReading::Failed), true),
        (&account, Some(&failed_usage), Some(NoReading::Failed), true),
        (&account, Some(&older), Some(NoReading::Unsupported), true),
        (&account, Some(&mid_turn), None, false),
        (&account, Some(&success), None, false),
    ] {
        assert_reason(&read_claude(None, init, usage), reason, has_error);
    }
}

#[test]
fn codex_distinguishes_the_account_type_and_rpc_failure() {
    let plan = json!({"account": {"type": "chatgpt", "planType": "plus"}});
    let api_key = json!({"account": {"type": "apiKey"}});
    let signed_out = json!({"account": null, "requiresOpenaiAuth": true});
    let optional_auth = json!({"account": null, "requiresOpenaiAuth": false});
    let unknown_type = json!({"account": {"type": "future"}});
    let empty = json!({});
    let auth_required = json!({"error": "codex account authentication required to read rate limits"});
    let (_, unsupported) = codex_answer(&json!({"id": 3, "error": {"code": -32601, "message": "Method not found"}}))
        .expect("Codex's reply for a missing request");
    let failed = json!({"error": "request failed"});
    let success = json!({"rateLimits": {"primary": {"usedPercent": 7, "windowDurationMins": 300}}});
    for (account, limits, reason, has_error) in [
        (&api_key, Some(&auth_required), Some(NoReading::ApiKey), false),
        (&signed_out, Some(&auth_required), Some(NoReading::SignedOut), false),
        (&optional_auth, Some(&auth_required), None, false),
        (&unknown_type, None, None, false),
        (&empty, None, None, false),
        (&failed, None, Some(NoReading::Failed), false),
        (&plan, None, Some(NoReading::Failed), true),
        (&plan, Some(&unsupported), Some(NoReading::Unsupported), true),
        (&plan, Some(&failed), Some(NoReading::Failed), true),
        (&plan, Some(&success), None, false),
    ] {
        assert_reason(&read_codex(None, account, limits), reason, has_error);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_distinguishes_api_keys_and_failed_quota_reads() {
    const PERSONAL: &str = include_str!("../../../nexus-client/tests/fixtures/agy-1.5.8-usage.json");
    const CLOUD: &str = include_str!("../../../nexus-client/tests/fixtures/agy-1.5.11-usage-google-cloud.json");
    for (settings, answer, reason, has_error) in [
        (r#"{"modelProvider":"gemini"}"#, PERSONAL, Some(NoReading::ApiKey), true),
        ("{}", "{}", Some(NoReading::Failed), true),
        ("{}", PERSONAL, None, false),
        ("{}", CLOUD, None, false),
    ] {
        let (home, agy, env) = super::tests::agy_home(settings, answer);
        let reading = antigravity(agy, env).await;
        std::fs::remove_dir_all(home).expect("remove the quota fixture");
        assert_reason(&reading, reason, has_error);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_recognizes_the_sign_in_prompt() {
    const OUT: &str = include_str!("../../../nexus-client/tests/fixtures/agy-1.5.8-usage-signed-out.stdout");
    const ERR: &str = include_str!("../../../nexus-client/tests/fixtures/agy-1.5.8-usage-signed-out.stderr");
    let (home, agy, env) = super::tests::agy_home("{}", OUT);
    let prompt = home.join("prompt.txt");
    std::fs::write(&prompt, ERR).expect("write the agy sign-in prompt fixture");
    crate::process::write_fake_script(
        &agy,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 1.5.8; exit 0; fi\n\
             /bin/cat '{}' >&2\n/bin/sleep 30\n",
            prompt.display()
        ),
    );
    let reading = antigravity(agy, env).await;
    std::fs::remove_dir_all(home).expect("remove the quota fixture");
    assert_reason(&reading, Some(NoReading::SignedOut), false);
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_distinguishes_an_old_build_from_a_failed_preflight() {
    for (version, blocked_cache, reason) in [
        ("echo 1.1.10", false, NoReading::Unsupported),
        ("exit 1", false, NoReading::Failed),
        ("echo 'unknown version'", false, NoReading::Failed),
        ("echo 1.5.8", true, NoReading::Failed),
    ] {
        let (home, agy, mut env) = super::tests::agy_home("{}", "");
        if blocked_cache {
            let file = home.join("block-cache");
            std::fs::write(&file, "").expect("block creation of the browser shim directory");
            env.insert("XDG_CACHE_HOME".into(), file.to_string_lossy().into_owned());
        }
        crate::process::write_fake_script(&agy, &format!("#!/bin/sh\n{version}\n"));
        let reading = antigravity(agy, env).await;
        std::fs::remove_dir_all(home).expect("remove the quota fixture");
        assert_reason(&reading, Some(reason), true);
        assert_eq!(
            reading.error.as_deref(),
            Some(
                "Nexus could not run agy's quota check. It needs agy 1.1.11 or later, and a home folder it can write to."
            )
        );
    }
}

#[cfg(windows)]
#[tokio::test]
async fn antigravity_quota_is_unsupported_on_windows() {
    let home = tempfile::tempdir().expect("create a quota fixture");
    let env = HashMap::from([("USERPROFILE".into(), home.path().to_string_lossy().into_owned())]);
    let reading = antigravity(home.path().join("not-installed.exe"), env).await;
    assert_reason(&reading, Some(NoReading::Unsupported), false);
}

#[test]
fn no_reading_is_an_optional_field_on_the_wire() {
    let empty = PlanUsage::signed_out(SessionAgent::Claude, None);
    let legacy = serde_json::to_value(&empty).expect("serialize a plan without a reason");
    assert!(legacy.get("noReading").is_none());
    assert_eq!(
        serde_json::from_value::<PlanUsage>(legacy.clone()).expect("read a legacy plan"),
        empty
    );

    for (reason, wire) in [
        (NoReading::SignedOut, "signedOut"),
        (NoReading::ApiKey, "apiKey"),
        (NoReading::Unsupported, "unsupported"),
        (NoReading::Failed, "failed"),
    ] {
        let plan = PlanUsage {
            no_reading: Some(reason),
            ..empty.clone()
        };
        let mut encoded = serde_json::to_value(&plan).expect("serialize the plan reason");
        assert_eq!(
            serde_json::from_value::<PlanUsage>(encoded.clone()).expect("read a plan with a reason"),
            plan
        );
        assert_eq!(
            encoded.as_object_mut().expect("a plan object").remove("noReading"),
            Some(json!(wire))
        );
        assert_eq!(encoded, legacy);
    }
}

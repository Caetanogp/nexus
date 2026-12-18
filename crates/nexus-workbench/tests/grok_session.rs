//! The Grok 1.0.92 ACP handshake, exercised through the same Workbench used by Desktop.
use crate::support;

#[path = "grok_session/app_tools.rs"]
mod app_tools;

use nexus_workbench::event::{Decision, Effort, PermissionMode, SessionAgent, TurnStatus, Via, WbEvent};
use nexus_workbench::{NewThread, StartChild, ThreadPatch};
use support::*;

fn grok(s: &Setup, mode: PermissionMode, text: &str) -> NewThread {
    NewThread {
        agent: SessionAgent::Grok,
        via: Via::Subscription,
        provider: None,
        permission_mode: mode,
        orchestration: false,
        ..new_root(&s.project, text)
    }
}

fn prompts(s: &Setup) -> Vec<String> {
    let log = match std::fs::read_to_string(s.host.memory.join("prompts")) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{error}"),
    };
    log.lines()
        .map(|line| {
            let blocks: Vec<serde_json::Value> = serde_json::from_str(line).expect("recorded ACP prompt blocks");
            blocks
                .last()
                .and_then(|block| block["text"].as_str())
                .and_then(|text| text.lines().next())
                .expect("the recorded ACP prompt ends with the user message")
                .to_owned()
        })
        .collect()
}

fn assert_grok_open_rules(meta: &serde_json::Value) {
    let rules = meta["rules"].as_str().expect("the rules sent to a new Grok session");
    assert!(rules.contains("nexus__createPage") && rules.contains("nexus_browser__browser_open"));
}

#[tokio::test]
async fn grok_auto_starts_and_picks_up_mode_changes_after_stop() {
    let s = setup("grok-auto", Default::default());
    let opened = s
        .workbench
        .create_thread(grok(&s, PermissionMode::Auto, "run ls"))
        .await
        .expect("create the Auto thread");
    let id = &opened.id;
    let ask = approval(&s.workbench, id).await;
    s.workbench
        .approve(id, &ask, Decision::Allow, None, None, None)
        .expect("answer a permission request in Auto");
    let events = answered(&s.workbench, id, "run ls").await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
    for (mode, prompt) in [(PermissionMode::Default, "second"), (PermissionMode::Auto, "third")] {
        s.workbench.stop(id).expect("stop Grok");
        until_stopped(&s.workbench, id).await;
        s.workbench
            .update(
                id,
                ThreadPatch {
                    permission_mode: Some(mode),
                    ..Default::default()
                },
            )
            .expect("pick a mode for the stopped session");
        assert_eq!(thread(&s.workbench, id).permission_mode, mode);
        s.workbench.send(id, prompt).await.expect("restart Grok");
        let events = answered(&s.workbench, id, prompt).await;
        assert_eq!(turn_ends(&events).last(), Some(&TurnStatus::Completed));
    }
    assert_eq!(prompts(&s), ["run ls", "second", "third"]);
    let meta = std::fs::read_to_string(s.host.memory.join("session-meta")).expect("read the recorded metadata");
    let meta: Vec<serde_json::Value> = meta
        .lines()
        .map(|line| serde_json::from_str(line).expect("parse the recorded metadata"))
        .collect();
    assert_grok_open_rules(&meta[0]);
    assert_eq!(meta[0]["autoMode"], true);
    assert_eq!(
        &meta[1..],
        [
            serde_json::json!({"yoloMode": false, "autoMode": false}),
            serde_json::json!({"yoloMode": false, "autoMode": true})
        ]
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn grok_auto_child_restarts_without_halting_when_its_parent_lowers_the_ceiling() {
    let s = setup(
        "grok-auto-child",
        nexus_workbench::Limits {
            max_depth: Some(2),
            ..bounded()
        },
    );
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::Auto,
            ..new_root(&s.project, "Plan the release")
        },
    )
    .await;
    let worker = finished_child(
        &s,
        &lead.id,
        StartChild {
            permission_mode: Some(PermissionMode::Auto),
            ..child(SessionAgent::Grok, "Build it")
        },
    )
    .await;
    assert_eq!(worker.permission_mode, PermissionMode::Auto);
    assert!(s.workbench.is_live(&worker.id));
    let reviewer = finished_child(&s, &worker.id, child(SessionAgent::Claude, "Review the build")).await;
    assert_eq!(reviewer.permission_mode, PermissionMode::Auto);
    s.workbench
        .update(
            &lead.id,
            ThreadPatch {
                permission_mode: Some(PermissionMode::Default),
                ..Default::default()
            },
        )
        .expect("lower the parent's mode");
    until_stopped(&s.workbench, &worker.id).await;
    assert_eq!(
        thread(&s.workbench, &worker.id).permission_mode,
        PermissionMode::Default
    );
    until("the grandchild switches to Ask first", || {
        thread(&s.workbench, &reviewer.id).permission_mode == PermissionMode::Default
    })
    .await;
    assert!(s.workbench.is_live(&reviewer.id));
    s.workbench
        .message_child(&lead.id, &worker.id, "Continue in Ask first")
        .await
        .expect("the parent can resume Grok");
    let events = answered(&s.workbench, &worker.id, "Continue in Ask first").await;
    assert_eq!(turn_ends(&events).last(), Some(&TurnStatus::Completed));
    assert!(events.iter().any(|row| matches!(
        &row.event,
        WbEvent::Notice { text, .. }
            if text == "A session above this one lowered its permissions, so Grok stopped. \
                        It runs in Ask first when it resumes."
    )));
    s.workbench
        .message_child(&worker.id, &reviewer.id, "Check the result")
        .await
        .expect("Grok can message its grandchild's live process");
    answered(&s.workbench, &reviewer.id, "Check the result").await;
    assert_eq!(launches_of(&s, &reviewer.id).len(), 1);
    let meta = std::fs::read_to_string(s.host.memory.join("session-meta")).expect("read the recorded metadata");
    let meta: Vec<serde_json::Value> = meta
        .lines()
        .map(|line| serde_json::from_str(line).expect("parse the recorded metadata"))
        .collect();
    assert_grok_open_rules(&meta[0]);
    assert_eq!(meta[0]["autoMode"], true);
    assert_eq!(&meta[1..], [serde_json::json!({"yoloMode": false, "autoMode": false})]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn grok_forwards_approvals_cancels_and_loads_local_history() {
    let s = setup("grok-session", Default::default());
    s.host
        .extra
        .lock()
        .expect("fake process environment")
        .insert("FAKE_GROK_CACHED_LOGIN".into(), "1".into());
    s.host
        .extra
        .lock()
        .expect("fake process environment")
        .insert("XAI_API_KEY".into(), "fake".into());
    std::fs::write(
        s.host.memory.join("config.toml"),
        "[mcp_servers.example.env]\napi_key='fixture'\nmodel='helper'",
    )
    .expect("write the test Grok configuration");
    let thread = s
        .workbench
        .create_thread(grok(&s, PermissionMode::Default, "run ls"))
        .await
        .expect("create the Grok thread");
    let id = &thread.id;
    let ask = approval(&s.workbench, id).await;
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("modes"))
            .expect("read the fake Grok modes log")
            .trim(),
        "ask"
    );
    s.workbench
        .approve(id, &ask, Decision::Allow, None, None, None)
        .expect("answer the permission request");
    wait_for(&s.workbench, id, |events| turn_ends(events).len() == 1).await;
    assert_eq!(prompts(&s), ["run ls"]);
    assert!(
        std::fs::read_to_string(s.host.memory.join("decisions"))
            .expect("read the fake Grok decisions log")
            .contains("allow-once")
    );
    s.workbench.shutdown().await;
    let reopened = reopen(&s, Default::default());
    reopened.send(id, "run again").await.expect("resume the Grok thread");
    wait_for(&reopened, id, |events| {
        events
            .iter()
            .filter(|event| matches!(event.event, WbEvent::Approval { .. }))
            .count()
            == 2
    })
    .await;
    assert_eq!(prompts(&s), ["run ls", "run again"]);
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("loads"))
            .expect("read the fake Grok loads log")
            .trim(),
        "fake-agy-session"
    );
    reopened.interrupt(id).expect("cancel the resumed turn");
    let events = wait_for(&reopened, id, |events| turn_ends(events).len() == 2).await;
    assert_eq!(turn_ends(&events).last(), Some(&TurnStatus::Interrupted));
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("cancels"))
            .expect("read the fake Grok cancels log")
            .trim(),
        "session/cancel"
    );
    reopened.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn grok_rejects_the_offered_permission_and_interrupts_the_turn() {
    let s = setup("grok-reject", Default::default());
    let thread = s
        .workbench
        .create_thread(grok(&s, PermissionMode::Plan, "run ls"))
        .await
        .expect("create the Grok thread");
    let ask = approval(&s.workbench, &thread.id).await;
    s.workbench
        .approve(&thread.id, &ask, Decision::Deny, None, None, None)
        .expect("answer the permission request");
    let events = wait_for(&s.workbench, &thread.id, |events| !turn_ends(events).is_empty()).await;
    assert_eq!(turn_ends(&events), [TurnStatus::Interrupted]);
    let decision: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(s.host.memory.join("decisions")).expect("read the fake Grok decisions log"),
    )
    .expect("parse the recorded permission response");
    assert_eq!(
        decision,
        serde_json::json!({"jsonrpc":"2.0","id":0,"result":{"outcome":{"outcome":"selected","optionId":"reject-once"}}})
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn grok_refuses_competing_auth_signed_out_and_rejected_plan_before_prompt() {
    for (setting, expected) in [
        ("GROK_OIDC_ISSUER", "personal Grok sign-in"),
        ("GROK_AUTH_PATH", "personal Grok sign-in"),
        ("oidc-config", "credential"),
        ("FAKE_GROK_KEY", "subscription-only"),
        ("FAKE_AGY_SIGNED_OUT", "grok login"),
        ("FAKE_GROK_REFUSE_PLAN", "Plan refused"),
    ] {
        let s = setup(setting, Default::default());
        if setting == "oidc-config" {
            std::fs::write(
                s.host.memory.join("config.toml"),
                "[auth.oidc]\nissuer='fixture'\nclient_id='test'",
            )
            .expect("write the test Grok configuration");
        } else {
            s.host
                .extra
                .lock()
                .expect("fake process environment")
                .insert(setting.into(), "1".into());
        }
        let thread = s
            .workbench
            .create_thread(grok(&s, PermissionMode::Plan, "pending"))
            .await
            .expect("create the Grok thread");
        wait_for(&s.workbench, &thread.id, |events| {
            events
                .iter()
                .any(|row| matches!(&row.event, WbEvent::Error { text, .. } if text.contains(expected)))
        })
        .await;
        assert!(prompts(&s).is_empty());
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

#[tokio::test]
async fn grok_takes_a_picked_model_and_can_return_to_default_with_or_without_options() {
    for no_options in [false, true] {
        let s = setup("grok-default-model", Default::default());
        if no_options {
            s.host
                .extra
                .lock()
                .expect("fake process environment")
                .insert("FAKE_GROK_NO_MODEL_OPTIONS".into(), "1".into());
        }
        let mut request = grok(&s, PermissionMode::Default, "hello");
        request.model = Some("grok-alt".into());
        let opened = s
            .workbench
            .create_thread(request)
            .await
            .expect("create the Grok thread");
        let id = &opened.id;
        let events = wait_for(&s.workbench, id, |events| !turn_ends(events).is_empty()).await;
        assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
        assert!(!events.iter().any(|row| matches!(
            &row.event,
            WbEvent::Notice { text, .. } if text.contains("did not take this session's model")
        )));
        let models = s.host.memory.join("models");
        assert_eq!(
            std::fs::read_to_string(&models).expect("recorded model").trim(),
            "grok-alt"
        );

        s.workbench
            .update(
                id,
                ThreadPatch {
                    model: Some(None),
                    ..Default::default()
                },
            )
            .expect("pick Default");
        wait_for(&s.workbench, id, |_| thread(&s.workbench, id).model.is_none()).await;
        let picks = std::fs::read_to_string(models).expect("recorded model picks");
        assert_eq!(picks.lines().collect::<Vec<_>>(), ["grok-alt", "grok-build"]);
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

#[tokio::test]
async fn grok_shows_a_notice_when_it_rejects_the_picked_model() {
    let s = setup("grok-model-refused", Default::default());
    let mut request = grok(&s, PermissionMode::Default, "hello");
    request.model = Some("grok-unavailable".into());
    let thread = s
        .workbench
        .create_thread(request)
        .await
        .expect("create the Grok thread");
    let events = wait_for(&s.workbench, &thread.id, |events| !turn_ends(events).is_empty()).await;
    assert!(events.iter().any(|row| matches!(
        &row.event,
        WbEvent::Notice { text, .. }
            if text == "Grok did not take this session's model: Model refused by stand-in"
    )));
    assert_eq!(prompts(&s), ["hello"]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn grok_records_the_reasoning_effort_it_opens_with() {
    let s = setup("grok-effort", Default::default());
    let mut request = grok(&s, PermissionMode::Default, "hello");
    request.effort = Some(Effort::Medium);
    let opened = s
        .workbench
        .create_thread(request)
        .await
        .expect("create the Grok thread");
    let events = wait_for(&s.workbench, &opened.id, |events| !turn_ends(events).is_empty()).await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed]);
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("efforts"))
            .expect("recorded efforts")
            .trim(),
        "medium"
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

fn billing_fixture(s: &Setup) -> nexus_workbench::harness::PlanProbe {
    let profile = s.host.memory.join("grok-profile");
    std::fs::create_dir_all(profile.join("logs")).expect("create the fixture log directory");
    let mut env = s.host.extra.lock().expect("lock the fixture environment");
    env.insert("GROK_HOME".into(), profile.to_string_lossy().into_owned());
    let mut env = env.clone();
    env.insert("FAKE_GROK_DIR".into(), s.host.memory.to_string_lossy().into_owned());
    nexus_workbench::harness::PlanProbe {
        program: env!("CARGO_BIN_EXE_fake-agy").into(),
        env,
        account: None,
        dir: None,
        cwd: Some(s.root.clone()),
    }
}

fn billing_log(probe: &nexus_workbench::harness::PlanProbe, saved_login: bool, recent: bool, tier: &str) {
    let path = std::path::Path::new(&probe.env["GROK_HOME"]);
    if saved_login {
        std::fs::write(
            path.join("auth.json"),
            r#"{"fixture":{"auth_mode":"oidc","refresh_token":"offline-fixture"}}"#,
        )
        .expect("write the fixture login");
    }
    let mut file = std::fs::File::create(path.join("logs/unified.jsonl")).expect("create the fixture billing log");
    use std::io::Write;
    writeln!(file, r#"{{"msg":"billing: fetched credits config","ts":"2026-12-01T15:43:21.818Z","ctx":{{"config":{{"creditUsagePercent":3.0,"currentPeriod":{{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2099-12-03T20:05:30.101+00:00"}}}},"subscriptionTier":"{tier}"}}}}"#).expect("write the fixture billing record");
    if !recent {
        file.set_times(
            std::fs::FileTimes::new().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120)),
        )
        .expect("set the fixture log modification time");
    }
}

async fn read_billing(probe: &nexus_workbench::harness::PlanProbe) -> nexus_workbench::plans::PlanUsage {
    use nexus_workbench::harness::{PlanDepth, PlanProbe, harness};
    harness(SessionAgent::Grok)
        .read_plan(
            PlanProbe {
                program: probe.program.clone(),
                env: probe.env.clone(),
                account: None,
                dir: None,
                cwd: probe.cwd.clone(),
            },
            PlanDepth::Limits,
        )
        .expect("Grok billing reader")
        .await
}

fn billing_requests(s: &Setup) -> usize {
    std::fs::read_to_string(s.host.memory.join("billing"))
        .unwrap_or_default()
        .lines()
        .count()
}

async fn advance_billing_time(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

#[tokio::test]
async fn prepared_grok_usage_reads_the_cached_log_when_live_probes_are_off() {
    use futures::StreamExt;
    use nexus_workbench::plans::PlanSource;

    let s = setup("grok-cached-usage", Default::default());
    let probe = billing_fixture(&s);
    billing_log(&probe, true, false, "Free");
    let reads = nexus_workbench::usage::prepare(
        [SessionAgent::Grok],
        |_| Some(probe.program.clone()),
        |_, _| {},
        |_| probe.env.clone(),
        None,
        false,
    );

    let (_, mut results) = reads.into_parts();
    let (index, plan) = results.next().await.expect("cached Grok result");
    assert_eq!((index, plan.agent), (0, SessionAgent::Grok));
    let fetched_at = plan.fetched_at.expect("timestamp from the billing log");
    assert_eq!(plan.source, PlanSource::Cached { checked_at: fetched_at });
    assert_eq!(plan.limits[0].used_percent, 3.);
    let profile = std::path::Path::new(&probe.env["GROK_HOME"]);
    assert_eq!(
        nexus_workbench::plan_tier::known(SessionAgent::Grok, Some(profile)),
        Some("free")
    );
    assert!(!s.host.memory.join("args").exists(), "the fake agent did not run");
}

#[tokio::test]
async fn usage_report_preserves_the_remembered_grok_tier() {
    use nexus_workbench::harness::{PlanDepth, PlanProbe, harness};
    use nexus_workbench::plan_tier;

    let s = setup("grok-read-only-usage", Default::default());
    let probe = billing_fixture(&s);
    let profile = std::path::Path::new(&probe.env["GROK_HOME"]);
    let report = || {
        harness(SessionAgent::Grok)
            .read_plan(
                PlanProbe {
                    program: probe.program.clone(),
                    env: probe.env.clone(),
                    account: None,
                    dir: None,
                    cwd: probe.cwd.clone(),
                },
                PlanDepth::Report,
            )
            .expect("Grok report reader")
    };
    plan_tier::remember(SessionAgent::Grok, Some(profile), Some("SuperGrok"));

    billing_log(&probe, true, true, "Free");
    let log = report().await;
    assert!(!log.source.is_live());
    assert_eq!(log.limits[0].used_percent, 3.);
    assert_eq!(plan_tier::known(SessionAgent::Grok, Some(profile)), Some("supergrok"));

    billing_log(&probe, true, false, "Free");
    let live = report().await;
    assert!(live.source.is_live());
    assert_eq!(live.limits[0].used_percent, 9.);
    assert_eq!(plan_tier::known(SessionAgent::Grok, Some(profile)), Some("supergrok"));
    plan_tier::forget(SessionAgent::Grok, Some(profile));
}

#[tokio::test]
async fn billing_is_live_and_independent_of_turns_and_falls_back_when_unavailable() {
    use std::sync::atomic::Ordering;

    let s = setup("grok-billing", Default::default());
    let probe = billing_fixture(&s);
    s.host.grok_billing.store(true, Ordering::SeqCst);
    trigger_with(&s, "billing-mode", "expired");
    let thread = s
        .workbench
        .create_thread(grok(&s, PermissionMode::Default, "hello"))
        .await
        .expect("create the Grok thread");
    answered(&s.workbench, &thread.id, "hello").await;
    until("Grok publishes a live billing report", || {
        !s.host
            .grok_reports
            .lock()
            .expect("lock the published billing reports")
            .is_empty()
    })
    .await;
    let expired = read_billing(&probe).await;
    assert_eq!(expired.limits[0].used_percent, 9.);
    assert!(expired.source.is_live());
    assert_eq!(expired.plan.as_deref(), Some("Free"));
    assert_eq!(expired.limits[0].resets_at, Some(1000));
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("args"))
            .expect("read the recorded Grok launches")
            .lines()
            .count(),
        1,
        "the plan probe reused the session, without a second process"
    );

    trigger_with(&s, "billing-mode", "success");
    advance_billing_time(61).await;
    until("the next poll refreshes the expired window", || {
        s.host
            .grok_reports
            .lock()
            .expect("lock the published billing reports")
            .last()
            .and_then(|report| report.snapshot.as_ref())
            .is_some_and(|plan| plan.limits[0].resets_at > Some(1000))
    })
    .await;
    trigger_with(&s, "billing-mode", "quiet");
    let reports = s
        .host
        .grok_reports
        .lock()
        .expect("lock the published billing reports")
        .len();
    advance_billing_time(61).await;
    until("the agent started its own turn", || {
        self::thread(&s.workbench, &thread.id).status == nexus_workbench::event::ThreadStatus::Running
    })
    .await;
    advance_billing_time(5).await;
    trigger(&s, "quiet-reply");
    until("billing answered during the quiet wait", || {
        s.host
            .grok_reports
            .lock()
            .expect("lock the published billing reports")
            .len()
            > reports
    })
    .await;
    advance_billing_time(26).await;
    wait_for(&s.workbench, &thread.id, |events| turn_ends(events).len() == 2).await;
    let live = read_billing(&probe).await;

    trigger_with(&s, "billing-mode", "failed");
    let prior = billing_requests(&s);
    s.workbench
        .send(&thread.id, "billing can fail")
        .await
        .expect("send a turn while billing fails");
    answered(&s.workbench, &thread.id, "billing can fail").await;
    assert_eq!(
        billing_requests(&s),
        prior,
        "a fresh reading suppresses post-turn billing"
    );
    advance_billing_time(61).await;
    until("a request after the shared window", || billing_requests(&s) > prior).await;
    assert_eq!(read_billing(&probe).await, live);

    trigger_with(&s, "billing-mode", "hang");
    let prior = billing_requests(&s);
    s.workbench
        .send(&thread.id, "start the hanging bill")
        .await
        .expect("send the turn before billing hangs");
    answered(&s.workbench, &thread.id, "start the hanging bill").await;
    advance_billing_time(10).await;
    until("the agent leaves a billing request unanswered", || {
        billing_requests(&s) > prior
    })
    .await;
    s.workbench
        .send(&thread.id, "another turn still finishes")
        .await
        .expect("send another turn while billing hangs");
    let turns = answered(&s.workbench, &thread.id, "another turn still finishes").await;
    assert_eq!(
        turns.iter().rev().find_map(|event| match event.event {
            WbEvent::TurnEnd { status, .. } => Some(status),
            _ => None,
        }),
        Some(TurnStatus::Completed)
    );
    assert_eq!(read_billing(&probe).await, live);

    // The hanging request times out. The next requested bill says that this build lacks the method.
    let second = s
        .workbench
        .create_thread(grok(&s, PermissionMode::Default, "second Grok"))
        .await
        .expect("create the second Grok thread");
    answered(&s.workbench, &second.id, "second Grok").await;
    billing_log(&probe, true, false, "Free");
    trigger_with(&s, "billing-mode", "missing");
    let before = billing_requests(&s);
    advance_billing_time(10).await;
    until("the log fallback is published", || {
        s.host
            .grok_reports
            .lock()
            .expect("lock the published billing reports")
            .iter()
            .any(|report| {
                report
                    .snapshot
                    .as_ref()
                    .is_some_and(|plan| !plan.source.is_live() && plan.limits[0].used_percent == 3.)
            })
    })
    .await;
    let count = billing_requests(&s);
    assert_eq!(count, before + 1, "only one session discovers the missing method");
    advance_billing_time(61).await;
    s.workbench
        .send(&second.id, "no more polling")
        .await
        .expect("send a turn to the second Grok thread");
    answered(&s.workbench, &second.id, "no more polling").await;
    s.workbench
        .send(&thread.id, "no more polling")
        .await
        .expect("send a turn to the first Grok thread");
    answered(&s.workbench, &thread.id, "no more polling").await;
    assert_eq!(billing_requests(&s), count);
    s.workbench.stop(&second.id).expect("stop the second Grok thread");
    until_stopped(&s.workbench, &second.id).await;
    s.workbench.stop(&thread.id).expect("stop the first Grok thread");
    until_stopped(&s.workbench, &thread.id).await;
    assert!(!read_billing(&probe).await.source.is_live());
    assert_eq!(
        std::fs::read_to_string(s.host.memory.join("args"))
            .expect("read the recorded Grok launches")
            .lines()
            .count(),
        2,
        "the missing method is remembered for that executable"
    );

    // A different path may support billing. Between probes it reuses the live reading.
    let other = setup("grok-background-billing", Default::default());
    let mut probe = billing_fixture(&other);
    let program = other.host.memory.join(if cfg!(windows) { "grok.exe" } else { "grok" });
    // The cache keys on the executable path. On Unix, link it so a concurrent fork cannot
    // inherit a writable descriptor and keep the executable busy when the probe starts.
    #[cfg(unix)]
    std::os::unix::fs::symlink(&probe.program, &program).expect("link the fake Grok at a new path");
    #[cfg(not(unix))]
    std::fs::copy(&probe.program, &program).expect("copy the fake Grok to a new path");
    probe.program = program;
    let live = read_billing(&probe).await;
    assert_eq!(
        live.limits.first().map(|limit| limit.used_percent),
        Some(9.),
        "expected live usage from the alternate executable: {live:?}"
    );
    assert!(live.source.is_live());
    assert!(!other.host.memory.join("prompts").exists());
    let profile = std::path::Path::new(&probe.env["GROK_HOME"]);
    assert_eq!(
        nexus_workbench::plan_tier::known(SessionAgent::Grok, Some(profile)),
        Some("free")
    );
    billing_log(&probe, true, false, "SuperGrok");
    trigger_with(&other, "billing-mode", "hang");
    assert_eq!(read_billing(&probe).await, live);
    assert_eq!(billing_requests(&other), 1);

    advance_billing_time(300).await;
    let pending = read_billing(&probe);
    tokio::pin!(pending);
    tokio::select! {
        _ = &mut pending => panic!("the probe answered without a billing reply"),
        () = until("the background probe requests billing", || billing_requests(&other) == 2) => {}
    }
    advance_billing_time(9).await;
    let fallback = tokio::time::timeout(std::time::Duration::from_secs(2), pending)
        .await
        .expect("the Grok probe has a ten-second deadline");
    assert_eq!(fallback, live, "a timeout keeps live usage over an older log");
    assert_eq!(
        nexus_workbench::plan_tier::known(SessionAgent::Grok, Some(profile)),
        Some("free")
    );

    trigger_with(&other, "billing-mode", "auth");
    advance_billing_time(300).await;
    assert!(
        !read_billing(&probe).await.signed_in,
        "the billing auth error wins over a saved login"
    );
    trigger(&other, "billing-auth-required");
    let count = billing_requests(&other);
    advance_billing_time(300).await;
    assert!(!read_billing(&probe).await.signed_in);
    assert_eq!(billing_requests(&other), count, "initialize requested sign-in");
    std::fs::remove_file(other.host.memory.join("billing-auth-required"))
        .expect("clear the fixture initialize auth requirement");

    billing_log(&probe, true, true, "Free");
    advance_billing_time(300).await;
    assert_eq!(read_billing(&probe).await.limits[0].used_percent, 3.);
    assert_eq!(
        billing_requests(&other),
        count,
        "a recently written log suppresses a spawn"
    );
    billing_log(&probe, true, false, "Free");
    trigger_with(&other, "billing-mode", "missing");
    advance_billing_time(300).await;
    assert_eq!(read_billing(&probe).await.limits[0].used_percent, 3.);
    assert_eq!(billing_requests(&other), count + 1);
    advance_billing_time(300).await;
    assert_eq!(read_billing(&probe).await.limits[0].used_percent, 3.);
    assert_eq!(
        billing_requests(&other),
        count + 1,
        "background remembers a missing method too"
    );
}

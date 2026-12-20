use std::sync::{Arc, atomic::Ordering};

use nexus_workbench::event::Via;
use nexus_workbench::plans::{Limit, PlanUsage};

use super::*;

fn usage_call(arguments: Option<Value>) -> Value {
    let mut call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"check_usage"}});
    if let Some(arguments) = arguments {
        call["params"]["arguments"] = arguments;
    }
    call
}

async fn check(at: &Endpoint, arguments: Option<Value>) -> Value {
    rpc(&post(at, &usage_call(arguments)).await)
}

fn content(response: &Value, is_error: bool) -> Value {
    assert_eq!(response["result"]["isError"], is_error, "{response}");
    serde_json::from_str(response["result"]["content"][0]["text"].as_str().expect("tool text")).expect("tool JSON")
}

#[tokio::test]
async fn check_usage_reports_the_callers_route_and_the_persons_agent_settings() {
    for (via, payer) in [(Via::Nexus, "nexus"), (Via::Subscription, "plan")] {
        let s = setup_with(via.as_str(), bounded(), false, |config| Config {
            subsession_agents: config.subsession_agents.with(SessionAgent::Codex, false),
            ..config
        });
        let now = chrono::Utc::now();
        let resets_at = Some((now + chrono::TimeDelta::hours(1)).timestamp_millis());
        let plan = PlanUsage {
            signed_in: true,
            email: Some("fixture-private@example.test".into()),
            plan: Some("plus".into()),
            fetched_at: Some(now.timestamp_millis()),
            limits: vec![Limit {
                label: "Session".into(),
                models: Vec::new(),
                used_percent: 25.0,
                resets_at,
            }],
            ..PlanUsage::signed_out(SessionAgent::Codex, Some("/fixture/private/account".into()))
        };
        let antigravity = PlanUsage {
            signed_in: true,
            fetched_at: plan.fetched_at,
            limits: vec![Limit {
                label: "Gemini".into(),
                models: vec!["gemini-4-neon".into()],
                used_percent: 10.0,
                resets_at,
            }],
            ..PlanUsage::signed_out(SessionAgent::Antigravity, None)
        };
        *s.host.plan_usage.lock().expect("fixture plan usage") = vec![plan, antigravity];
        record_launches(&s);
        let mut new = new_root(&s.project, "Read usage");
        new.via = via;
        let thread = root(&s, new).await;
        assert_eq!(thread.via, via);
        let at = endpoint(&launched(&s, |l| endpoint(l).is_some()).await).expect("crew endpoint");

        let reads = s.host.plan_reads.load(Ordering::SeqCst);
        for invalid in [
            json!(null),
            json!([]),
            json!({"refresh": true}),
            json!({"via": "nexus"}),
            json!({"agent": "bad-agent"}),
            json!({"agent": "acp"}),
            json!({"agent": 42}),
            json!({"agent": null}),
            json!({"model": []}),
            json!({"model": null}),
            json!({"model": "  "}),
        ] {
            let response = check(&at, Some(invalid)).await;
            assert_eq!(content(&response, true)["code"], "bad_input");
        }
        assert_eq!(s.host.plan_reads.load(Ordering::SeqCst), reads);

        let response = check(&at, Some(json!({"agent":"codex","model":"gpt-6"}))).await;
        let report = content(&response, false);
        assert!(report["checked_at"].is_string(), "{report}");
        assert_eq!(report["agents"].as_array().expect("agent rows").len(), 1);
        let row = &report["agents"][0];
        assert_eq!(row["agent"], "codex");
        assert_eq!(row["payer"], payer);
        assert_eq!(row["subsessions"], false);
        assert_eq!(row["limits"][0]["left_percent"], 75.0, "{report}");
        let wire = report.to_string();
        assert!(!wire.contains("fixture-private"));
        assert!(!wire.contains("/fixture/private"));
        assert!(row.get("email").is_none());

        let all = content(&check(&at, None).await, false);
        assert_eq!(
            all["agents"].as_array().expect("all agents").len(),
            SessionAgent::ALL.len()
        );
        let model_only = content(&check(&at, Some(json!({"model":"gpt-6"}))).await, false);
        assert_eq!(
            model_only["agents"].as_array().expect("all agents").len(),
            SessionAgent::ALL.len()
        );
        let row = model_only["agents"]
            .as_array()
            .expect("agent rows")
            .iter()
            .find(|row| row["agent"] == "antigravity")
            .expect("Antigravity row");
        assert_eq!(row["reason"], "model_unmatched");
        assert_eq!(row["limits"], json!([]));
        assert_eq!(s.host.plan_reads.load(Ordering::SeqCst), reads.max(1));
        s.workbench.shutdown().await;
    }
}

#[tokio::test]
async fn antigravity_check_usage_requires_the_crew_grant() {
    for sandboxed in [true, false] {
        let s = setup_with(
            if sandboxed {
                "usage-sandboxed"
            } else {
                "usage-unsandboxed"
            },
            Limits {
                max_depth: Some(2),
                ..bounded()
            },
            true,
            |config| Config {
                subsession_agents: nexus_workbench::SubsessionAgents::all(),
                ..config
            },
        );
        s.host.antigravity_sandbox.store(sandboxed, Ordering::SeqCst);
        {
            let mut env = s.host.extra.lock().expect("fixture environment");
            env.insert("FAKE_AGY_VERSION".into(), "1.5.24".into());
            env.insert("FAKE_AGY_RECORD_APP_ENDPOINT".into(), "1".into());
        }
        let parent = root(&s, new_root(&s.project, "Parent")).await;
        let child = s
            .workbench
            .start_child(&parent.id, child(SessionAgent::Antigravity, "Inspect tools"))
            .await
            .expect("start Antigravity");
        wait_for(&s.workbench, &child.id, |events| turn_ends(events).len() == 1).await;

        let endpoint = std::fs::read_to_string(s.host.memory.join("app-endpoint")).expect("fixture endpoint");
        let endpoint: Value = serde_json::from_str(&endpoint).expect("fixture endpoint JSON");
        let token = endpoint["headers"]
            .as_array()
            .expect("app headers")
            .iter()
            .find(|header| header["name"] == "Authorization")
            .and_then(|header| header["value"].as_str()?.strip_prefix("Bearer "))
            .expect("app token");
        let at = loopback_endpoint(endpoint["url"].as_str().expect("app URL"), token).expect("local MCP endpoint");
        let listed = rpc(&post(&at, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).await);
        let tools = listed["result"]["tools"].as_array().expect("tool list");
        let has_usage = tools.iter().any(|tool| tool["name"] == "check_usage");
        assert_eq!(has_usage, !sandboxed);
        let response = check(&at, None).await;
        if sandboxed {
            assert_eq!(content(&response, true)["code"], "sandboxed");
            assert_eq!(s.host.plan_reads.load(Ordering::SeqCst), 0);
        } else {
            assert!(content(&response, false)["agents"].is_array());
            assert_eq!(s.host.plan_reads.load(Ordering::SeqCst), 1);
        }
        s.workbench.shutdown().await;
    }
}

async fn pending_usage(lead: &Lead) -> (Arc<tokio::sync::Semaphore>, tokio::task::JoinHandle<Answer>) {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *lead.s.host.plan_read_gate.lock().expect("fixture plan gate") = Some(gate.clone());

    let at = lead.at.clone();
    let pending = nexus_task::spawn(async move { post(&at, &usage_call(None)).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while lead.s.host.plan_reads.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("usage read started");
    (gate, pending)
}

#[tokio::test]
async fn check_usage_discards_a_report_after_sign_in_changes() {
    let lead = lead("usage-sign-in-change").await;
    let (gate, pending) = pending_usage(&lead).await;

    *lead.s.host.choice_identity.lock().expect("identity") = Some("another-person".into());
    gate.add_permits(1);
    assert_eq!(pending.await.expect("tool response").status, 401);
    done(lead).await;
}

#[tokio::test]
async fn check_usage_discards_a_report_after_grant_revocation() {
    let lead = lead("usage-grant-revocation").await;
    let (gate, pending) = pending_usage(&lead).await;
    let identity = lead.s.host.choice_identity.lock().expect("identity").clone();

    lead.s.workbench.stop(&lead.id).expect("revoke the session grant");
    assert_eq!(post(&lead.at, &ping()).await.status, 401);
    assert_eq!(*lead.s.host.choice_identity.lock().expect("identity"), identity);
    gate.add_permits(1);
    assert_eq!(pending.await.expect("tool response").status, 401);
    done(lead).await;
}

#[tokio::test]
async fn check_usage_refuses_a_call_from_another_org_before_reading() {
    let lead = lead("usage-wrong-org").await;
    lead.s.workbench.set_scope("gw|other-org");

    let response = check(&lead.at, None).await;
    assert_eq!(content(&response, true)["code"], "org_mismatch");
    assert_eq!(lead.s.host.plan_reads.load(Ordering::SeqCst), 0);
    done(lead).await;
}

#[tokio::test]
async fn check_usage_discards_a_report_after_an_org_switch() {
    let lead = lead("usage-org-switch").await;
    let (gate, pending) = pending_usage(&lead).await;
    let identity = lead.s.host.choice_identity.lock().expect("identity").clone();

    lead.s.workbench.set_scope("gw|other-org");
    assert_eq!(*lead.s.host.choice_identity.lock().expect("identity"), identity);
    gate.add_permits(1);
    let response = rpc(&pending.await.expect("tool response"));
    assert_eq!(content(&response, true)["code"], "org_mismatch");
    done(lead).await;
}

#[tokio::test]
async fn check_usage_refuses_disabled_and_archived_sessions_before_reading() {
    for (name, patch) in [
        (
            "usage-crew-off",
            nexus_workbench::ThreadPatch {
                orchestration: Some(false),
                ..Default::default()
            },
        ),
        (
            "usage-archived",
            nexus_workbench::ThreadPatch {
                archived: Some(true),
                ..Default::default()
            },
        ),
    ] {
        let lead = lead(name).await;
        lead.s.workbench.update(&lead.id, patch).expect("update the caller");

        let answer = post(&lead.at, &usage_call(None)).await;
        // Archiving also stops the caller's agent (`rest`), and its endpoint with it: refused either way.
        if answer.status == 200 {
            assert_eq!(content(&rpc(&answer), true)["code"], "off");
        } else {
            assert_eq!((name, answer.status), ("usage-archived", 401), "{}", answer.body);
        }
        assert_eq!(lead.s.host.plan_reads.load(Ordering::SeqCst), 0);
        done(lead).await;
    }
}

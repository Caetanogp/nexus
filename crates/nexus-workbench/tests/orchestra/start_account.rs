use super::*;
use nexus_workbench::event::Via;
use nexus_workbench::plans::{Limit, NoReading, PlanUsage};
use nexus_workbench::project_defaults::{ProjectDefaults, RunsOn};
use nexus_workbench::session_choice::Preference;

const FIRST: &str = "a_101";
const SECOND: &str = "a_102";

fn account_call(agent: SessionAgent, key: &str, account: Option<&str>) -> Value {
    let mut call = start_call(key);
    let args = &mut call["params"]["arguments"];
    args["agent"] = json!(agent.as_str());
    if let Some(account) = account {
        args["account"] = json!(account);
    }
    call
}

async fn account_lead(name: &str, via: Via) -> Lead {
    let s = setup_with(name, bounded(), true, |config| Config {
        accounts: config
            .worktrees
            .as_ref()
            .and_then(|path| path.parent())
            .map(|path| path.join("accounts")),
        subsessions_first_start: Preference::New,
        ..config
    });
    record_launches(&s);
    s.workbench.checked_plans(&[]);
    let mut new = new_root(&s.project, "Lead");
    new.via = via;
    let id = root(&s, new).await.id;
    let at = endpoint(&launched(&s, |l| endpoint(l).is_some()).await).expect("crew endpoint");
    Lead { s, id, at }
}

fn fixture_account(lead: &Lead, agent: SessionAgent, id: &str) -> std::path::PathBuf {
    let path = lead.s.root.join("accounts").join(agent.as_str()).join(id);
    std::fs::create_dir_all(&path).expect("fixture account folder");
    let login_file = match agent {
        SessionAgent::Claude => ".credentials.json",
        SessionAgent::Codex => "auth.json",
        _ => panic!("unexpected fixture agent"),
    };
    std::fs::write(path.join(login_file), "{}").expect("fixture login file");
    path
}

fn plan(agent: SessionAgent, id: &str, used_percent: f64) -> PlanUsage {
    PlanUsage {
        signed_in: true,
        limits: vec![Limit {
            label: "Session".into(),
            models: vec![],
            used_percent,
            resets_at: None,
        }],
        ..PlanUsage::signed_out(agent, Some(id.into()))
    }
}

async fn usage_accounts(lead: &Lead, agent: SessionAgent) -> Vec<String> {
    let answer = rpc(&post(
        &lead.at,
        &json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "check_usage", "arguments": {"agent": agent.as_str()}}
        }),
    )
    .await);
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let data: Value =
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().expect("usage text")).expect("usage data");
    data["agents"]
        .as_array()
        .expect("usage rows")
        .iter()
        .map(|row| row["account"].as_str().expect("account identifier").to_owned())
        .collect()
}

async fn assert_launch(lead: &Lead, answer: &Value, agent: SessionAgent, account_dir: Option<&std::path::Path>) {
    let child = answer["session_id"].as_str().expect("child id");
    wait_for(&lead.s.workbench, child, |events| turn_ends(events).len() == 1).await;
    let launches = lead.s.host.launches.lock().expect("launches");
    let launch = launches
        .iter()
        .find(|launch| launch.thread_id == child)
        .expect("child launch");
    assert_eq!(launch.agent, agent);
    assert_eq!(launch.via, Via::Subscription);
    assert_eq!(launch.account_dir.as_deref(), account_dir);
}

async fn refusal(lead: &Lead, call: &Value, code: &str) {
    let answer = stream_result(&post(&lead.at, call).await);
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    let data: Value =
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().expect("error text")).expect("error data");
    assert_eq!(data["code"], code, "{data}");
    assert!(
        data["message"]
            .as_str()
            .is_some_and(|message| message.contains("account"))
    );
}

#[tokio::test]
async fn each_multi_account_harness_starts_on_the_selected_check_usage_account() {
    let lead = account_lead("selected-plan-accounts", Via::Subscription).await;
    let wb = &lead.s.workbench;
    wb.set_orchestration_limits(Limits::default());
    let agents = [SessionAgent::Claude, SessionAgent::Codex];
    let plans: Vec<_> = agents
        .into_iter()
        .flat_map(|agent| [plan(agent, FIRST, 99.0), plan(agent, SECOND, 10.0)])
        .collect();
    *lead.s.host.plan_usage.lock().expect("fixture plans") = plans.clone();
    wb.checked_plans(&plans);

    for agent in agents {
        let accounts = usage_accounts(&lead, agent).await;
        assert_eq!(accounts, [FIRST, SECOND]);
        for account in accounts {
            let dir = fixture_account(&lead, agent, &account);
            let call = account_call(
                agent,
                &format!("{agent}-{account}", agent = agent.as_str()),
                Some(&account),
            );
            let answer = result_data(&post(&lead.at, &call).await);
            assert_eq!(answer["account"], account);
            assert!(!answer.to_string().contains(dir.to_string_lossy().as_ref()));
            assert_launch(&lead, &answer, agent, Some(&dir)).await;
            let retry = result_data(&post(&lead.at, &call).await);
            assert_eq!(retry["session_id"], answer["session_id"]);
            assert_eq!(retry["account"], account);
        }
    }
    let mut call = account_call(SessionAgent::Claude, "claude-a_101", Some(SECOND));
    refusal(&lead, &call, "bad_input").await;

    call["params"]["arguments"]["key"] = json!("own");
    call["params"]["arguments"]["account"] = json!("own");
    let answer = result_data(&post(&lead.at, &call).await);
    assert_eq!(answer["account"], "own");
    assert_launch(&lead, &answer, SessionAgent::Claude, None).await;
    done(lead).await;
}

#[tokio::test]
async fn omitted_selector_uses_and_reports_the_configured_codex_account() {
    let lead = account_lead("default-plan-account", Via::Subscription).await;
    let dir = fixture_account(&lead, SessionAgent::Codex, SECOND);
    lead.s
        .workbench
        .use_account_of(SessionAgent::Codex, Some(SECOND.into()));
    let call = account_call(SessionAgent::Codex, "default", None);
    let answer = result_data(&post(&lead.at, &call).await);
    assert_eq!(answer["account"], SECOND);
    assert_launch(&lead, &answer, SessionAgent::Codex, Some(&dir)).await;
    done(lead).await;
}

#[tokio::test]
async fn unknown_and_unavailable_accounts_start_no_child() {
    let lead = account_lead("unavailable-plan-accounts", Via::Subscription).await;
    fixture_account(&lead, SessionAgent::Codex, FIRST);
    fixture_account(&lead, SessionAgent::Claude, SECOND);
    let signed_out = PlanUsage {
        no_reading: Some(NoReading::SignedOut),
        ..PlanUsage::signed_out(SessionAgent::Codex, Some(FIRST.into()))
    };
    *lead.s.host.plan_usage.lock().expect("fixture plans") = vec![signed_out];
    assert_eq!(usage_accounts(&lead, SessionAgent::Codex).await, [FIRST]);
    let missing_login = fixture_account(&lead, SessionAgent::Codex, "a_103");
    std::fs::remove_file(missing_login.join("auth.json")).expect("fixture has no login file");
    for account in [FIRST, SECOND, "a_103", "/fixture/private/path"] {
        let call = account_call(SessionAgent::Codex, "refuse", Some(account));
        refusal(&lead, &call, "account_unavailable").await;
    }
    assert!(
        lead.s
            .workbench
            .list_children(&lead.id)
            .expect("children")
            .sessions
            .is_empty()
    );
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 1);
    done(lead).await;
}

#[tokio::test]
async fn unsupported_harness_and_routes_start_no_child() {
    let lead = account_lead("unsupported-account-routes", Via::Nexus).await;
    fixture_account(&lead, SessionAgent::Codex, FIRST);

    let call = account_call(SessionAgent::Nexus, "unsupported", Some("own"));
    refusal(&lead, &call, "account_selection_unsupported").await;

    let call = account_call(SessionAgent::Codex, "gateway", Some(FIRST));
    refusal(&lead, &call, "account_route_unsupported").await;

    assert!(
        lead.s
            .workbench
            .list_children(&lead.id)
            .expect("children")
            .sessions
            .is_empty()
    );
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 1);
    done(lead).await;
}

#[tokio::test]
async fn cloud_placement_refuses_a_selection_even_when_cloud_is_unavailable() {
    let lead = account_lead("unsupported-cloud-account", Via::Subscription).await;
    let wb = &lead.s.workbench;
    fixture_account(&lead, SessionAgent::Codex, FIRST);
    let mut call = account_call(SessionAgent::Codex, "cloud", Some(FIRST));
    call["params"]["arguments"]["location"] = json!("cloud");
    refusal(&lead, &call, "account_route_unsupported").await;

    wb.set_project_defaults(
        &lead.s.project,
        ProjectDefaults {
            runs_on: Some(RunsOn::Cloud),
            ..Default::default()
        },
    )
    .expect("project runs in the cloud");
    call["params"]["arguments"]
        .as_object_mut()
        .expect("arguments")
        .remove("location");
    refusal(&lead, &call, "account_route_unsupported").await;

    assert!(wb.list_children(&lead.id).expect("children").sessions.is_empty());
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 1);
    done(lead).await;
}

#[tokio::test]
async fn a_selected_account_removed_before_consent_starts_no_child() {
    let lead = account_lead("account-removed-during-consent", Via::Subscription).await;
    let wb = &lead.s.workbench;
    fixture_account(&lead, SessionAgent::Codex, FIRST);
    fixture_account(&lead, SessionAgent::Codex, SECOND);
    wb.use_account_of(SessionAgent::Codex, Some(SECOND.into()));
    wb.set_session_start_preference(&lead.s.project, Preference::Ask)
        .expect("ask");
    let call = account_call(SessionAgent::Codex, "account-removed", Some(FIRST));
    let mut stream = open_call(&lead.at, &call).await;
    let card = pending_choice(&lead).await;
    wb.remove_account(SessionAgent::Codex, FIRST)
        .expect("remove fixture account");
    wb.answer_session_start(&lead.id, &card.id, Preference::New, false)
        .expect("start");
    let answer = stream_result(&read_answer(&mut stream).await);
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    let data: Value =
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().expect("error text")).expect("error data");
    assert_eq!(data["code"], "account_unavailable", "{data}");
    assert!(wb.list_children(&lead.id).expect("children").sessions.is_empty());
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 1);
    done(lead).await;
}

#[tokio::test]
async fn an_account_known_signed_out_only_from_settings_starts_no_child() {
    let lead = account_lead("settings-signed-out-account", Via::Subscription).await;
    fixture_account(&lead, SessionAgent::Codex, FIRST);
    lead.s.workbench.checked_plans(&[PlanUsage {
        no_reading: Some(NoReading::SignedOut),
        ..PlanUsage::signed_out(SessionAgent::Codex, Some(FIRST.into()))
    }]);
    let call = account_call(SessionAgent::Codex, "settings-signed-out", Some(FIRST));
    refusal(&lead, &call, "account_unavailable").await;
    assert!(
        lead.s
            .workbench
            .list_children(&lead.id)
            .expect("children")
            .sessions
            .is_empty()
    );
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 1);
    done(lead).await;
}

#[tokio::test]
async fn startup_refuses_removal_and_a_keyed_retry_survives_later_removal() {
    let lead = account_lead("pinned-account-removal", Via::Subscription).await;
    let wb = &lead.s.workbench;
    let dir = fixture_account(&lead, SessionAgent::Codex, FIRST);
    let ready = lead.s.root.join("finish-setup");
    let setup = format!(
        r#"i=0; while [ ! -e '{}' ] && [ "$i" -lt 600 ]; do sleep 0.05; i=$((i+1)); done"#,
        ready.display(),
    );
    wb.set_project_setup(&lead.s.project, Some(&setup))
        .expect("hold worktree setup");
    let call = account_call(SessionAgent::Codex, "pinned-removal", Some(FIRST));
    let answer = result_data(&post(&lead.at, &call).await);
    let child = answer["session_id"].as_str().expect("child id");
    wait_for(wb, child, |events| {
        events.iter().any(|event| {
            matches!(
                event.event,
                WbEvent::Setup {
                    status: nexus_workbench::event::SetupStatus::Running,
                    ..
                }
            )
        })
    })
    .await;
    let remove = || {
        nexus_workbench::accounts::remove_with_sign_out(
            &lead.s.root.join("accounts"),
            SessionAgent::Codex,
            FIRST,
            |_| panic!("a refused removal must leave the login in place"),
        )
    };
    let refusal = remove().expect_err("one launch still holds the account");
    assert!(refusal.contains("starting with this account"), "{refusal}");
    std::fs::write(ready, "").expect("finish fixture setup");
    assert_launch(&lead, &answer, SessionAgent::Codex, Some(&dir)).await;

    wb.remove_account(SessionAgent::Codex, FIRST)
        .expect("remove after startup");
    let retry = result_data(&post(&lead.at, &call).await);
    assert_eq!(retry["session_id"], answer["session_id"]);
    assert_eq!(retry["account"], FIRST);
    assert_eq!(lead.s.host.launches.lock().expect("launches").len(), 2);
    done(lead).await;
}

#[tokio::test]
async fn a_pinned_claude_subsession_stays_live_between_turns_and_keeps_its_account_on_handoff() {
    let lead = account_lead("pinned-claude-continuation", Via::Subscription).await;
    let wb = &lead.s.workbench;
    wb.set_orchestration_limits(Limits::default());
    let dir = fixture_account(&lead, SessionAgent::Claude, FIRST);
    fixture_account(&lead, SessionAgent::Claude, SECOND);
    let call = account_call(SessionAgent::Claude, "claude-continuation", Some(FIRST));
    let answer = result_data(&post(&lead.at, &call).await);
    assert_launch(&lead, &answer, SessionAgent::Claude, Some(&dir)).await;
    let child = answer["session_id"].as_str().expect("child id");
    wb.use_account_of(SessionAgent::Claude, Some(SECOND.into()));
    wb.checked_plans(&[
        plan(SessionAgent::Claude, FIRST, 99.0),
        plan(SessionAgent::Claude, SECOND, 10.0),
    ]);
    wb.send(child, "Another turn").await.expect("send");
    wait_for(wb, child, |events| turn_ends(events).len() == 2).await;
    assert_eq!(
        lead.s
            .host
            .launches
            .lock()
            .expect("launches")
            .iter()
            .filter(|launch| launch.thread_id == child)
            .count(),
        1,
        "the second prompt must stay in the pinned process",
    );

    let launch = launched(&lead.s, |l| endpoint(l).is_some_and(|at| at.token != lead.at.token)).await;
    let at = endpoint(&launch).expect("child endpoint");
    let reply = rpc(&post(
        &at,
        &json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "handoff_session", "arguments": {"agent": "claude", "prompt": "Continue the work"}}
        }),
    )
    .await);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let replacement: Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().expect("handoff text"))
            .expect("handoff result");
    assert_launch(&lead, &replacement, SessionAgent::Claude, Some(&dir)).await;
    done(lead).await;
}

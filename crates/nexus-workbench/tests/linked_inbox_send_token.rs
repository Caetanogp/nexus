//! `nexus sessions send` through the shared terminal, the agent's only shell: a command the agent wrote gets its run's
//! send token, so the CLI can send as the session. The person's own command does not, and no command ever gets the
//! run's full grant token.
use crate::support;
use nexus_workbench::event::{PermissionMode, Sender};
use nexus_workbench::orchestra::{SEND_TOKEN_VAR, TOKEN_VAR};
use nexus_workbench::{Config, MessageStatus, OrchCode, Workbench};
use serde_json::{Value, json};
use support::watch::{Launched, launched, record_launches};
use support::*;

/// Runs `command` in session `thread`'s terminal, the person's when `human`, and gives its output once it ends.
async fn run(workbench: &Workbench, thread: &str, command: &str, human: bool) -> String {
    let id = format!("{}-{human}", command.len());
    let started = workbench
        .terminal(thread, "run", json!({"command": command, "request_id": id}), human)
        .await
        .expect("run the command");
    finish(workbench, thread, &started["id"]).await
}

async fn finish(workbench: &Workbench, thread: &str, id: &Value) -> String {
    let (mut output, mut after) = (String::new(), 0);
    for _ in 0..30 {
        let read = workbench
            .terminal(
                thread,
                "read",
                json!({"id": id, "after": after, "wait_ms": 1000}),
                false,
            )
            .await
            .expect("read the command");
        output.push_str(read["output"].as_str().unwrap_or_default());
        after = read["next"].as_u64().expect("next cursor");
        if !matches!(read["terminal"]["status"].as_str(), Some("starting" | "running")) {
            assert_eq!(read["terminal"]["exitCode"], 0, "{read}");
            return output;
        }
    }
    panic!("the command did not end in 30 s");
}

fn launch_var(launch: &Launched, name: &str) -> String {
    launch
        .env
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn an_agents_terminal_command_sends_as_its_session_and_the_persons_cannot() {
    let s = setup_with("inbox-terminal-token", bounded(), true, |config| Config {
        terminal: true,
        ..config
    });
    record_launches(&s);
    let worker = root(&s, new_root(&s.project, "Worker")).await;
    let mut lead = new_root(&s.project, "Lead");
    lead.permission_mode = PermissionMode::Auto;
    let lead = root(&s, lead).await;
    let launch = launched(&s, |l| l.env.get("NEXUS_SESSION_ID") == Some(&json!(lead.id))).await;
    let send_token = launch_var(&launch, SEND_TOKEN_VAR);
    assert!(!send_token.is_empty() && send_token != launch_var(&launch, TOKEN_VAR));

    let print = format!(r#"printf '%s|%s|%s' "$NEXUS_SESSION_ID" "${SEND_TOKEN_VAR}" "${TOKEN_VAR}""#);
    // The agent's command: its session, its run's send token, and never the full grant token.
    let agent = run(&s.workbench, &lead.id, &print, false).await;
    assert_eq!(agent, format!("{}|{send_token}|", lead.id));
    // The person's command in the same terminal names the session but cannot prove it.
    let person = run(&s.workbench, &lead.id, &print, true).await;
    assert_eq!(person, format!("{}||", lead.id));

    // The person approves an agent's staged command as it is (Accept edits asks first): still the agent's.
    let staged = s
        .workbench
        .terminal(
            &worker.id,
            "run",
            json!({"command": print, "request_id": "staged"}),
            false,
        )
        .await
        .expect("stage the agent's command");
    assert_eq!(staged["status"], "awaitingUser");
    s.workbench
        .terminal(&worker.id, "execute", json!({"id": staged["id"]}), true)
        .await
        .expect("the person runs it");
    let approved = finish(&s.workbench, &worker.id, &staged["id"]).await;
    let worker_token = approved.split('|').nth(1).unwrap_or_default().to_string();
    assert!(!worker_token.is_empty() && worker_token != send_token, "{approved}");

    // What the agent's command printed is what the CLI presents: it sends as the lead, not as the person.
    let refused = s
        .workbench
        .send_as_session(&lead.id, "", &worker.id, "Hi", None)
        .await
        .expect_err("no token");
    assert_eq!(refused.code, OrchCode::NotYourSession);
    let token = agent.split('|').nth(1).unwrap_or_default();
    let sent = s
        .workbench
        .send_as_session(&lead.id, token, &worker.id, "From the terminal.", None)
        .await
        .expect("sent as the lead");
    assert_eq!(sent.status, MessageStatus::Started);
    let events = wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 2).await;
    let (text, from) = users(&events).last().cloned().expect("the carrying row");
    assert!(text.contains(">From the terminal.</nexus-message>"), "{text}");
    assert!(matches!(from, Some(Sender::Session { thread_id, .. }) if thread_id == lead.id));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// `nexus sessions send` run again after the CLI stopped waiting reaches the first message: its key goes through the
/// API, and the target gets the message once.
#[tokio::test]
async fn a_retried_send_with_its_key_delivers_once() {
    let s = setup_with("inbox-send-key", bounded(), true, |config| Config {
        terminal: true,
        ..config
    });
    record_launches(&s);
    let worker = root(&s, new_root(&s.project, "Worker")).await;
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let launch = launched(&s, |l| l.env.get("NEXUS_SESSION_ID") == Some(&json!(lead.id))).await;
    let token = launch_var(&launch, SEND_TOKEN_VAR);
    let api = crate::api::api_for(s.workbench.clone(), s.root.join("home"));
    let send = || {
        api.send_as_session(nexus_workbench::api::SendAsSessionArgs {
            from: lead.id.clone(),
            token: token.clone(),
            thread_id: worker.id.clone(),
            text: "Check the build.".into(),
            key: Some("k1".into()),
        })
    };
    let first = send().await.expect("sent");
    let again = send().await.expect("the retry");
    assert_eq!(again["messageId"], first["messageId"], "{first} {again}");
    let events = wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let events = s.workbench.events(&worker.id, 0).unwrap_or(events);
    let carried = users(&events)
        .iter()
        .filter(|(text, _)| text.contains(">Check the build.</nexus-message>"))
        .count();
    assert_eq!(carried, 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

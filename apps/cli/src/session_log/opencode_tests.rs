use serde_json::{Value, json};

use super::*;
use crate::opencode_remote::fake::Fake;

const SESSION: &str = "ses_test";

fn kinds(out: &Logged) -> Vec<String> {
    out.iter()
        .map(|(_, event)| {
            serde_json::to_value(event).expect("event")["kind"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

fn user(id: &str, text: &str) -> Value {
    json!({"id": id, "type": "user", "text": text, "time": {"created": 1000}})
}

fn idle(id: &str, outcome: &str) -> Value {
    json!({"id": id, "type": "idle", "outcome": outcome, "time": {"created": 5000}})
}

/// An assistant message that ran `echo hi`, its call complete.
fn ran_tool(id: &str) -> Value {
    json!({"id": id, "type": "assistant", "model": {"id": "glm-5", "providerID": "zai"},
        "time": {"created": 2000, "completed": 3000},
        "content": [
            {"type": "reasoning", "text": "I will run it."},
            {"type": "tool", "id": "call_1", "name": "bash", "time": {"created": 2100, "completed": 2900},
             "state": {"status": "completed", "input": {"command": "echo hi"}, "content": [{"type": "text", "text": "hi"}]}}
        ],
        "tokens": {"input": 100, "output": 20, "reasoning": 5, "cache": {"read": 50, "write": 0}},
        "cost": 0.01})
}

fn offline() -> Opencode {
    let api = crate::opencode_remote::Api::new("http://127.0.0.1:9", "x").expect("api");
    Opencode::new(api, SESSION.into())
}

#[tokio::test]
async fn reads_settled_messages_once_and_a_resumed_thread_reads_on() {
    let fake = Fake::start().await;
    fake.push(user("msg_1", "Say hi"));
    fake.push(ran_tool("msg_2"));
    // Still streaming: read once its call completes.
    fake.push(json!({"id": "msg_3", "type": "assistant", "time": {"created": 3100},
        "content": [{"type": "text", "text": "Done"}]}));
    let mut reader = Opencode::new(fake.api.clone(), SESSION.into());
    let (out, taken) = reader.read(0, 0, false).await.expect("read");
    assert_eq!(taken, 2);
    assert_eq!(
        kinds(&out),
        ["user", "turnStart", "thinking", "tool", "toolResult", "usage"]
    );
    let usage = serde_json::to_value(&out[5].1).expect("usage");
    assert_eq!(
        (usage["outputTokens"].as_u64(), usage["costUsd"].as_f64()),
        (Some(25), Some(0.01))
    );

    fake.state.lock().expect("state").messages[2]["time"]["completed"] = json!(3200);
    fake.push(idle("msg_4", "succeeded"));
    let (out, taken) = reader.read(2, 0, false).await.expect("read on");
    assert_eq!(taken, 2);
    assert_eq!(kinds(&out), ["text", "turnEnd"]);
    let end = serde_json::to_value(&out[1].1).expect("turn end");
    assert_eq!(
        (end["status"].as_str(), end["costUsd"].as_f64()),
        (Some("completed"), Some(0.01))
    );

    // Another run of the same thread reads only what came after the four messages it logged.
    fake.push(user("msg_5", "Again"));
    let mut resumed = Opencode::new(fake.api.clone(), SESSION.into());
    let (out, taken) = resumed.read(4, 0, false).await.expect("resumed");
    assert_eq!(
        (taken, kinds(&out)),
        (1, vec!["user".to_string(), "turnStart".to_string()])
    );
    let (out, taken) = resumed.read(5, 0, false).await.expect("nothing new");
    assert_eq!((taken, out.len()), (0, 0));
}

#[tokio::test]
async fn an_unsettled_message_is_read_as_it_stands_once_the_agent_exited() {
    let fake = Fake::start().await;
    fake.push(user("msg_1", "Say hi"));
    fake.push(json!({"id": "msg_2", "type": "assistant", "time": {"created": 3100},
        "content": [{"type": "text", "text": "Hal"}]}));
    let mut reader = Opencode::new(fake.api.clone(), SESSION.into());
    let (out, taken) = reader.read(0, 0, true).await.expect("read");
    assert_eq!((taken, kinds(&out)[2..].to_vec()), (2, vec!["text".to_string()]));
}

#[test]
fn a_message_during_a_turn_steers_it_and_idle_ends_it_with_its_outcome() {
    let mut reader = offline();
    let mut out = Vec::new();
    reader.message(&user("msg_1", "Start"), 0, &mut out);
    reader.message(&user("msg_2", "Also this"), 0, &mut out);
    reader.message(&idle("msg_3", "interrupted"), 0, &mut out);
    assert_eq!(kinds(&out), ["user", "turnStart", "user", "turnEnd"]);
    assert_eq!(serde_json::to_value(&out[3].1).expect("end")["status"], "interrupted");

    let mut out = Vec::new();
    reader.message(&user("msg_4", "Again"), 0, &mut out);
    let failed = json!({"id": "msg_5", "type": "idle", "outcome": "failed", "time": {"created": 1},
        "error": {"type": "provider", "message": "rate limited"}});
    reader.message(&failed, 0, &mut out);
    assert_eq!(kinds(&out), ["user", "turnStart", "error", "turnEnd"]);
    assert_eq!(serde_json::to_value(&out[3].1).expect("end")["status"], "error");
}

#[test]
fn a_failed_tool_reports_its_error_and_a_running_one_waits() {
    let mut message = ran_tool("msg_1");
    message["content"][1]["state"] =
        json!({"status": "error", "input": {}, "error": {"type": "denied", "message": "The user rejected it."}});
    assert!(settled(&message));
    let mut out = Vec::new();
    offline().message(&message, 0, &mut out);
    let result = out
        .iter()
        .find_map(|(_, event)| match event {
            WbEvent::ToolResult { output, is_error, .. } => Some((output.clone(), *is_error)),
            _ => None,
        })
        .expect("a result");
    assert_eq!(result, ("The user rejected it.".to_string(), true));

    message["content"][1]["state"] = json!({"status": "running", "input": {}, "metadata": {}});
    assert!(
        !settled(&message),
        "a completed call whose tool still runs is not settled"
    );
}

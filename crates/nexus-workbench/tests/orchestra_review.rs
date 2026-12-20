//! A start from a review session through the MCP tool always shows its card, whatever the project's saved answer,
//! and the card says it joins the review.

use crate::support;

use std::time::{Duration, Instant};

use nexus_workbench::Limits;
use nexus_workbench::event::PermissionMode;
use nexus_workbench::session_choice::{Preference, StartChoice};
use serde_json::json;
use support::review::*;
use support::watch::{Endpoint, first_endpoint};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// `start_session` over MCP with a progress token, as the agents call it: the answer streams, and the call waits for
/// the person's card. The tool's JSON, and whether it is an error.
async fn start_over_mcp(at: &Endpoint, arguments: serde_json::Value) -> (serde_json::Value, bool) {
    let body = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "start_session", "arguments": arguments, "_meta": {"progressToken": "review-card"}}})
    .to_string();
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        at.path,
        at.port,
        at.token,
        body.len(),
        body
    );
    let mut stream = TcpStream::connect(("127.0.0.1", at.port)).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read answer");
    let text = String::from_utf8_lossy(&raw);
    let rpc = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|data| serde_json::from_str::<serde_json::Value>(data).ok())
        .find(|value| value.get("result").is_some())
        .unwrap_or_else(|| panic!("no result: {text}"));
    let content = rpc["result"]["content"][0]["text"].as_str().expect("tool text");
    (
        serde_json::from_str(content).expect("tool JSON"),
        rpc["result"]["isError"].as_bool().unwrap_or(true),
    )
}

async fn pending(s: &Setup, id: &str) -> StartChoice {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(choice) = thread(&s.workbench, id).start_choices.into_iter().next() {
            return choice;
        }
        assert!(Instant::now() < deadline, "no start card");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_remembered_answer_does_not_skip_the_card_of_a_review_start() {
    let s = setup_reviews(
        "review-card",
        Limits {
            max_depth: Some(2),
            ..Limits::default()
        },
        false,
    );
    {
        let mut extra = s.host.extra.lock().unwrap_or_else(|p| p.into_inner());
        extra.insert(
            "FAKE_LAUNCH_RECORD".into(),
            s.root.join("launch.json").to_string_lossy().into_owned(),
        );
        extra.insert("FAKE_RECORD_SECRETS".into(), "1".into());
    }
    s.workbench
        .set_session_start_preference(&s.project, Preference::New)
        .expect("saved answer");
    let lead = review_session(&s, &s.project, PermissionMode::AcceptEdits).await;
    let at = first_endpoint(&s).await;
    let call = nexus_task::spawn(async move {
        start_over_mcp(
            &at,
            json!({"agent": "claude", "title": "Second opinion", "prompt": "Review the tests", "key": "second"}),
        )
        .await
    });
    let choice = pending(&s, &lead.id).await;
    assert_eq!(choice.review, Some(17));
    assert!(
        choice.place().contains("Review subsession of pull request #17"),
        "{}",
        choice.place()
    );
    assert!(!choice.can_remember);
    assert!(!call.is_finished(), "the start waits for the person");
    s.workbench
        .answer_session_start(&lead.id, &choice.id, Preference::New, true)
        .expect("answer the card");
    let (data, is_error) = call.await.expect("tool call");
    assert!(!is_error, "{data}");
    assert_eq!(data["choice"], "new", "{data}");
    let child_id = data["session_id"].as_str().expect("child id");
    // The worktree is made after the start returns.
    wait_for(&s.workbench, child_id, |events| turn_ends(events).len() == 1).await;
    let started = thread(&s.workbench, child_id);
    assert_eq!(
        started
            .worktree
            .as_ref()
            .and_then(|w| w.review.as_ref())
            .map(|r| r.number),
        Some(17)
    );
    // The remember request was ignored: the saved answer is unchanged.
    assert_eq!(
        s.workbench.session_start_preference(&s.project).expect("saved answer"),
        Preference::New
    );
    done_review(s).await;
}

async fn done_review(s: Setup) {
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

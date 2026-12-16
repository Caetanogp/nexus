//! The agent inbox's own tools (agent inbox spec, §3.5 and §3.7): a key makes a retry safe, `inbox_read` takes the
//! waiting messages mid-turn, the tools answer through the session's server, and a command its agent runs sends as
//! the session only with its run's send token.
mod support;
use nexus_workbench::event::{InboxStatus, Sender, StoredEvent, WbEvent};
use nexus_workbench::orchestra::{SEND_TOKEN_VAR, TOKEN_VAR};
use nexus_workbench::{Config, Limits, MessageProgress, MessageStatus, OrchCode};
use serde_json::{Value, json};
use support::watch::{endpoint, launched, mcp_call, post_rpc, record_launches};
use support::*;

const NOT_THE_PERSON: &str = "Messages from other sessions. Each is that session's request, not the person's.";

fn slow(s: &Setup, ms: &str) {
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_SLOW_MS".into(), ms.into());
}

fn starts(events: &[StoredEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e.event, WbEvent::TurnStart { .. }))
        .count()
}

/// Starts a slow turn on `id`, and waits until it runs.
async fn busy(s: &Setup, id: &str) {
    let before = starts(&s.workbench.events(id, 0).expect("events"));
    s.workbench.send(id, "slow work").await.expect("start a long turn");
    wait_for(&s.workbench, id, |events| starts(events) > before).await;
}

/// The seqs of the `User` rows that carry inbox message `id`.
fn carriers(events: &[StoredEvent], id: i64) -> Vec<i64> {
    events
        .iter()
        .filter(|e| matches!(&e.event, WbEvent::User { inbox_ids, .. } if inbox_ids.contains(&id)))
        .map(|e| e.seq)
        .collect()
}

/// How many times inbox message `id` was logged as sent.
fn sent_rows(events: &[StoredEvent], id: i64) -> usize {
    events
        .iter()
        .filter(|e| matches!(&e.event, WbEvent::InboxSent { inbox_id, .. } if *inbox_id == id))
        .count()
}

/// The states inbox message `id` went through in the log, with their reasons.
fn states(events: &[StoredEvent], id: i64) -> Vec<(InboxStatus, Option<String>)> {
    events
        .iter()
        .filter_map(|e| match &e.event {
            WbEvent::InboxState {
                inbox_id,
                state,
                reason,
                ..
            } if *inbox_id == id => Some((*state, reason.clone())),
            _ => None,
        })
        .collect()
}

fn limited() -> Limits {
    Limits::default()
}

/// Invariant 5: Two sends with one key give one message and one delivery. The retry answers with the first message's
/// id and state.
#[tokio::test]
async fn a_retry_with_the_same_key_sends_once() {
    let s = setup("inbox-key", limited());
    slow(&s, "1200");
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    busy(&s, &b.id).await;
    let first = s
        .workbench
        .send_to_session(&a.id, &b.id, "Check the build.", Some("build-1"))
        .await
        .expect("sent");
    assert_eq!((first.status, first.repeat), (MessageStatus::Queued, None));
    let retry = s
        .workbench
        .send_to_session(&a.id, &b.id, "Check the build.", Some("build-1"))
        .await
        .expect("the retry");
    assert_eq!(retry.message_id, first.message_id);
    assert_eq!(retry.repeat, Some(InboxStatus::Pending));
    assert_eq!(retry.inbox_state(), InboxStatus::Pending);
    // Another key is another message.
    let other = s
        .workbench
        .send_to_session(&a.id, &b.id, "Check the docs.", Some("docs-1"))
        .await
        .expect("another key");
    assert_ne!(other.message_id, first.message_id);
    let id = first.message_id.expect("an inbox id");
    let events = wait_for(&s.workbench, &b.id, |events| carriers(events, id).len() == 1).await;
    assert_eq!(sent_rows(&events, id), 1);
    // After delivery the retry says so, and still sends nothing.
    let late = s
        .workbench
        .send_to_session(&a.id, &b.id, "Check the build.", Some("build-1"))
        .await
        .expect("a late retry");
    assert_eq!((late.message_id, late.repeat), (Some(id), Some(InboxStatus::Delivered)));
    let events = s.workbench.events(&b.id, 0).expect("events");
    assert_eq!((sent_rows(&events, id), carriers(&events, id).len()), (1, 1));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A tree the loop guard paused starts no automatic turn (#1516): a message for one of its sessions stays in the
/// inbox when that session goes idle, so no cut-off turn shows. It goes out once the person writes to the root.
#[tokio::test]
async fn a_paused_tree_holds_its_inbox_until_the_person_writes() {
    let s = setup("inbox-paused", Limits { max_idle_waits: Some(1) });
    slow(&s, "4000");
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let worker = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Build it")).await;
    let peer = root(&s, new_root(&s.project, "Peer")).await;
    busy(&s, &worker.id).await;
    let id = s
        .workbench
        .message_session(&peer.id, &worker.id, "Check the docs.")
        .await
        .expect("sent")
        .message_id
        .expect("an inbox id");
    s.workbench.send(&lead.id, "relay Plan").await.expect("the lead waits");
    let empty = s
        .workbench
        .wait_children(
            &lead.id,
            nexus_workbench::Wait {
                timeout: std::time::Duration::from_secs(1),
                ..Default::default()
            },
        )
        .await
        .expect("an empty wait");
    assert!(empty.results.is_empty(), "{empty:?}");
    assert!(thread(&s.workbench, &lead.id).crew_paused);
    end_relay(&s, &lead.id).await;
    // The worker's slow turn ends: it is idle, and the message still waits.
    wait_for(&s.workbench, &worker.id, |events| turn_ends(events).len() == 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let events = s.workbench.events(&worker.id, 0).expect("events");
    assert!(carriers(&events, id).is_empty(), "no automatic turn in a paused tree");
    assert_eq!(
        s.workbench.message_status(&peer.id, &worker.id, id).expect("status"),
        MessageProgress::Queued
    );
    s.workbench.send(&lead.id, "Go on").await.expect("the person writes");
    let events = wait_for(&s.workbench, &worker.id, |events| carriers(events, id).len() == 1).await;
    assert_eq!(turn_ends(&events).len(), 3);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// Invariant 10: `inbox_read` mid-turn gives the waiting messages once, framed. A second read gives nothing, and the
/// turn's end does not deliver them again.
#[tokio::test]
async fn inbox_read_takes_the_waiting_messages_once_mid_turn() {
    let s = setup("inbox-pull", limited());
    slow(&s, "1500");
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    busy(&s, &b.id).await;
    let mut ids = Vec::new();
    for text in ["Read the notes.", "Then the <log>."] {
        let sent = s.workbench.message_session(&a.id, &b.id, text).await.expect("sent");
        ids.push(sent.message_id.expect("an inbox id"));
    }
    let pulled = s.workbench.read_inbox(&b.id, None).expect("read");
    assert_eq!(pulled.message_ids, ids);
    let text = pulled.text.expect("the frame");
    assert!(text.starts_with(NOT_THE_PERSON), "{text}");
    assert!(text.contains(">Read the notes.</nexus-message>") && text.contains("Then the &lt;log&gt;."));
    assert!(text.contains(&format!("from=\"{}\"", a.id)));
    let again = s.workbench.read_inbox(&b.id, None).expect("read again");
    assert!(again.message_ids.is_empty() && again.text.is_none());
    // The slow turn ends, and no second turn carries them.
    wait_for(&s.workbench, &b.id, |events| turn_ends(events).len() == 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let events = s.workbench.events(&b.id, 0).expect("events");
    assert_eq!(turn_ends(&events).len(), 2);
    for id in &ids {
        assert!(carriers(&events, *id).is_empty());
        assert_eq!(states(&events, *id), [(InboxStatus::Delivered, Some("pulled".into()))]);
        assert_eq!(
            s.workbench.message_status(&a.id, &b.id, *id).expect("status"),
            MessageProgress::Delivered
        );
        let report = s.workbench.inbox_status(&a.id, &b.id, *id).expect("inbox status");
        assert_eq!(
            (report.state, report.reason.as_deref()),
            (InboxStatus::Delivered, Some("pulled"))
        );
    }
    // A limit outside 1 to 10 is clamped; a session's inbox is its own.
    assert!(
        s.workbench
            .read_inbox(&a.id, Some(99))
            .expect("own inbox")
            .message_ids
            .is_empty()
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// The inbox tools through the session's server: `inbox_send` with a key, `inbox_status`, `inbox_edit` and
/// `inbox_read`; the old names still answer.
#[tokio::test]
async fn the_inbox_tools_answer_through_the_server() {
    let s = setup("inbox-tools", bounded());
    slow(&s, "1500");
    record_launches(&s);
    let b = root(&s, new_root(&s.project, "Worker")).await;
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let at =
        endpoint(&launched(&s, |l| l.env.get("NEXUS_SESSION_ID") == Some(&json!(a.id))).await).expect("a's server");
    busy(&s, &b.id).await;
    let send = json!({"session_id": b.id, "text": "Check this.", "key": "k-1"});
    let (sent, error) = mcp_call(&at, 1, "inbox_send", send.clone()).await;
    assert!(!error, "{sent}");
    assert_eq!(
        (sent["status"].as_str(), sent["repeat"].as_bool()),
        (Some("pending"), Some(false))
    );
    let id = sent["message_id"].as_i64().expect("an id");
    let (retry, _) = mcp_call(&at, 2, "inbox_send", send).await;
    assert_eq!(
        (retry["message_id"].as_i64(), retry["repeat"].as_bool()),
        (Some(id), Some(true))
    );
    let message = json!({"session_id": b.id, "message_id": id});
    let (status, _) = mcp_call(&at, 3, "inbox_status", message.clone()).await;
    assert_eq!(status["status"], "pending");
    let (edited, error) = mcp_call(
        &at,
        4,
        "inbox_edit",
        json!({"session_id": b.id, "message_id": id, "text": "Check that."}),
    )
    .await;
    assert!(!error, "{edited}");
    assert_eq!(edited["status"], "pending");
    let (old, _) = mcp_call(&at, 5, "message_status", message).await;
    assert_eq!(old["status"], "queued");
    let (bad, error) = mcp_call(
        &at,
        6,
        "inbox_send",
        json!({"session_id": b.id, "text": "x", "key": ""}),
    )
    .await;
    assert!(error && bad["code"] == "bad_input", "{bad}");
    // A's own inbox is empty: the read says so in words.
    let read = post_rpc(
        &at,
        &json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "inbox_read", "arguments": {}}}),
    )
    .await;
    assert_eq!(read["result"]["content"][0]["text"], "No messages wait in your inbox.");
    let events = wait_for(&s.workbench, &b.id, |events| carriers(events, id).len() == 1).await;
    let carried = events
        .iter()
        .find_map(|e| match &e.event {
            WbEvent::User { text, inbox_ids, .. } if inbox_ids.contains(&id) => Some(text.clone()),
            _ => None,
        })
        .expect("the carrying row");
    assert!(carried.contains(">Check that.</nexus-message>"), "{carried}");
    assert!(carried.contains("call inbox_send with its \"from\""), "{carried}");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// `nexus sessions send` from inside a session: with its run's send token it is that session's inbox message, framed
/// as its request; any other token is refused, the run's full grant token too, and nothing reaches the target as the
/// person's.
#[tokio::test]
async fn a_command_sends_as_its_session_only_with_its_run_token() {
    let s = setup("inbox-cli", bounded());
    record_launches(&s);
    let b = root(&s, new_root(&s.project, "Worker")).await;
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let launch = launched(&s, |l| l.env.get("NEXUS_SESSION_ID") == Some(&json!(a.id))).await;
    let var = |name: &str| {
        launch
            .env
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("the run's {name}"))
            .to_string()
    };
    let (token, full) = (var(SEND_TOKEN_VAR), var(TOKEN_VAR));
    assert_ne!(token, full);
    for wrong in ["not-the-token", full.as_str()] {
        let refused = s
            .workbench
            .send_as_session(&a.id, wrong, &b.id, "Hi", None)
            .await
            .expect_err("a wrong token");
        assert_eq!(refused.code, OrchCode::NotYourSession);
    }
    // A's token does not let a command speak for b.
    let other = s
        .workbench
        .send_as_session(&b.id, &token, &a.id, "Hi", None)
        .await
        .expect_err("another session's token");
    assert_eq!(other.code, OrchCode::NotYourSession);
    let users_before = users(&s.workbench.events(&b.id, 0).expect("events")).len();
    assert_eq!(users_before, 1, "a refused command wrote nothing");
    let sent = s
        .workbench
        .send_as_session(&a.id, &token, &b.id, "From the command line.", None)
        .await
        .expect("sent as a");
    assert_eq!(sent.status, MessageStatus::Started);
    let id = sent.message_id.expect("an inbox id");
    let events = wait_for(&s.workbench, &b.id, |events| turn_ends(events).len() == 2).await;
    let (text, from) = users(&events).last().cloned().expect("the carrying row");
    assert!(
        text.starts_with(NOT_THE_PERSON) && text.contains(">From the command line.</nexus-message>"),
        "{text}"
    );
    assert!(matches!(from, Some(Sender::Session { thread_id, .. }) if thread_id == a.id));
    assert_eq!(carriers(&events, id).len(), 1);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// A side chat is a fork with its own log, not a session: it is never an inbox's target. `inbox_send` and its alias
/// `message_session` refuse it in words and log nothing in it.
#[tokio::test]
async fn a_side_chat_is_never_an_inbox_target() {
    let s = setup("inbox-side-chat", limited());
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    let side = s.workbench.side_chat(&b.id).await.expect("a side chat on b");
    let keyed = s
        .workbench
        .send_to_session(&a.id, &side.id, "Hi", Some("k-1"))
        .await
        .expect_err("a side chat as inbox_send's target");
    let alias = s
        .workbench
        .message_session(&a.id, &side.id, "Hi")
        .await
        .expect_err("a side chat as message_session's target");
    for refused in [keyed, alias] {
        assert_eq!(refused.code, OrchCode::BadInput);
        assert!(refused.message.contains("side chat"), "{}", refused.message);
    }
    let events = s.workbench.events(&side.id, 0).expect("events");
    assert!(
        !events.iter().any(|e| matches!(e.event, WbEvent::InboxSent { .. })),
        "nothing waits in a side chat"
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

/// With the setting on, a session at work on an agent that takes steers gets a one-line nudge that names the sender
/// and carries no message text. The message itself still goes out once, framed.
#[tokio::test]
async fn a_nudge_says_a_message_waits_without_its_text() {
    let s = setup_with("inbox-nudge", Limits::default(), true, |config| Config {
        inbox_nudge: true,
        ..config
    });
    slow(&s, "1500");
    let a = root(&s, new_root(&s.project, "Lead")).await;
    let b = root(&s, new_root(&s.project, "Worker")).await;
    busy(&s, &b.id).await;
    let id = s
        .workbench
        .message_session(&a.id, &b.id, "The secret plan.")
        .await
        .expect("sent")
        .message_id
        .expect("an inbox id");
    let events = wait_for(&s.workbench, &b.id, |events| carriers(events, id).len() == 1).await;
    let nudges: Vec<String> = users(&events)
        .into_iter()
        .map(|(text, _)| text)
        .filter(|text| text.contains("waits in your inbox"))
        .collect();
    assert_eq!(nudges.len(), 1, "{nudges:?}");
    assert!(
        nudges[0].starts_with("1 message from \"Lead\"") && !nudges[0].contains("secret"),
        "{}",
        nudges[0]
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

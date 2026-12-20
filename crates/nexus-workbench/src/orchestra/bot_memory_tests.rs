use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// One request the fake Gateway saw.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

type Log = Arc<Mutex<Vec<Seen>>>;

/// A Gateway on loopback that answers each request from `answer`, given the request and how many came before it.
/// Status 0 drops the connection without an answer.
async fn gateway(
    answer: impl Fn(&Seen, usize) -> (u16, Value) + Send + Sync + 'static,
) -> (nexus_client::Client, Log, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let log: Log = Arc::default();
    let seen = log.clone();
    let answer = Arc::new(answer);
    let task = nexus_task::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (log, answer) = (seen.clone(), answer.clone());
            nexus_task::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let Ok(n) = stream.read(&mut chunk).await else { return };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&buf[..end]).to_string();
                    let length = head
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + length {
                        break (
                            head,
                            String::from_utf8_lossy(&buf[end + 4..end + 4 + length]).to_string(),
                        );
                    }
                };
                let mut lines = head.lines();
                let mut start = lines.next().unwrap_or_default().split(' ');
                let request = Seen {
                    method: start.next().unwrap_or_default().to_string(),
                    path: start.next().unwrap_or_default().to_string(),
                    headers: lines
                        .filter_map(|line| line.split_once(':'))
                        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
                        .collect(),
                    body,
                };
                let before = {
                    let mut log = log.lock().expect("log");
                    log.push(request.clone());
                    log.len() - 1
                };
                let (status, value) = answer(&request, before);
                if status == 0 {
                    // The connection drops after Gateway read the request: the client never hears its answer.
                    return;
                }
                let text = value.to_string();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    let client = nexus_client::Client::new(nexus_client::ClientOptions::new(&url));
    (client, log, task)
}

fn text(answer: &Value) -> Value {
    serde_json::from_str(answer["content"][0]["text"].as_str().expect("text")).expect("json")
}

async fn call(client: &nexus_client::Client, name: &str, arguments: Value) -> Value {
    call_with(Some(client.clone()), name, Some(&arguments))
        .await
        .expect("a bot memory tool")
}

fn note(revision: u64) -> Value {
    json!({"id": "n1", "botId": "bot_ci", "kind": "fact", "title": "t", "body": "b", "tags": [], "revision": revision})
}

#[test]
fn lists_five_tools_and_only_search_and_get_read() {
    let tools = definitions();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().expect("name")).collect();
    assert_eq!(names, NAMES);
    let reads: Vec<bool> = tools
        .iter()
        .map(|tool| tool["annotations"]["readOnlyHint"].as_bool().expect("hint"))
        .collect();
    assert_eq!(reads, [true, true, false, false, false]);
    assert_eq!(tools[4]["annotations"]["destructiveHint"], true);
    assert!(tools.iter().all(|tool| {
        tool["description"]
            .as_str()
            .is_some_and(|text| text.starts_with("Only in a bot run:"))
    }));
}

#[test]
fn search_arguments_map_to_gateway_names_and_bad_ones_are_refused() {
    let args = json!({"bot_id": "bot_ci", "query": "ABC-1234", "sources": ["log"], "log_source": "run:",
                      "since": "2026-01-01T00:00:00Z", "limit": 5});
    let body = search_body(args.as_object().expect("object")).expect("body");
    assert_eq!(
        body,
        json!({"query": "ABC-1234", "sources": ["log"], "logSource": "run:", "since": "2026-01-01T00:00:00Z", "limit": 5})
    );
    for bad in [
        json!({"bot_id": "b", "query": ""}),
        json!({"bot_id": "b", "query": "x", "limit": 51}),
        json!({"bot_id": "b", "query": "x", "sources": "log"}),
        json!({"bot_id": "b", "query": "x", "q": "y"}),
    ] {
        assert!(search_body(bad.as_object().expect("object")).is_err(), "{bad}");
    }
    let kind = json!({"title": "t", "body": "b", "kind": "rumor"});
    assert!(note_body(kind.as_object().expect("object")).is_err());
}

/// The note id a save sent.
fn sent_id(seen: &Seen) -> String {
    let body: Value = serde_json::from_str(&seen.body).expect("json");
    body["id"].as_str().expect("an id").to_string()
}

#[tokio::test]
async fn a_save_whose_answer_is_lost_after_it_commits_replays_one_note() {
    // Gateway commits the first send, then the connection drops; the retry with the same key replays the receipt.
    let commits: Arc<Mutex<Vec<String>>> = Arc::default();
    let stored = commits.clone();
    let (client, log, server) = gateway(move |seen, _| {
        let key = seen.header("idempotency-key").unwrap_or_default().to_string();
        let mut stored = stored.lock().expect("commits");
        let first = !stored.contains(&key);
        if first {
            stored.push(key);
            return (0, Value::Null);
        }
        // Gateway's replay: the first answer's status and its compact receipt, no text.
        (
            201,
            json!({"id": sent_id(seen), "botId": "bot_ci", "revision": 1, "deleted": false, "replayed": true}),
        )
    })
    .await;
    let saved = call(
        &client,
        MEMORY_SAVE,
        json!({"bot_id": "bot_ci", "title": "Release day", "body": "Tuesdays", "kind": "decision"}),
    )
    .await;
    assert_eq!(saved["isError"], false, "{saved}");
    let log = log.lock().expect("log").clone();
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(commits.lock().expect("commits").len(), 1, "one mutation");
    assert_eq!(log[1].header("idempotency-key"), log[0].header("idempotency-key"));
    assert_eq!(sent_id(&log[0]), sent_id(&log[1]), "one note id across sends");
    assert_eq!(
        text(&saved)["id"],
        sent_id(&log[0]),
        "the answer is the note first sent"
    );
    assert_eq!(text(&saved)["revision"], 1);
    assert_eq!(text(&saved)["replayed"], true);
    let body: Value = serde_json::from_str(&log[0].body).expect("json");
    assert_eq!(body["kind"], "decision");
    server.abort();
}

#[tokio::test]
async fn a_save_committed_then_rate_limited_on_every_resend_keeps_its_code_and_names_its_note_id() {
    // Gateway commits the first send and the answer is lost; every resend is then refused with 429.
    let commits: Arc<Mutex<Vec<String>>> = Arc::default();
    let stored = commits.clone();
    let (client, log, server) = gateway(move |seen, _| {
        let mut stored = stored.lock().expect("commits");
        if stored.is_empty() {
            stored.push(sent_id(seen));
            return (0, Value::Null);
        }
        (429, json!({"error": {"code": "rate_limited", "message": "slow down"}}))
    })
    .await;
    let saved = call(
        &client,
        MEMORY_SAVE,
        json!({"bot_id": "bot_ci", "title": "Release day", "body": "Tuesdays"}),
    )
    .await;
    assert_eq!(saved["isError"], true, "{saved}");
    let answer = text(&saved);
    let committed = commits.lock().expect("commits")[0].clone();
    assert_eq!(answer["code"], "rate_limited", "Gateway's last refusal stays");
    assert_eq!(
        answer["noteId"],
        committed.as_str(),
        "the id the committed send carried"
    );
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains(&format!("note_id {committed}")), "{message}");
    let log = log.lock().expect("log").clone();
    assert!(log.len() >= 2, "{log:?}");
    assert!(
        log.iter().all(|seen| sent_id(seen) == committed),
        "every send carries one note id"
    );
    server.abort();
}

#[tokio::test]
async fn a_retry_after_an_early_miss_names_the_same_note_and_key_so_a_late_commit_is_saved_once() {
    // Phase 1: every send is lost; Gateway commits the first one only later, after memory_get missed it.
    let committed: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let late = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (stored, landed) = (committed.clone(), late.clone());
    let (client, log, server) = gateway(move |seen, _| match seen.method.as_str() {
        "GET" => (
            404,
            json!({"error": {"code": "note_not_found", "message": "no such note"}}),
        ),
        _ if !landed.load(std::sync::atomic::Ordering::SeqCst) => (0, Value::Null),
        _ => {
            let key = seen.header("idempotency-key").unwrap_or_default().to_string();
            let mut stored = stored.lock().expect("commits");
            let receipt = json!({"id": sent_id(seen), "botId": "bot_ci", "revision": 1, "deleted": false});
            if stored.iter().any(|(sent, _)| *sent == key) {
                let mut replay = receipt;
                replay["replayed"] = json!(true);
                return (201, replay);
            }
            stored.push((key, sent_id(seen)));
            (201, receipt)
        }
    })
    .await;
    let save = json!({"bot_id": "bot_ci", "title": "Release day", "body": "Tuesdays"});
    let unknown = call(&client, MEMORY_SAVE, save.clone()).await;
    let id = text(&unknown)["noteId"].as_str().expect("the note id").to_string();
    let says = text(&unknown)["message"].as_str().expect("message").to_string();
    assert!(
        says.contains(&format!("note_id {id}")),
        "a retry names the same note: {says}"
    );
    assert!(says.contains("Don't save it without note_id"), "{says}");
    let missed = call(&client, MEMORY_GET, json!({"bot_id": "bot_ci", "entry_id": id})).await;
    assert_eq!(text(&missed)["code"], "note_not_found");
    // The first send lands late, under its own key.
    let first = log.lock().expect("log")[0].clone();
    committed.lock().expect("commits").push((
        first.header("idempotency-key").unwrap_or_default().to_string(),
        id.clone(),
    ));
    late.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut retry = save.clone();
    retry["note_id"] = json!(id);
    let saved = call(&client, MEMORY_SAVE, retry).await;
    assert_eq!(text(&saved)["id"], id.as_str(), "{saved}");
    assert_eq!(text(&saved)["replayed"], true, "the retry replays the late commit");
    assert_eq!(committed.lock().expect("commits").len(), 1, "one note, saved once");
    let posts: Vec<Seen> = log
        .lock()
        .expect("log")
        .iter()
        .filter(|seen| seen.method == "POST")
        .cloned()
        .collect();
    assert!(posts.iter().all(|seen| sent_id(seen) == id));
    assert!(
        posts
            .iter()
            .all(|seen| seen.header("idempotency-key") == first.header("idempotency-key"))
    );
    server.abort();
}

#[tokio::test]
async fn a_save_never_answered_names_its_note_id_so_the_agent_checks_before_saving_again() {
    let (client, log, server) = gateway(|_, _| (0, Value::Null)).await;
    let unknown = call(
        &client,
        MEMORY_SAVE,
        json!({"bot_id": "bot_ci", "title": "Release day", "body": "Tuesdays"}),
    )
    .await;
    assert_eq!(unknown["isError"], true, "{unknown}");
    let log = log.lock().expect("log").clone();
    assert!(log.len() > 1, "the client sent it again: {log:?}");
    let id = sent_id(&log[0]);
    assert!(log.iter().all(|seen| sent_id(seen) == id));
    assert_eq!(text(&unknown)["code"], "outcome_unknown");
    assert_eq!(text(&unknown)["noteId"], id.as_str());
    assert!(
        text(&unknown)["message"]
            .as_str()
            .expect("message")
            .contains(&format!("note_id {id}"))
    );
    server.abort();
}

#[tokio::test]
async fn a_note_keeps_its_text_as_written() {
    let (client, log, server) = gateway(|_, _| (201, note(1))).await;
    let procedure = "1. Build\n    cargo build\n2. Ship\n";
    call(
        &client,
        MEMORY_SAVE,
        json!({"bot_id": "bot_ci", "title": " Deploy ", "body": procedure, "kind": "procedure"}),
    )
    .await;
    let body: Value = serde_json::from_str(&log.lock().expect("log")[0].body).expect("json");
    assert_eq!(body["body"], procedure, "indentation stays");
    assert_eq!(body["title"], " Deploy ");
    let blank = call(
        &client,
        MEMORY_SAVE,
        json!({"bot_id": "bot_ci", "title": "t", "body": "  \n "}),
    )
    .await;
    assert_eq!(blank["isError"], true, "{blank}");
    assert_eq!(log.lock().expect("log").len(), 1, "a blank body is never sent");
    server.abort();
}

#[tokio::test]
async fn edits_and_deletes_send_the_revision_read_and_a_stale_one_says_what_to_do() {
    let stale = || {
        (
            412,
            json!({"error": {"code": "version_mismatch", "message": "stale", "details": {"revision": 4}}}),
        )
    };
    let (client, log, server) = gateway(move |seen, _| match (seen.method.as_str(), seen.header("if-match")) {
        ("PUT", Some("\"3\"")) => (200, note(4)),
        ("DELETE", Some("\"4\"")) => (
            200,
            json!({"id": "n1", "botId": "bot_ci", "revision": 5, "deletedAt": "2026-12-20T00:00:00Z"}),
        ),
        _ => stale(),
    })
    .await;
    let edit =
        |revision: u64| json!({"bot_id": "bot_ci", "note_id": "n1", "revision": revision, "title": "t", "body": "b"});
    let updated = call(&client, MEMORY_UPDATE, edit(3)).await;
    assert_eq!(text(&updated)["revision"], 4, "{updated}");
    let stale_edit = call(&client, MEMORY_UPDATE, edit(2)).await;
    assert_eq!(text(&stale_edit)["code"], "version_mismatch", "{stale_edit}");
    assert!(
        text(&stale_edit)["message"]
            .as_str()
            .expect("message")
            .contains("revision 4")
    );
    let stale_delete = call(
        &client,
        MEMORY_FORGET,
        json!({"bot_id": "bot_ci", "note_id": "n1", "revision": 2}),
    )
    .await;
    assert_eq!(text(&stale_delete)["code"], "version_mismatch");
    assert!(
        text(&stale_delete)["message"]
            .as_str()
            .expect("message")
            .contains("revision 4")
    );
    let deleted = call(
        &client,
        MEMORY_FORGET,
        json!({"bot_id": "bot_ci", "note_id": "n1", "revision": 4}),
    )
    .await;
    assert_eq!(deleted["isError"], false, "{deleted}");
    assert_eq!(text(&deleted)["deletedAt"], "2026-12-20T00:00:00Z");
    let log = log.lock().expect("log").clone();
    let sent: Vec<_> = log
        .iter()
        .map(|seen| (seen.method.as_str(), seen.header("if-match").unwrap_or_default()))
        .collect();
    assert_eq!(
        sent,
        [
            ("PUT", "\"3\""),
            ("PUT", "\"2\""),
            ("DELETE", "\"2\""),
            ("DELETE", "\"4\"")
        ],
        "no lookup before an edit, and the revision read on each"
    );
    assert!(log.iter().all(|seen| seen.path == "/v1/bots/bot_ci/memory/notes/n1"));
    assert!(log.iter().all(|seen| seen.header("idempotency-key").is_some()));
    server.abort();
}

#[tokio::test]
async fn a_search_keeps_gateways_ranking_and_its_first_hit_reads_in_full() {
    let ranked = json!({"results": [
        {"id": "line:41", "kind": "line", "snippet": "Fixed ABC-1234 in src/auth.rs", "score": 9.5,
         "match": "exact", "source": "run:run_old", "trusted": true, "createdAt": "2026-11-02T10:00:00Z"},
        {"id": "note0001", "kind": "note", "snippet": "Auth tokens rotate weekly", "score": 0.4,
         "match": "text", "revision": 2, "noteKind": "fact", "title": "Auth", "createdAt": "2026-11-03T10:00:00Z"},
    ]});
    let (client, log, server) = gateway(move |seen, _| match (seen.method.as_str(), seen.path.as_str()) {
        ("POST", "/v1/bots/bot_ci/memory/search") => (200, ranked.clone()),
        ("GET", "/v1/bots/bot_ci/memory/entries/line:41") => (
            200,
            json!({"id": "line:41", "kind": "line", "seq": 41, "text": "Fixed ABC-1234 in src/auth.rs by rotating keys",
                   "source": "run:run_old", "trusted": true, "createdAt": "2026-11-02T10:00:00Z"}),
        ),
        _ => (404, Value::Null),
    })
    .await;
    let found = call(
        &client,
        MEMORY_SEARCH,
        json!({"bot_id": "bot_ci", "query": "ABC-1234 src/auth.rs"}),
    )
    .await;
    let results = text(&found)["results"].as_array().expect("results").clone();
    assert_eq!(results.len(), 2, "{found}");
    let first = &results[0];
    assert_eq!(first["id"], "line:41", "Gateway's order stays");
    assert_eq!(first["snippet"], "Fixed ABC-1234 in src/auth.rs");
    assert_eq!(first["source"], "run:run_old");
    assert_eq!(first["match"], "exact");
    let entry = call(
        &client,
        MEMORY_GET,
        json!({"bot_id": "bot_ci", "entry_id": first["id"].as_str().expect("id")}),
    )
    .await;
    assert_eq!(text(&entry)["seq"], 41, "{entry}");
    assert_eq!(text(&entry)["source"], "run:run_old");
    let searched: Value = serde_json::from_str(&log.lock().expect("log")[0].body).expect("json");
    assert_eq!(searched["query"], "ABC-1234 src/auth.rs");
    server.abort();
}

#[tokio::test]
async fn refusals_keep_gateways_code_and_say_what_to_do() {
    let refuse = |status: u16, code: &str| (status, json!({"error": {"code": code, "message": "no"}}));
    let (client, log, server) = gateway(move |seen, _| match (seen.method.as_str(), seen.path.as_str()) {
        ("POST", "/v1/bots/bot_ro/memory/notes") => refuse(403, "bot_read_only"),
        ("POST", "/v1/bots/bot_other/memory/search") => refuse(403, "memory_read_forbidden"),
        ("POST", "/v1/bots/bot_ended/memory/notes") => refuse(403, "memory_write_forbidden"),
        ("POST", "/v1/bots/bot_policy/memory/notes") => refuse(403, "bots_policy_off"),
        ("GET", "/v1/bots/bot_ci/memory/entries/note0009") => refuse(404, "note_not_found"),
        ("GET", "/v1/bots/bot_ci/memory/entries/line:99") => refuse(404, "entry_not_found"),
        ("GET", "/v1/bots/bot_gone/memory/entries/note0001") => refuse(404, "not_found"),
        ("GET", "/v1/bots/bot_bare/memory/entries/note0001") => (404, Value::Null),
        _ => refuse(405, "method_not_allowed"),
    })
    .await;
    let save = |bot: &str| json!({"bot_id": bot, "title": "t", "body": "b"});
    let get = |bot: &str, entry: &str| json!({"bot_id": bot, "entry_id": entry});
    let cases = [
        (MEMORY_SAVE, save("bot_ro"), Some("bot_read_only"), "read-only"),
        (
            MEMORY_SEARCH,
            json!({"bot_id": "bot_other", "query": "x"}),
            Some("memory_read_forbidden"),
            "own bot",
        ),
        (
            MEMORY_SAVE,
            save("bot_ended"),
            Some("memory_write_forbidden"),
            "own bot",
        ),
        (
            MEMORY_SAVE,
            save("bot_policy"),
            Some("bots_policy_off"),
            "Bots policy is off",
        ),
        (
            MEMORY_GET,
            get("bot_ci", "note0009"),
            Some("note_not_found"),
            "memory_search",
        ),
        (
            MEMORY_GET,
            get("bot_ci", "line:99"),
            Some("entry_not_found"),
            "memory_search",
        ),
        (
            MEMORY_GET,
            get("bot_gone", "note0001"),
            Some("not_found"),
            "or bot memory is off",
        ),
        (MEMORY_GET, get("bot_bare", "note0001"), None, "not on here"),
        (
            MEMORY_GET,
            get("bot_old", "note0001"),
            Some("method_not_allowed"),
            "not on here",
        ),
    ];
    for (tool, args, code, says) in &cases {
        let answer = call(&client, tool, args.clone()).await;
        assert_eq!(answer["isError"], true, "{answer}");
        let body = text(&answer);
        if let Some(code) = code {
            assert_eq!(body["code"], *code, "{answer}");
        }
        assert!(
            body["message"].as_str().expect("message").contains(says),
            "{tool} {args}: {answer}"
        );
    }
    assert_eq!(log.lock().expect("log").len(), cases.len(), "no refusal is sent again");
    assert!(call_with(None, "start_session", None).await.is_none());
    let signed_out = call_with(None, MEMORY_SEARCH, None).await.expect("a bot memory tool");
    assert_eq!(signed_out["isError"], true);
    server.abort();
}

#[tokio::test]
async fn offered_only_when_the_account_says_bot_memory_is_on() {
    for (features, wanted) in [
        (json!({"bots": true, "botMemory": true}), true),
        (json!({"bots": true}), false),
    ] {
        let me = json!({"tenant": {"id": "ten_1"}, "features": features});
        let (client, _, server) = gateway(move |_, _| (200, me.clone())).await;
        assert_eq!(served(&client).await, wanted, "{features}");
        server.abort();
    }
}

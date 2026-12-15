use super::*;

use std::sync::Mutex;

use crate::agent_launch::tests::fake_gateway;
use nexus_client::ClientOptions;

const AGY_ID: &str = "7c1e2f4a-93b5-4d06-8a1f-2b3c4d5e6f70";
const AT: i64 = 1_800_000_000_000;

fn attribute<'a>(record: &'a Value, key: &str) -> &'a Value {
    &record["attributes"]
        .as_array()
        .expect("attributes")
        .iter()
        .find(|entry| entry["key"] == key)
        .expect(key)["value"]
}

fn log_records(body: &Value) -> &[Value] {
    body["resourceLogs"][0]["scopeLogs"][0]["logRecords"]
        .as_array()
        .expect("OTLP log records")
}

fn add_call(db: &rusqlite::Connection, idx: i64, input: u8, output: u8) {
    // chat_model.usage: input_tokens and output_tokens.
    let data = [0x0a, 6, 0x22, 4, 0x10, input, 0x18, output];
    db.execute(
        "INSERT INTO gen_metadata VALUES (?1, ?2, ?3)",
        rusqlite::params![idx, data.as_slice(), data.len() as i64],
    )
    .expect("insert call");
}

#[tokio::test]
async fn cli_run_and_workbench_resume_post_disjoint_antigravity_calls() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let captured = received.clone();
    let (url, server) = fake_gateway(move |path, request| {
        let mut captured = captured.lock().expect("received");
        let request: Value = serde_json::from_str(request).expect("request JSON");
        captured.push((path.to_string(), request));
        (200, json!({}))
    })
    .await;
    let client = Client::new(ClientOptions::new(&url));
    let dir = std::env::temp_dir().join(format!("agy-usage-resume-{}", uuid::Uuid::new_v4()));
    let cli_before = Before::take(Some(dir.clone()), None, false);
    std::fs::create_dir_all(&dir).expect("directory");
    let db = rusqlite::Connection::open(dir.join(format!("{AGY_ID}.db"))).expect("database");
    db.execute("CREATE TABLE gen_metadata (idx INTEGER, data BLOB, size INTEGER)", [])
        .expect("schema");
    add_call(&db, 0, 5, 7);
    add_call(&db, 2, 6, 8);
    let antigravity_usage::Usage::Known(cli) = cli_before.read(Some(AGY_ID)) else {
        panic!("CLI must see its calls")
    };
    // The CLI sends the same body with no ACP model or timestamp.
    let cli_body = body(cli.iter().map(|row| antigravity_record(AGY_ID, row, None)));
    client.post(&session_usage("cli"), cli_body).await.expect("CLI report");

    let before = Before::take(Some(dir.clone()), Some(AGY_ID), false);
    let run = Reporter::for_session(&client, SessionAgent::Antigravity, Via::Subscription, "desktop")
        .expect("reporter")
        .start(0, Some(before));
    add_call(&db, 5, 9, 10);
    run.turn_ended(AGY_ID, Some("gemini"), AT);
    run.turn_ended(AGY_ID, Some("gemini"), AT);
    run.finish().await;
    client
        .post("/v1/agents/sessions/desktop/end", json!({}))
        .await
        .expect("end");

    let resumed_cli = Before::take(Some(dir.clone()), Some(AGY_ID), false);
    add_call(&db, 7, 11, 12);
    let antigravity_usage::Usage::Known(cli) = resumed_cli.read(Some(AGY_ID)) else {
        panic!("resumed CLI must see its calls")
    };
    let cli_body = body(cli.iter().map(|row| antigravity_record(AGY_ID, row, None)));
    client
        .post(&session_usage("cli-resume"), cli_body)
        .await
        .expect("resumed CLI report");

    let seen = received.lock().expect("requests");
    assert_eq!(
        seen.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
        [
            session_usage("cli"),
            session_usage("desktop"),
            "/v1/agents/sessions/desktop/end".into(),
            session_usage("cli-resume")
        ]
    );
    let cli = log_records(&seen[0].1);
    let desktop = log_records(&seen[1].1);
    let ids: Vec<_> = cli
        .iter()
        .chain(desktop)
        .chain(log_records(&seen[3].1))
        .map(|record| {
            attribute(record, "request_id")["stringValue"]
                .as_str()
                .expect("request id")
        })
        .collect();
    assert_eq!(ids, [0, 2, 5, 7].map(|idx| format!("antigravity:{AGY_ID}:{idx}")));
    assert_eq!(attribute(&desktop[0], "model")["stringValue"], "gemini");
    assert_eq!(
        attribute(&desktop[0], "event.timestamp")["stringValue"],
        "2027-01-15T08:00:00+00:00"
    );
    assert_eq!(attribute(&desktop[0], "input_tokens")["intValue"], 9);
    assert_eq!(attribute(&desktop[0], "output_tokens")["intValue"], 10);
    assert_eq!(attribute(&desktop[0], "cache_read_tokens")["intValue"], 0);
    assert_eq!(attribute(&desktop[0], "cache_creation_tokens")["intValue"], 0);
    server.abort();
    drop(db);
    std::fs::remove_dir_all(dir).expect("remove database");
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn only_subscription_turns_post_and_unsupported_stops_the_run() {
    for (status, code, expected) in [
        (200, "", 2),
        (409, "usage_unsupported", 1),
        (404, "not_found", 1),
        (405, "", 1),
    ] {
        let received = Arc::new(Mutex::new(Vec::new()));
        let captured = received.clone();
        let (url, server) = fake_gateway(move |path, request| {
            assert_eq!(path, session_usage("sub"));
            captured
                .lock()
                .expect("requests")
                .push(serde_json::from_str::<Value>(request).expect("request JSON"));
            (status, json!({"error": {"code": code}}))
        })
        .await;
        let client = Client::new(ClientOptions::new(&url));
        assert!(Reporter::for_session(&client, SessionAgent::Opencode, Via::Nexus, "nexus").is_none());
        let mut run = Reporter::for_session(&client, SessionAgent::Opencode, Via::Subscription, "sub")
            .expect("reporter")
            .start(3, None);
        let usage = Usage {
            input_tokens: 3,
            output_tokens: 5,
            cache_read_tokens: 7,
            cache_write_tokens: 9,
            cache_writes: None,
        };
        run.call("native-id", "model", usage, AT);
        run.call("native-id", "model", usage, AT + 1);
        run.finish().await;
        let seen = received.lock().expect("requests");
        assert_eq!(seen.len(), expected);
        for (offset, body) in seen.iter().enumerate() {
            let [record] = log_records(body) else {
                panic!("one record per turn")
            };
            assert_eq!(
                attribute(record, "request_id")["stringValue"],
                format!("opencode:native-id:{}", 3 + offset)
            );
            assert_eq!(attribute(record, "cache_read_tokens")["intValue"], 7);
            assert_eq!(attribute(record, "cache_creation_tokens")["intValue"], 9);
        }
        server.abort();
    }
}

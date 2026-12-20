use super::*;
use nexus_agent_memory::{Scope, Source, Store};

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_relayed_write_answers_with_the_apps_result_or_says_it_was_not_saved() {
    let saved = json!({"jsonrpc": "2.0", "id": 1, "result": tool_result(&json!({"saved": "Saved."}), false)});
    assert_eq!(written(Ok(format!("{saved}\n")), &json!({})), saved["result"]);

    let refused = written(
        Ok(json!({"jsonrpc": "2.0", "id": 1, "error": {"message": "invalid"}}).to_string()),
        &json!({}),
    );
    assert_eq!(refused["isError"], true);
    assert!(text(&refused).contains("The note was not saved: invalid"), "{refused}");

    // No answer: the app may have written it, and the caller learns which change to name when it tries again.
    let lost = written(Err("timed out".into()), &json!({"operationId": "op-1"}));
    assert_eq!(lost["isError"], true);
    assert!(text(&lost).contains("may not have been saved"), "{lost}");
    let lost: Value = serde_json::from_str(&text(&lost)).expect("json");
    assert_eq!(lost["operationId"], "op-1");

    let away = no_app(&json!({"id": 7}));
    assert_eq!(away["id"], 7);
    assert_eq!(away["result"]["isError"], true);
    assert!(text(&away["result"]).contains("The note was not saved"), "{away}");
}

#[test]
fn a_write_gets_an_operation_id_before_it_leaves_and_keeps_the_callers() {
    let fresh = with_operation(&json!({"text": "x"}));
    let id = fresh["operationId"].as_str().expect("an id");
    assert_eq!(uuid::Uuid::parse_str(id).expect("a uuid").get_version_num(), 7);
    assert_eq!(fresh["text"], "x");
    assert_eq!(fresh[OPERATION_NEW], true, "a new id is marked as a first try");

    // A retry's id is the caller's, and a caller cannot pass the mark off as its own.
    let again = with_operation(&json!({"text": "x", "operationId": "op-1", "operationNew": true}));
    assert_eq!(again["operationId"], "op-1");
    assert!(again.get(OPERATION_NEW).is_none(), "{again}");
}

/// A cloud session's copy with one note, and its tools on it.
fn copy_session(root: &std::path::Path) -> Session {
    let app = Store::new(root.join("app"));
    app.set_enabled(true).expect("memory on");
    app.remember(Scope::Shared, Source::Person, "From the copy")
        .expect("a note");
    let notes = app
        .cloud_notes(None, nexus_agent_memory::Sharing::Shared)
        .expect("read")
        .expect("memory is on");
    let copy = Store::new(root.join("copy"));
    copy.install_copy(&notes).expect("the copy");
    Session::on_copy(copy, root, "codex".into(), "t1".into())
}

fn call(tools: &[LocalTool<'_>], name: &str, arguments: Value) -> Value {
    let tool = tools.iter().find(|tool| tool.name == name).expect("the tool");
    (tool.call)(&arguments)
}

#[test]
fn recall_goes_to_the_host_and_reads_the_copy_when_the_host_has_no_answer() {
    let tmp = tempfile::tempdir().expect("a folder");
    let session = copy_session(tmp.path());
    let seen = std::sync::Mutex::new(Vec::<(String, Value)>::new());
    let host_answer = std::sync::Mutex::new(Ok::<_, String>(
        json!({"jsonrpc": "2.0", "id": 1, "result": tool_result(&json!({"from": "host"}), false)}).to_string(),
    ));
    let relay = |name: &str, arguments: &Value| {
        seen.lock().expect("seen").push((name.into(), arguments.clone()));
        host_answer.lock().expect("answer").clone()
    };
    let tools = cloud_tools(&session, Some(&relay));

    let answered = call(&tools, "recall", json!({}));
    let from_host: Value = serde_json::from_str(&text(&answered)).expect("json");
    assert_eq!(from_host, json!({"from": "host"}), "the host's answer carries no mark");

    // The host declines (it keeps no copy): the copy here.
    *host_answer.lock().expect("answer") =
        Ok(json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32601, "message": "no copy"}}).to_string());
    let local = call(&tools, "recall", json!({}));
    assert!(text(&local).contains("From the copy"), "{local}");
    assert_copy(&local);

    // No answer, or any other refusal (a grant the host does not accept): a retryable error, never the copy, which
    // may hold other notes than the project's.
    for answer in [
        Err("closed".to_string()),
        Ok(json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32001, "message": "grant expired"}}).to_string()),
    ] {
        *host_answer.lock().expect("answer") = answer;
        let unreached = call(&tools, "recall", json!({}));
        assert_eq!(unreached["isError"], true);
        assert!(!text(&unreached).contains("From the copy"), "{unreached}");
    }

    // A write leaves with an operation id.
    *host_answer.lock().expect("answer") =
        Ok(json!({"jsonrpc": "2.0", "id": 1, "result": tool_result(&json!({"kept": "x"}), false)}).to_string());
    call(&tools, "remember", json!({"text": "Use the VPN"}));
    let seen = seen.lock().expect("seen");
    let (name, arguments) = seen.last().expect("the write");
    assert_eq!(name, "remember");
    assert!(arguments["operationId"].is_string(), "{arguments}");
    let remember = tools.iter().find(|tool| tool.name == "remember").expect("remember");
    assert!(remember.input_schema["properties"]["operationId"].is_object());
    // The host may answer from the project's shared memory: its scope, once, and the version an edit or delete names.
    let scopes = remember.input_schema["properties"]["scope"]["enum"]
        .as_array()
        .expect("scopes");
    assert_eq!(
        scopes.iter().filter(|scope| *scope == "project").count(),
        1,
        "{scopes:?}"
    );
    for name in ["edit", "forget"] {
        let tool = tools.iter().find(|tool| tool.name == name).expect("the tool");
        assert_eq!(tool.input_schema["properties"]["version"]["type"], "string", "{name}");
    }
}

#[test]
fn without_the_hosts_socket_recall_reads_the_copy_and_writes_refuse() {
    let tmp = tempfile::tempdir().expect("a folder");
    let session = copy_session(tmp.path());
    let tools = cloud_tools(&session, None);
    let recalled = call(&tools, "recall", json!({}));
    assert!(text(&recalled).contains("From the copy"));
    assert_copy(&recalled);
    let refused = call(&tools, "remember", json!({"text": "x"}));
    assert_eq!(refused["isError"], true);
    // Without the host, nothing is added: each tool keeps the shared schema exactly.
    for definition in nexus_agent_memory::tools::definitions() {
        let tool = tools
            .iter()
            .find(|tool| tool.name == definition["name"])
            .expect("the tool");
        assert_eq!(tool.input_schema, definition["inputSchema"], "{}", tool.name);
    }
}

/// A `recall` read from the copy says so, and still lists its notes.
fn assert_copy(answer: &Value) {
    let found: Value = serde_json::from_str(&text(answer)).expect("json");
    assert_eq!(
        (found["source"].as_str(), found["notice"].as_str()),
        (Some("copy"), Some(FROM_COPY)),
        "{found}"
    );
    assert!(
        found["notes"].as_array().is_some_and(|notes| !notes.is_empty()),
        "{found}"
    );
}

#[test]
fn every_recall_read_from_the_copy_is_marked_and_keeps_its_notes() {
    let tmp = tempfile::tempdir().expect("a folder");
    let session = copy_session(tmp.path());
    let tools = cloud_tools(&session, None);
    let listed: Value = serde_json::from_str(&text(&call(&tools, "recall", json!({})))).expect("json");
    let id = listed["notes"][0]["id"].as_str().expect("an id").to_string();

    // By id: the whole note, its own `source` too, under `note`.
    let by_id = call(&tools, "recall", json!({"id": id}));
    assert_copy_mark(&by_id);
    let found: Value = serde_json::from_str(&text(&by_id)).expect("json");
    assert_eq!(found["note"]["id"], id.as_str());
    assert_eq!(found["note"]["text"], "From the copy");
    assert_eq!(found["note"]["source"]["kind"], "person", "{found}");

    // A search keeps its own fields beside the mark.
    let searched = call(&tools, "recall", json!({"query": "copy"}));
    assert_copy_mark(&searched);
    let found: Value = serde_json::from_str(&text(&searched)).expect("json");
    assert_eq!(
        (found["total"].as_u64(), found["notes"][0]["text"].as_str()),
        (Some(1), Some("From the copy"))
    );

    // An error is not wrapped.
    let refused = call(&tools, "recall", json!({"query": " "}));
    assert_eq!(refused["isError"], true);
    assert!(!text(&refused).contains(FROM_COPY), "{refused}");
}

#[test]
fn a_copy_list_that_left_notes_out_keeps_its_count_beside_the_mark() {
    let tmp = tempfile::tempdir().expect("a folder");
    let app = Store::new(tmp.path().join("app"));
    app.set_enabled(true).expect("memory on");
    app.remember(Scope::Shared, Source::Person, "Shown").expect("a note");
    let mut notes = app
        .cloud_notes(None, nexus_agent_memory::Sharing::Shared)
        .expect("read")
        .expect("memory is on");
    notes.left_out = 3;
    let copy = Store::new(tmp.path().join("copy"));
    copy.install_copy(&notes).expect("the copy");
    let session = Session::on_copy(copy, tmp.path(), "codex".into(), "t1".into());
    let found: Value =
        serde_json::from_str(&text(&call(&cloud_tools(&session, None), "recall", json!({})))).expect("json");
    assert_eq!(
        (found["leftOut"].as_u64(), found["source"].as_str()),
        (Some(3), Some("copy")),
        "{found}"
    );
}

#[test]
fn a_desktop_sessions_recall_carries_no_copy_mark() {
    let tmp = tempfile::tempdir().expect("a folder");
    let store = Store::new(tmp.path().join("own"));
    store.set_enabled(true).expect("memory on");
    store.remember(Scope::Shared, Source::Person, "Mine").expect("a note");
    let session = Session::with_store(
        store,
        tmp.path(),
        Some("codex".into()),
        Some("t1".into()),
        Some("shared"),
    )
    .expect("memory is on");
    let found: Value = serde_json::from_str(&text(&call(&local_tools(&session), "recall", json!({})))).expect("json");
    assert!(
        found.get("source").is_none() && found.get("notice").is_none(),
        "{found}"
    );
}

/// The mark alone: `"source": "copy"` and the notice.
fn assert_copy_mark(answer: &Value) {
    let found: Value = serde_json::from_str(&text(answer)).expect("json");
    assert_eq!(
        (found["source"].as_str(), found["notice"].as_str()),
        (Some("copy"), Some(FROM_COPY)),
        "{found}"
    );
}

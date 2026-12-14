use super::*;

#[test]
fn refuses_to_dispatch_if_a_managed_configuration_enables_tools() {
    let mut flags = serde_json::Map::new();
    for name in DISABLED_FEATURES {
        flags.insert((*name).into(), json!(false));
    }
    let mut config = json!({
        "features": flags, "model_provider": "openai", "web_search": "disabled",
        "chatgpt_base_url": "https://chatgpt.com/backend-api/",
        "project_doc_max_bytes": 0, "mcp_servers": {}
    });
    assert!(isolated(&config));
    config["features"]["shell_tool"] = true.into();
    assert!(!isolated(&config));
    config["features"]["shell_tool"] = false.into();
    config["mcp_servers"] = json!({ "browser": { "enabled": true } });
    assert!(!isolated(&config));
}

#[cfg(unix)]
#[tokio::test]
async fn sends_code_only_to_an_ephemeral_chatgpt_thread() {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("fake-codex");
    let dispatched = folder.path().join("turn-started");
    let features = DISABLED_FEATURES
        .iter()
        .map(|name| ((*name).to_owned(), json!(false)))
        .collect::<serde_json::Map<_, _>>();
    let config = json!({
        "id": 2, "result": { "config": {
            "features": features, "model_provider": "openai", "web_search": "disabled",
            "chatgpt_base_url": "https://chatgpt.com/backend-api/",
            "project_doc_max_bytes": 0, "mcp_servers": {}
        }}
    });
    process::write_fake_script(
        &program,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
    *'"method":"config/read"'*) printf '%s\n' "$EDITOR_TEST_CONFIG" ;;
    *'"id":3,'*'"method":"account/read"'*) printf '%s\n' '{"id":3,"result":{"account":{"type":"chatgpt"}}}' ;;
    *'"method":"thread/start"'*) printf '%s\n' '{"id":4,"result":{"thread":{"id":"our-thread","ephemeral":true},"modelProvider":"openai","model":"gpt-6-luna","approvalPolicy":"never","sandbox":{"type":"readOnly","networkAccess":false},"instructionSources":[]}}' ;;
    *'"id":5,'*'"method":"account/read"'*) printf '{"id":5,"result":{"account":{"type":"%s"}}}\n' "$EDITOR_TEST_ACCOUNT" ;;
    *'"method":"turn/start"'*)
      printf '%s' "$line" > "$EDITOR_TEST_DISPATCHED"
      printf '%s\n' '{"method":"item/completed","params":{"threadId":"other-thread","item":{"type":"agentMessage","text":"irrelevant"}}}'
      printf '%s\n' '{"method":"item/completed","params":{"threadId":"our-thread","item":{"type":"agentMessage","text":"{\"insert\":\"candidate\"}"}}}'
      printf '%s\n' '{"method":"turn/completed","params":{"threadId":"our-thread","turn":{"status":"completed"}}}'
      ;;
  esac
done
"#,
    );
    let client = |mode: &str| Client {
        program: program.clone(),
        environment: Arc::new(HashMap::from([
            ("EDITOR_TEST_CONFIG".into(), config.to_string()),
            ("EDITOR_TEST_ACCOUNT".into(), mode.into()),
            (
                "EDITOR_TEST_DISPATCHED".into(),
                dispatched.to_string_lossy().into_owned(),
            ),
        ])),
    };
    let prompt = r#"{"language":"rust","prefix":"let demo = ","suffix":";"}"#;
    assert_eq!(
        client("apiKey").complete(prompt.into(), Arc::new(|| true)).await,
        Err(Problem::Auth)
    );
    assert!(!dispatched.exists());
    assert_eq!(
        client("chatgpt").complete(prompt.into(), Arc::new(|| true)).await,
        Ok(Some(r#"{"insert":"candidate"}"#.into())),
    );
    let request: Value = serde_json::from_str(&std::fs::read_to_string(dispatched).unwrap()).unwrap();
    assert_eq!(request["params"]["input"][0]["text"], prompt);
    assert_eq!(request["params"]["outputSchema"]["additionalProperties"], false);
}

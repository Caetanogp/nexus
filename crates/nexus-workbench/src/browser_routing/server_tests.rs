use super::*;

#[test]
fn page_tools_name_a_tab_or_use_the_tab_on_screen() {
    assert_eq!(route("browser_read", &json!({})).expect("read"), ("read", None));
    assert_eq!(
        route("browser_click", &json!({"selector":"#go","tab":"t2"})).expect("click"),
        ("click", Some("t2".into()))
    );
    assert_eq!(
        route("browser_console", &json!({"tab":"t1"})).expect("console").0,
        "info"
    );
    for tab in [json!(""), json!(3), json!("x".repeat(65))] {
        assert!(route("browser_read", &json!({"tab":tab})).is_err());
    }
    assert!(route("browser_tabs", &json!({})).is_err());
    let tools = tool_definitions();
    let tools = tools.as_array().expect("tools");
    let names: Vec<&str> = tools.iter().filter_map(|tool| tool["name"].as_str()).collect();
    assert!(names.contains(&"browser_tabs") && names.contains(&"browser_new_tab"));
    for tool in tools {
        let name = tool["name"].as_str().expect("name");
        if route(name, &json!({})).is_ok() {
            assert_eq!(tool["inputSchema"]["properties"]["tab"]["type"], "string", "{name}");
        }
    }
    assert!(moves("navigate") && moves("reload") && !moves("read"));
}

#[tokio::test]
async fn answers_the_protocol_and_shows_a_screenshot_as_an_image() {
    let init = handle(
        &json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        "1.0",
        |_, _| async { Ok(json!(null)) },
    )
    .await
    .expect("an answer");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], NAME);
    let list = handle(&json!({"id":2,"method":"tools/list"}), "1.0", |_, _| async {
        Ok(json!(null))
    })
    .await
    .expect("an answer");
    assert_eq!(list["result"]["tools"].as_array().map(Vec::len), Some(12));
    let shot = handle(
        &json!({"id":3,"method":"tools/call","params":{"name":"browser_screenshot","arguments":{}}}),
        "1.0",
        |_, _| async { Ok(json!({"mediaType":"image/png","data":"AAAA","name":"preview.png"})) },
    )
    .await
    .expect("an answer");
    assert_eq!(shot["result"]["content"][0]["type"], "image");
    assert_eq!(shot["result"]["content"][0]["mimeType"], "image/png");
    assert_eq!(shot["result"]["content"].as_array().map(Vec::len), Some(1));
    let tabbed = handle(
        &json!({"id":3,"method":"tools/call","params":{"name":"browser_screenshot","arguments":{}}}),
        "1.0",
        |_, _| async { Ok(json!({"mediaType":"image/png","data":"AAAA","tab":"tab-a-1"})) },
    )
    .await
    .expect("an answer");
    assert_eq!(tabbed["result"]["content"][0]["type"], "image");
    assert_eq!(
        tabbed["result"]["content"][1],
        json!({"type":"text","text":"{\"tab\":\"tab-a-1\"}"})
    );
    let failed = handle(
        &json!({"id":4,"method":"tools/call","params":{"name":"browser_read","arguments":{}}}),
        "1.0",
        |name, _| async move { Err(format!("no {name}")) },
    )
    .await
    .expect("an answer");
    assert_eq!(failed["result"]["isError"], true);
    assert!(
        failed["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("no browser_read"))
    );
    // A bypass is answered here, without the browser; a bad one is refused.
    async fn bypass(arguments: Value) -> Option<Value> {
        let message = json!({"id":5,"method":"tools/call","params":{"name":"browser_bypass","arguments":arguments}});
        handle(&message, "1.0", |_, _| async {
            Err("the browser was called".to_string())
        })
        .await
    }
    let recorded = bypass(json!({"capability":"network log","reason":"The step reads the failed request's headers."}))
        .await
        .expect("an answer");
    assert_eq!(recorded["result"]["isError"], false);
    let refused = bypass(json!({"capability":"network log"})).await.expect("an answer");
    assert_eq!(refused["result"]["isError"], true);
    assert!(
        handle(&json!({"method":"notifications/initialized"}), "1.0", |_, _| async {
            Ok(json!(null))
        })
        .await
        .is_none()
    );
    let unknown = handle(&json!({"id":5,"method":"resources/list"}), "1.0", |_, _| async {
        Ok(json!(null))
    })
    .await
    .expect("an answer");
    assert_eq!(unknown["error"]["code"], -32601);
}

#[test]
fn a_scripts_answer_is_its_value_or_its_error() {
    let ok = json!({"result":{"type":"string","value":"{\"value\":{\"title\":\"Two\"}}"}});
    assert_eq!(script_answer(&ok), Ok(json!({"title":"Two"})));
    let thrown = json!({"result":{"type":"string","value":"{\"error\":\"Error: Element not found\"}"}});
    assert_eq!(script_answer(&thrown), Err("Error: Element not found".into()));
    let broken = json!({"exceptionDetails":{"text":"Uncaught SyntaxError"}});
    assert_eq!(script_answer(&broken), Err("Uncaught SyntaxError".into()));
    let large = json!({"result":{"value":"x".repeat(ANSWER_BYTES + 1)}});
    assert_eq!(script_answer(&large), Err("The browser response is too large.".into()));
    let wrapped = script("window.__nxPreview = {};", "window.__nxPreview.read()");
    assert!(wrapped.contains("window.__nxPreview = {};") && wrapped.contains("window.__nxPreview.read()"));
}

use super::*;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use crate::mcp::{handle, tools};

/// A docs host on loopback that answers each request with `answer(path)`, and reports each request line it got.
fn docs_host(answer: fn(&str) -> (u16, String)) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    let (seen, requests) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut first = String::new();
            reader.read_line(&mut first).expect("request line");
            let mut headers = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("header");
                if line.trim().is_empty() {
                    break;
                }
                headers.push(line.trim().to_ascii_lowercase());
            }
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let _ = seen.send(format!("{path} {}", headers.join("|")));
            let (status, body) = answer(&path);
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: text/markdown\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (base, requests)
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().expect("text")
}

#[test]
fn paths_and_docs_urls_become_markdown_pages_on_the_base() {
    let base = "https://nexus.inc";
    for (input, page) in [
        ("/docs/sessions", "https://nexus.inc/docs/sessions.md"),
        ("docs/sessions/", "https://nexus.inc/docs/sessions.md"),
        ("/docs/sessions.md", "https://nexus.inc/docs/sessions.md"),
        (
            "https://nexus.inc/docs/sessions#where-sessions-run",
            "https://nexus.inc/docs/sessions.md",
        ),
        (
            "https://www.nexus.inc/blog/launch?ref=x",
            "https://nexus.inc/blog/launch.md",
        ),
        ("nexus.inc/docs", "https://nexus.inc/docs.md"),
        ("/llm-info", "https://nexus.inc/llm-info"),
        ("/llms.txt", "https://nexus.inc/llms.txt"),
        ("https://nexus.inc/", "https://nexus.inc/llms.txt"),
        ("/docs/../../etc/passwd", "https://nexus.inc/etc/passwd"),
    ] {
        assert_eq!(page_url(base, input).as_deref(), Ok(page), "{input}");
    }
    // A test host reads the same pages, whichever docs host the URL names.
    assert_eq!(
        page_url("http://127.0.0.1:9", "https://nexus.inc/docs/x").as_deref(),
        Ok("http://127.0.0.1:9/docs/x.md")
    );
}

#[test]
fn any_other_host_is_refused() {
    for input in [
        "https://example.com/docs/sessions",
        "https://nexus.inc.example.com/docs",
        "http://169.254.169.254/latest/meta-data",
        "file:///etc/passwd",
        "//example.com/docs",
        "https://localhost:9/docs",
    ] {
        let refusal = page_url("https://nexus.inc", input).expect_err(input);
        assert!(refusal.contains("reads only the Nexus docs"), "{input}: {refusal}");
        let result = call_at("https://nexus.inc", READ_NAME, &json!({ "url": input })).expect("ours");
        assert_eq!(result["isError"], true, "{input}");
    }
}

#[test]
fn both_tools_are_listed_read_only_with_their_schemas() {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let answer = handle(&tools(), "0", &message, &|_, _, _, _| Ok(json!({}))).expect("an answer");
    let all = answer["result"]["tools"].as_array().expect("tools");
    for (name, required) in [(SEARCH_NAME, "query"), (READ_NAME, "url")] {
        let tool = all.iter().find(|t| t["name"] == name).expect(name);
        assert_eq!(tool["inputSchema"]["required"], json!([required]));
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["openWorldHint"], true);
    }
}

#[test]
fn a_search_sends_the_query_and_limit_with_no_credential_and_returns_the_markdown() {
    let (base, requests) = docs_host(|_| (200, "- [Sessions](https://nexus.inc/docs/sessions)".into()));
    let result = call_at(&base, SEARCH_NAME, &json!({ "query": "cloud machine", "limit": 99 })).expect("ours");
    assert_eq!(result.get("isError"), None);
    assert_eq!(text(&result), "- [Sessions](https://nexus.inc/docs/sessions)");
    let request = requests.recv().expect("a request");
    assert!(
        request.starts_with("/api/docs/search?q=cloud+machine&limit=25 "),
        "{request}"
    );
    assert!(
        !request.contains("authorization") && !request.contains("x-api-key"),
        "{request}"
    );
    assert!(request.contains("user-agent: nexus-docs-tools/"), "{request}");
}

#[test]
fn a_missing_search_or_a_dead_host_points_at_the_index() {
    let (base, _requests) = docs_host(|_| (404, "Not Found".into()));
    let dead = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        format!("http://{}", listener.local_addr().expect("addr"))
    };
    for base in [base, dead] {
        let result = call_at(&base, SEARCH_NAME, &json!({ "query": "pricing" })).expect("ours");
        assert_eq!(result.get("isError"), None, "{base}");
        let text = text(&result);
        assert!(
            text.contains(&format!("{base}/llms.txt")) && text.contains(READ_NAME),
            "{text}"
        );
    }
    let result = call_at("http://127.0.0.1:9", SEARCH_NAME, &json!({ "query": " " })).expect("ours");
    assert_eq!(result["isError"], true);
}

#[test]
fn a_page_is_read_and_a_long_one_is_cut_with_a_note() {
    let (base, requests) = docs_host(|path| match path {
        "/docs/sessions.md" => (200, "# Sessions".into()),
        "/docs/long.md" => (200, "a".repeat(MAX_CHARS + 10)),
        _ => (404, String::new()),
    });
    let read = |url: &str| call_at(&base, READ_NAME, &json!({ "url": url })).expect("ours");
    assert_eq!(text(&read("https://nexus.inc/docs/sessions")), "# Sessions");
    assert!(requests.recv().expect("a request").starts_with("/docs/sessions.md "));
    let long = read("/docs/long");
    let note = text(&long)
        .strip_prefix(&"a".repeat(MAX_CHARS))
        .expect("the first part");
    assert!(note.contains("Cut at 60000 of 60010 characters"), "{note}");
    let missing = read("/docs/nope");
    assert_eq!(missing.get("isError"), None);
    assert!(text(&missing).contains("llms.txt"));
}

#[test]
fn another_name_is_not_a_docs_tool() {
    assert_eq!(call_at("https://nexus.inc", "ask", &json!({})), None);
}

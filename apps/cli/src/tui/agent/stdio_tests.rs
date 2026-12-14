use std::io::{Read, Write as _};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

use super::*;

/// Lines the test writes, as the agent's stdin.
struct Input {
    lines: Receiver<String>,
    pending: Vec<u8>,
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.lines.recv() {
                Ok(line) => self.pending = format!("{line}\n").into_bytes(),
                Err(_) => return Ok(0),
            }
        }
        let n = buffer.len().min(self.pending.len());
        buffer[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

/// The agent's stdout, line by line, for the test to read.
struct Output(Sender<String>, Vec<u8>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.1.extend_from_slice(bytes);
        while let Some(at) = self.1.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.1.drain(..=at).collect();
            let _ = self.0.send(String::from_utf8_lossy(&line).trim().to_string());
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A fake Gateway: `/v1/chat/completions` streams a scripted agent (an edit, a command, then an answer), each
/// step costing $0.001; `/v1/spend` answers a budget.
fn gateway() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    format!("http://{address}")
}

fn answer(mut stream: std::net::TcpStream) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 8192];
    let (head, body) = loop {
        let Ok(n) = stream.read(&mut buffer) else { return };
        if n == 0 {
            return;
        }
        request.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&request).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|line| {
                    line.to_lowercase()
                        .strip_prefix("content-length:")
                        .map(|n| n.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0usize);
            if request.len() >= end + 4 + length {
                break (text[..end].to_string(), text[end + 4..].to_string());
            }
        }
    };
    if head.starts_with("GET /v1/spend") {
        let body = r#"{"remainingUsd":4,"budgetUsd":5}"#;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        return;
    }
    let parsed: Value = serde_json::from_str(&body).expect("request JSON");
    let messages = parsed["messages"].as_array().expect("messages");
    if messages.iter().any(|message| {
        message["role"] == "assistant"
            && !message["content"].is_string()
            && message["tool_calls"].as_array().is_none_or(|calls| calls.is_empty())
    }) {
        let body = json!({ "error": {
            "code": "invalid_request",
            "message": "an assistant message needs string content, tool_calls, or both",
        } });
        let _ = write!(
            stream,
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{body}"
        );
        return;
    }
    let step = body.matches(r#""role":"tool""#).count();
    if parsed["model"] == "test/limited-output" && parsed["max_tokens"].as_i64().unwrap_or(0) > 4096 {
        let body = json!({ "error": {
            "code": "output_over_limit", "message": "max_tokens may be at most 4096",
            "nexus": { "field": "max_tokens", "limit": 4096 },
        } });
        let _ = write!(
            stream,
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{body}"
        );
        return;
    }
    let chunk = |delta: Value, finish: Option<&str>| {
        let mut chunk =
            json!({ "model": "test/model", "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
        if finish.is_some() {
            chunk["nexus"] = json!({ "cost_usd": 0.001 });
        }
        format!("data: {chunk}\n\n")
    };
    let call = |name: &str, arguments: Value| {
        json!({ "tool_calls": [{ "index": 0, "id": format!("call_{step}"), "type": "function",
            "function": { "name": name, "arguments": arguments.to_string() } }] })
    };
    let subagent = body.contains("You are a subagent");
    let memory_tool = parsed["model"]
        .as_str()
        .and_then(|model| model.strip_prefix("test/memory/"));
    let mut events = match step {
        0 if let Some(tool) = memory_tool => {
            let id = &messages.last().expect("tool prompt")["content"];
            let args = match tool {
                "remember" => json!({"text": "A scripted note."}),
                "edit" => json!({"id": id, "text": "An edited note."}),
                "forget" => json!({"id": id}),
                _ => panic!("unexpected memory tool {tool}"),
            };
            chunk(call(tool, args), None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if memory_tool.is_some() => chunk(json!({"content": "Done."}), Some("stop")),
        0 if parsed["model"] == "test/memory" => {
            chunk(call("remember", json!({ "text": "A scripted note." })), None) + &chunk(json!({}), Some("tool_calls"))
        }
        1 if parsed["model"] == "test/memory" => {
            chunk(call("recall", json!({ "query": "scripted" })), None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if parsed["model"] == "test/memory" => chunk(json!({ "content": "Done." }), Some("stop")),
        0 if matches!(
            parsed["model"].as_str(),
            Some("test/empty-arguments" | "test/whitespace-arguments")
        ) =>
        {
            let mut delta = call("list_dir", json!({}));
            delta["tool_calls"][0]["function"]["arguments"] = json!(if parsed["model"] == "test/empty-arguments" {
                ""
            } else {
                " \n\t"
            });
            chunk(delta, None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if matches!(
            parsed["model"].as_str(),
            Some("test/empty-arguments" | "test/whitespace-arguments")
        ) =>
        {
            chunk(json!({ "content": "Listed." }), Some("stop"))
        }
        _ if parsed["model"] == "test/missing-finish" => chunk(
            call("write_file", json!({ "path": "first.txt", "content": "Do not write." })),
            None,
        ),
        0 if parsed["model"] == "test/limited-output" => {
            let mut delta = call("write_file", json!({}));
            delta["tool_calls"][0]["function"]["arguments"] = json!("");
            let mut events = chunk(delta, None);
            let arguments = json!({ "path": "large.txt", "content": "A complete line.\n".repeat(400) }).to_string();
            let enough = parsed["max_tokens"].as_i64().unwrap_or(1024) >= 4096;
            let arguments = if enough { &arguments } else { &arguments[..20] };
            for fragment in arguments.as_bytes().chunks(37) {
                events += &chunk(
                    json!({ "tool_calls": [{ "index": 0, "function": {
                    "arguments": String::from_utf8_lossy(fragment),
                } }] }),
                    None,
                );
            }
            events + &chunk(json!({}), Some(if enough { "tool_calls" } else { "length" }))
        }
        _ if parsed["model"] == "test/limited-output" => chunk(json!({ "content": "Written." }), Some("stop")),
        _ if matches!(
            parsed["model"].as_str(),
            Some("test/truncated" | "test/invalid-arguments" | "test/not-an-object")
        ) =>
        {
            // Even the complete first call must not run when the second call is incomplete.
            let mut delta = call("write_file", json!({ "path": "first.txt", "content": "Do not write." }));
            let arguments = if parsed["model"] == "test/not-an-object" {
                "[]"
            } else {
                r#"{"path":"second.txt""#
            };
            delta["tool_calls"].as_array_mut().expect("calls").push(json!({
                "index": 1, "id": "second", "type": "function",
                "function": { "name": "write_file", "arguments": arguments },
            }));
            chunk(delta, None)
                + &chunk(
                    json!({}),
                    Some(if parsed["model"] == "test/truncated" {
                        "length"
                    } else {
                        "tool_calls"
                    }),
                )
        }
        _ if parsed["model"] == "test/truncated-text" => chunk(json!({ "content": "Partial answer." }), Some("length")),
        _ if parsed["model"] == "test/empty" => chunk(json!({}), Some("stop")),
        _ if parsed["model"] == "test/whitespace" => {
            chunk(json!({ "content": " \n\t" }), None) + &chunk(json!({}), Some("stop"))
        }
        0 if parsed["model"] == "test/empty-after-tools" => {
            chunk(call("read_file", json!({ "path": "hello.py" })), None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if parsed["model"] == "test/empty-after-tools" => chunk(json!({}), Some("stop")),
        _ if parsed["model"] == "test/recovered" => {
            chunk(json!({ "content": "Recovered." }), None) + &chunk(json!({}), Some("stop"))
        }
        // "test/docs": the agent reads a topic of its knowledge base, then answers.
        0 if parsed["model"] == "test/docs" => {
            chunk(call("nexus_docs", json!({ "topic": "pages" })), None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if parsed["model"] == "test/docs" => {
            chunk(json!({ "content": "A page is a file." }), None) + &chunk(json!({}), Some("stop"))
        }
        // "delegate": the lead hands the reading to a subagent, which reads and reports.
        0 if body.contains("delegate") && !subagent => {
            chunk(
                call(
                    "agent",
                    json!({ "description": "Read hello", "prompt": "Read hello.py and say what it prints." }),
                ),
                None,
            ) + &chunk(json!({}), Some("tool_calls"))
        }
        0 if subagent => {
            chunk(call("read_file", json!({ "path": "hello.py" })), None) + &chunk(json!({}), Some("tool_calls"))
        }
        _ if subagent => chunk(json!({ "content": "hello.py prints hi." }), None) + &chunk(json!({}), Some("stop")),
        _ if body.contains("delegate") => {
            chunk(json!({ "content": "The subagent says hi." }), None) + &chunk(json!({}), Some("stop"))
        }
        0 => {
            chunk(
                call(
                    "edit_file",
                    json!({ "path": "hello.py", "old_string": "hi", "new_string": "hello" }),
                ),
                None,
            ) + &chunk(json!({}), Some("tool_calls"))
        }
        1 => {
            chunk(call("run_command", json!({ "command": "cat hello.py" })), None)
                + &chunk(json!({}), Some("tool_calls"))
        }
        _ => chunk(json!({ "content": "Done." }), None) + &chunk(json!({}), Some("stop")),
    };
    if parsed["model"] != "test/missing-finish" {
        events += "data: [DONE]\n\n";
    }
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{events}"
    );
}

struct Run {
    lines: Sender<String>,
    out: Receiver<String>,
}

impl Run {
    fn start(url: &str, workspace: &Path, session: Option<Session>) -> Run {
        Self::with_memory(url, workspace, session, None)
    }

    fn with_memory(
        url: &str,
        workspace: &Path,
        session: Option<Session>,
        memory: Option<Arc<nexus_agent_memory::tools::Session>>,
    ) -> Run {
        let (lines, input) = mpsc::channel();
        let (sender, out) = mpsc::channel();
        let gateway = Gateway {
            url: url.into(),
            api_key: "k".into(),
            model: None,
            team: None,
        };
        let workspace = workspace.to_path_buf();
        std::thread::spawn(move || {
            let input = std::io::BufReader::new(Input {
                lines: input,
                pending: Vec::new(),
            });
            let _ = serve(
                gateway,
                "nexus/auto".into(),
                workspace,
                Host::Desktop,
                memory,
                session,
                None,
                input,
                Output(sender, Vec::new()),
            );
        });
        Run { lines, out }
    }

    fn send(&self, line: Value) {
        let _ = self.lines.send(line.to_string());
    }

    /// The next line of the given type (others are kept in `seen`).
    fn next(&self, kind: &str, seen: &mut Vec<Value>) -> Value {
        loop {
            match self.out.recv_timeout(Duration::from_secs(10)) {
                Ok(line) => {
                    let value: Value = serde_json::from_str(&line).expect("a JSON line");
                    seen.push(value.clone());
                    if value["type"] == kind {
                        return value;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("no {kind} line; saw {seen:#?}"),
                Err(RecvTimeoutError::Disconnected) => panic!("the agent ended before {kind}; saw {seen:#?}"),
            }
        }
    }
}

#[test]
fn a_program_drives_a_turn_and_its_approvals() {
    let workspace = std::env::temp_dir().join(format!("nexus-stdio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
    let workspace = std::fs::canonicalize(&workspace).expect("real path");
    let config = workspace.join("config.json");
    let url = gateway();
    let run = Run::start(&url, &workspace, open(&config, "s1", false, None).ok());
    let mut seen = Vec::new();
    let ready = run.next("ready", &mut seen);
    assert_eq!(
        (
            ready["messages"].as_u64(),
            ready["session"].as_str(),
            &ready["protocol"]
        ),
        (Some(0), Some("s1"), &json!(PROTOCOL))
    );

    run.send(json!({ "type": "prompt", "text": "say hello" }));
    let ask = run.next("approve", &mut seen);
    assert_eq!(ask["ask"]["kind"], "edit");
    run.send(json!({ "type": "decide", "decision": "allow" }));
    let edit = run.next("tool", &mut seen);
    assert_eq!(
        (edit["tool"]["kind"].as_str(), edit["tool"]["path"].as_str()),
        (Some("edit"), Some("hello.py"))
    );
    let ask = run.next("approve", &mut seen);
    assert_eq!(ask["ask"]["command"], "cat hello.py");
    run.send(json!({ "type": "decide", "decision": "allow" }));
    let ran = run.next("tool", &mut seen);
    assert_eq!(ran["tool"]["output"], "print(\"hello\")\n");
    assert_eq!(run.next("delta", &mut seen)["text"], "Done.");
    let done = run.next("done", &mut seen);
    assert_eq!(
        (done["steps"].as_u64(), done["stopped"].as_bool()),
        (Some(3), Some(false))
    );
    assert!(
        (done["cost_usd"].as_f64().unwrap_or(0.0) - 0.003).abs() < 1e-9,
        "{done}"
    );
    assert_eq!(done["messages"], 6, "prompt, 3 answers, 2 tool results");
    assert_eq!(seen.iter().filter(|line| line["type"] == "spent").count(), 3);
    drop(run);

    // The same session goes on where it was.
    let again = Run::start(&url, &workspace, open(&config, "s1", false, None).ok());
    let mut seen = Vec::new();
    assert_eq!(again.next("ready", &mut seen)["messages"], 6);
    drop(again);

    // A fork copies it under a new id and leaves it as it is; a rewind cuts the fork back.
    let fork = open(&config, "s1", true, None).expect("a fork");
    assert!(fork.id.starts_with("fork-") && fork.history.len() == 6, "{fork:?}");
    let cut = open(&config, &fork.id, false, Some(1)).expect("a rewind");
    assert_eq!(cut.history.len(), 1);
    assert_eq!(
        open(&config, &fork.id, false, None).map(|s| s.history.len()),
        Ok(1),
        "the cut is saved"
    );
    assert_eq!(
        open(&config, "s1", false, None).map(|s| s.history.len()),
        Ok(6),
        "the source is unchanged"
    );
    assert_eq!(open(&config, "s1", false, Some(99)).map(|s| s.history.len()), Ok(6));
    let _ = std::fs::remove_dir_all(workspace);
}

/// The handshake is the line the desktop's tests read (`tests/fixtures/agent-handshake.json`), with this version.
#[test]
fn the_handshake_is_the_fixtures_line() {
    let mut fixture: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/agent-handshake.json")).expect("JSON");
    fixture["version"] = json!(crate::VERSION);
    assert_eq!(handshake(), fixture);
}

#[test]
fn auto_runs_without_asking_and_bad_lines_say_so() {
    let workspace = std::env::temp_dir().join(format!("nexus-stdio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
    let workspace = std::fs::canonicalize(&workspace).expect("real path");
    let run = Run::start(&gateway(), &workspace, None);
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    let _ = run.lines.send("not json".into());
    assert_eq!(run.next("error", &mut seen)["message"], "a line is one JSON object");
    run.send(json!({ "type": "approvals", "level": "auto" }));
    run.send(json!({ "type": "prompt", "text": "go" }));
    run.next("done", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "approve"), "{seen:#?}");
    assert_eq!(
        std::fs::read_to_string(workspace.join("hello.py")).unwrap_or_default(),
        "print(\"hello\")\n"
    );
    assert!(session_file(Path::new("/x/config.json"), "../escape").is_err());
    let _ = std::fs::remove_dir_all(workspace);
}

/// Plan only: the edit and the command are refused without a question, and the file stays as it was.
#[test]
fn read_only_refuses_edits_and_commands_without_asking() {
    let workspace = std::env::temp_dir().join(format!("nexus-stdio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
    let workspace = std::fs::canonicalize(&workspace).expect("real path");
    let run = Run::start(&gateway(), &workspace, None);
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    run.send(json!({ "type": "approvals", "level": "read-only" }));
    run.send(json!({ "type": "prompt", "text": "go" }));
    run.next("done", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "approve"), "{seen:#?}");
    let refused: Vec<_> = seen
        .iter()
        .filter(|line| line["type"] == "tool")
        .map(|line| (line["tool"]["what"].as_str(), line["tool"]["error"].as_str()))
        .collect();
    assert_eq!(
        refused,
        [
            (Some("edit hello.py"), Some("declined")),
            (Some("run cat hello.py"), Some("declined"))
        ]
    );
    assert_eq!(
        std::fs::read_to_string(workspace.join("hello.py")).unwrap_or_default(),
        "print(\"hi\")\n"
    );
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn plan_refuses_remember_and_runs_recall_without_asking() {
    let fixture = super::super::memory::tests::Fixture::new();
    fixture.store.set_enabled(true).expect("enabled store");
    let memory = fixture.load("shared", false).map(Arc::new);
    assert!(memory.is_some());
    let run = Run::with_memory(&gateway(), fixture.workspace(), None, memory);
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    run.send(json!({ "type": "approvals", "level": "read-only" }));
    run.send(json!({ "type": "prompt", "text": "Save a note.", "model": "test/memory" }));
    // An answer sent before any approval request must not authorize a Plan-mode write.
    run.send(json!({ "type": "decide", "decision": "allow" }));
    run.next("done", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "approve"), "{seen:#?}");
    let tools: Vec<_> = seen.iter().filter(|line| line["type"] == "tool").collect();
    assert_eq!(tools[0]["tool"]["what"], "call remember");
    assert_eq!(tools[0]["tool"]["error"], "declined");
    assert_eq!(tools[1]["tool"]["name"], "recall");
    assert_eq!(tools[1]["tool"]["error"], false);
    let output: Value =
        serde_json::from_str(tools[1]["tool"]["output"].as_str().expect("recall output")).expect("recall JSON");
    assert_eq!(output["total"], 0);
}

fn memory_run(fixture: &super::super::memory::tests::Fixture) -> Run {
    fixture.store.set_enabled(true).expect("enabled store");
    let session = fixture.load("shared", false).expect("memory session");
    Run::with_memory(&gateway(), fixture.workspace(), None, Some(Arc::new(session)))
}

fn memory_prompt(run: &Run, tool: &str, id: &str) {
    run.send(json!({"type": "prompt", "text": id, "model": format!("test/memory/{tool}")}));
}

fn change_approvals(run: &Run, level: &str) {
    run.send(json!({"type": "approvals", "level": level}));
}

#[test]
fn all_memory_writes_follow_stdio_approval_levels() {
    use nexus_agent_memory::{Scope, Source};

    for (level, asks, writes) in [
        ("ask", true, true),
        ("auto-edit", true, true),
        ("auto", false, true),
        ("read-only", false, false),
    ] {
        let fixture = super::super::memory::tests::Fixture::new();
        let run = memory_run(&fixture);
        let seed = fixture
            .store
            .remember(Scope::Shared, Source::Person, "A seed note.")
            .expect("seed note");
        let id = seed.id.to_string();
        let mut seen = Vec::new();
        run.next("ready", &mut seen);
        change_approvals(&run, level);
        for tool in ["remember", "edit", "forget"] {
            seen.clear();
            memory_prompt(&run, tool, &id);
            if asks {
                assert_eq!(run.next("approve", &mut seen)["ask"]["name"], tool);
                run.send(json!({"type": "decide", "decision": "allow"}));
            }
            let action = run.next("tool", &mut seen);
            run.next("done", &mut seen);
            assert_eq!(
                seen.iter().any(|line| line["type"] == "approve"),
                asks,
                "{level} {tool}"
            );
            if writes {
                assert_eq!(action["tool"]["name"], tool);
                assert_eq!(action["tool"]["error"], false);
            } else {
                assert_eq!(action["tool"]["what"], format!("call {tool}"));
                assert_eq!(action["tool"]["error"], "declined");
            }
            run.send(json!({"type": "reset"}));
        }
    }
}

#[test]
fn changing_stdio_approvals_clears_always_for_memory_writes() {
    for level in ["ask", "auto-edit"] {
        let fixture = super::super::memory::tests::Fixture::new();
        let run = memory_run(&fixture);
        let mut seen = Vec::new();
        run.next("ready", &mut seen);
        memory_prompt(&run, "remember", "Save a note.");
        assert_eq!(run.next("approve", &mut seen)["ask"]["name"], "remember");
        run.send(json!({"type": "decide", "decision": "always"}));
        assert_eq!(run.next("tool", &mut seen)["tool"]["error"], false);
        run.next("done", &mut seen);

        run.send(json!({"type": "reset"}));
        change_approvals(&run, level);
        memory_prompt(&run, "remember", "Save another note.");
        assert_eq!(run.next("approve", &mut seen)["ask"]["name"], "remember", "{level}");
        run.send(json!({"type": "decide", "decision": "deny"}));
        run.next("done", &mut seen);
    }
}

#[test]
fn switching_to_plan_denies_a_pending_memory_write() {
    let fixture = super::super::memory::tests::Fixture::new();
    let run = memory_run(&fixture);
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    memory_prompt(&run, "remember", "Save a note.");
    assert_eq!(run.next("approve", &mut seen)["ask"]["name"], "remember");
    change_approvals(&run, "read-only");
    run.send(json!({"type": "decide", "decision": "allow"}));
    let action = run.next("tool", &mut seen);
    assert_eq!(action["tool"]["what"], "call remember");
    assert_eq!(action["tool"]["error"], "declined");
    run.next("done", &mut seen);
}

#[test]
fn a_large_fragmented_write_uses_the_gateways_output_allowance() {
    let workspace = std::env::temp_dir().join(format!("nexus-large-write-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    let config = workspace.join("config.json");
    let run = Run::start(&gateway(), &workspace, open(&config, "large", false, None).ok());
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    run.send(json!({ "type": "prompt", "text": "Write a large file.", "model": "test/limited-output" }));
    let ask = run.next("approve", &mut seen);
    assert_eq!(ask["ask"]["path"], "large.txt");
    run.send(json!({ "type": "decide", "decision": "allow" }));
    run.next("budget", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "error"), "{seen:#?}");
    assert_eq!(seen.iter().filter(|line| line["type"] == "tool").count(), 1);
    let done = seen.iter().find(|line| line["type"] == "done").expect("done");
    assert_eq!(done["steps"], 2, "a refused allowance uses no inference step");
    assert!((done["cost_usd"].as_f64().unwrap_or_default() - 0.002).abs() < 1e-9);
    assert_eq!(
        std::fs::read_to_string(workspace.join("large.txt")).expect("file"),
        "A complete line.\n".repeat(400)
    );
    let saved = open(&config, "large", false, None).expect("saved session");
    assert_eq!(saved.history.len(), 4, "prompt, call, result, answer");
    drop(run);
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn a_completed_zero_argument_call_accepts_empty_arguments_and_saves_an_object() {
    for model in ["test/empty-arguments", "test/whitespace-arguments"] {
        let workspace = std::env::temp_dir().join(format!("nexus-empty-arguments-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
        let config = workspace.join("config.json");
        let run = Run::start(
            &gateway(),
            &workspace,
            open(&config, "empty-arguments", false, None).ok(),
        );
        let mut seen = Vec::new();
        run.next("ready", &mut seen);
        run.send(json!({ "type": "prompt", "text": "List the workspace.", "model": model }));
        run.next("budget", &mut seen);
        assert!(!seen.iter().any(|line| line["type"] == "error"), "{model}: {seen:#?}");
        let tool = seen.iter().find(|line| line["type"] == "tool").expect("list tool ran");
        assert_eq!(tool["tool"]["kind"], "list");
        assert!(seen.iter().any(|line| line["type"] == "done"), "{model}: {seen:#?}");
        let saved = open(&config, "empty-arguments", false, None).expect("saved session");
        assert_eq!(saved.history[1]["tool_calls"][0]["function"]["arguments"], "{}");
        assert!(
            saved.history[2]["content"]
                .as_str()
                .unwrap_or_default()
                .contains("hello.py")
        );
        drop(run);
        let _ = std::fs::remove_dir_all(workspace);
    }
}

#[test]
fn incomplete_steps_run_no_tools_and_the_next_prompt_still_works() {
    for model in [
        "test/truncated",
        "test/invalid-arguments",
        "test/not-an-object",
        "test/truncated-text",
        "test/missing-finish",
    ] {
        let workspace = std::env::temp_dir().join(format!("nexus-incomplete-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&workspace).expect("workspace");
        let config = workspace.join("config.json");
        let run = Run::start(&gateway(), &workspace, open(&config, "incomplete", false, None).ok());
        let mut seen = Vec::new();
        run.next("ready", &mut seen);
        // Automatic approval exposes any accidental execution of the first complete call.
        run.send(json!({ "type": "approvals", "level": "auto" }));
        run.send(json!({ "type": "prompt", "text": "Write two files.", "model": model }));
        run.next("budget", &mut seen);
        let error = seen.iter().find(|line| line["type"] == "error").expect("error");
        let reason = if model.starts_with("test/truncated") {
            "output limit"
        } else if model == "test/missing-finish" {
            "stream ended"
        } else {
            "invalid arguments"
        };
        assert!(
            error["message"].as_str().unwrap_or_default().contains(reason),
            "{model}: {seen:#?}"
        );
        assert!(
            !seen
                .iter()
                .any(|line| matches!(line["type"].as_str(), Some("tool" | "approve" | "done"))),
            "{seen:#?}"
        );
        assert_eq!(seen.iter().filter(|line| line["type"] == "spent").count(), 1);
        assert!(!workspace.join("first.txt").exists());
        assert!(!workspace.join("second.txt").exists());
        let saved = open(&config, "incomplete", false, None).expect("saved session");
        assert!(saved.history.iter().all(|message| message.get("tool_calls").is_none()));
        assert_eq!(saved.history.len(), if model == "test/truncated-text" { 2 } else { 1 });

        seen.clear();
        run.send(json!({ "type": "prompt", "text": "Continue.", "model": "test/recovered" }));
        run.next("budget", &mut seen);
        assert!(seen.iter().any(|line| line["type"] == "done"), "{seen:#?}");
        assert!(!seen.iter().any(|line| line["type"] == "error"), "{seen:#?}");
        drop(run);
        let _ = std::fs::remove_dir_all(workspace);
    }
}

#[test]
fn an_empty_answer_reports_an_error_and_the_next_prompt_still_works() {
    for (model, messages, steps) in [
        ("test/empty", 1, 1),
        ("test/whitespace", 1, 1),
        ("test/empty-after-tools", 3, 2),
    ] {
        let workspace = std::env::temp_dir().join(format!("nexus-empty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
        let config = workspace.join("config.json");
        let run = Run::start(&gateway(), &workspace, open(&config, "empty", false, None).ok());
        let mut seen = Vec::new();
        run.next("ready", &mut seen);
        run.send(json!({ "type": "prompt", "text": "Review the code.", "model": model }));
        run.next("budget", &mut seen);
        let error = seen.iter().find(|line| line["type"] == "error");
        assert_eq!(
            error.and_then(|line| line["message"].as_str()),
            Some("The model ended without an answer."),
            "{model}: {seen:#?}"
        );
        assert!(!seen.iter().any(|line| line["type"] == "done"), "{seen:#?}");
        assert_eq!(seen.iter().filter(|line| line["type"] == "spent").count(), steps);
        let saved = open(&config, "empty", false, None).expect("saved session");
        assert_eq!(saved.history.len(), messages, "{model}: {:?}", saved.history);

        seen.clear();
        run.send(json!({ "type": "prompt", "text": "Continue.", "model": "test/recovered" }));
        run.next("budget", &mut seen);
        assert!(!seen.iter().any(|line| line["type"] == "error"), "{seen:#?}");
        let done = seen.iter().find(|line| line["type"] == "done").expect("done");
        assert_eq!(done["messages"], messages + 2);
        assert_eq!(
            seen.iter().find(|line| line["type"] == "delta").expect("text")["text"],
            "Recovered."
        );
        drop(run);
        let _ = std::fs::remove_dir_all(workspace);
    }
}

#[test]
fn a_saved_empty_answer_can_resume_without_changing_rewind_positions() {
    let workspace = std::env::temp_dir().join(format!("nexus-recover-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    let config = workspace.join("config.json");
    let file = session_file(&config, "legacy").expect("session path");
    let original = vec![
        json!({ "role": "user", "content": "Review the code." }),
        json!({ "role": "assistant", "content": null, "tool_calls": [{
            "id": "read-1", "type": "function", "function": { "name": "read_file", "arguments": "{}" },
        }] }),
        json!({ "role": "tool", "tool_call_id": "read-1", "content": "The code." }),
        json!({ "role": "assistant", "content": null }),
    ];
    save(Some(&file), &Arc::new(Mutex::new(original.clone())));
    let run = Run::start(&gateway(), &workspace, open(&config, "legacy", false, None).ok());
    let mut seen = Vec::new();
    assert_eq!(run.next("ready", &mut seen)["messages"], original.len());
    run.send(json!({ "type": "prompt", "text": "Continue.", "model": "test/recovered" }));
    run.next("budget", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "error"), "{seen:#?}");
    let done = seen.iter().find(|line| line["type"] == "done").expect("done");
    assert_eq!(done["messages"], original.len() + 2);
    let saved = open(&config, "legacy", false, None).expect("saved session");
    assert_eq!(&saved.history[..original.len()], original);
    drop(run);

    let fork = open(&config, "legacy", true, Some(original.len())).expect("fork at old turn boundary");
    assert_eq!(fork.history, original);
    let again = Run::start(&gateway(), &workspace, Some(fork));
    let mut seen = Vec::new();
    assert_eq!(again.next("ready", &mut seen)["messages"], original.len());
    again.send(json!({ "type": "prompt", "text": "Continue.", "model": "test/recovered" }));
    again.next("budget", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "error"), "{seen:#?}");
    assert!(seen.iter().any(|line| line["type"] == "done"), "{seen:#?}");
    drop(again);
    let _ = std::fs::remove_dir_all(workspace);
}

/// The knowledge base reads only, so it runs at `ask` with no question. A program sees it as a tool by its name,
/// and the model gets the topic's text.
#[test]
fn the_agent_reads_its_knowledge_base_without_asking() {
    let workspace = std::env::temp_dir().join(format!("nexus-docs-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    let config = workspace.join("config.json");
    let run = Run::start(&gateway(), &workspace, open(&config, "docs", false, None).ok());
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    run.send(json!({ "type": "prompt", "text": "What is a page?", "model": "test/docs" }));
    let tool = run.next("tool", &mut seen);
    assert_eq!(
        (
            tool["tool"]["kind"].as_str(),
            tool["tool"]["name"].as_str(),
            tool["tool"]["input"]["topic"].as_str(),
            tool["tool"]["error"].as_bool()
        ),
        (Some("call"), Some("nexus_docs"), Some("pages"), Some(false))
    );
    assert!(
        tool["tool"]["output"].as_str().unwrap_or("").starts_with("# Pages"),
        "{tool}"
    );
    run.next("done", &mut seen);
    assert!(!seen.iter().any(|line| line["type"] == "approve"), "{seen:#?}");
    let saved = open(&config, "docs", false, None).expect("the session");
    assert!(
        saved.history[2]["content"]
            .as_str()
            .unwrap_or("")
            .starts_with("# Pages"),
        "the model got the topic: {:?}",
        saved.history[2]
    );
    drop(run);
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn a_subagent_works_in_its_own_conversation_and_reports_back() {
    let workspace = std::env::temp_dir().join(format!("nexus-stdio-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("hello.py"), "print(\"hi\")\n").expect("file");
    let workspace = std::fs::canonicalize(&workspace).expect("real path");
    let config = workspace.join("config.json");
    let run = Run::start(&gateway(), &workspace, open(&config, "lead", false, None).ok());
    let mut seen = Vec::new();
    run.next("ready", &mut seen);
    run.send(json!({ "type": "prompt", "text": "delegate the reading" }));
    let started = run.next("task", &mut seen);
    assert_eq!(
        (
            started["task"]["state"].as_str(),
            started["task"]["description"].as_str()
        ),
        (Some("started"), Some("Read hello"))
    );
    let read = run.next("tool", &mut seen);
    assert_eq!(
        (read["parent"].as_str(), read["tool"]["kind"].as_str()),
        (Some("agent-1"), Some("read"))
    );
    let finished = run.next("task", &mut seen);
    assert_eq!(
        (finished["task"]["state"].as_str(), finished["task"]["result"].as_str()),
        (Some("completed"), Some("hello.py prints hi."))
    );
    let done = run.next("done", &mut seen);
    let deltas: Vec<&str> = seen
        .iter()
        .filter(|line| line["type"] == "delta")
        .filter_map(|line| line["text"].as_str())
        .collect();
    assert_eq!(deltas, ["The subagent says hi."], "only the lead's text streams");
    assert_eq!(done["steps"], 2, "the lead's own steps");
    assert!(
        (done["cost_usd"].as_f64().unwrap_or(0.0) - 0.004).abs() < 1e-9,
        "both agents' calls count: {done}"
    );
    // The lead's conversation holds the subagent's report, not its work.
    let saved = open(&config, "lead", false, None).expect("the session");
    let text = serde_json::to_string(&saved.history).unwrap_or_default();
    assert!(
        text.contains("hello.py prints hi.") && !text.contains("read_file"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(workspace);
}

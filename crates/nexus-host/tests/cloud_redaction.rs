//! Run the built-in MCP over stdio, with a real local host and a loopback Gateway.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use futures::SinkExt as _;
use nexus_host::files::Paths;
use nexus_workbench::mcp_servers::{SERVE_ARG, TOKEN_VAR, URL_VAR};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const SECRET: &str = "synthetic-page-value";
const ROTATED: &str = "another-synthetic-value";

// Record every HTTP request, including unexpected writes. Read the latest source from the recorded version.
async fn gateway(listener: TcpListener) -> Vec<(String, Value)> {
    let mut requests = Vec::new();
    let mut source = String::new();
    loop {
        let (stream, _) = listener.accept().await.expect("request");
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).await.expect("request line");
        let route = line.rsplit_once(' ').expect("route").0.to_string();
        let mut length = 0;
        loop {
            line.clear();
            assert_ne!(stream.read_line(&mut line).await.expect("header"), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().expect("content length");
            }
        }
        let mut bytes = vec![0; length];
        stream.read_exact(&mut bytes).await.expect("body");
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("JSON")
        };
        let mut kind = "application/json";
        let payload = match route.as_str() {
            "POST /v1/pages" => json!({"id":"pag_test"}).to_string(),
            "POST /v1/pages/pag_test/versions" => {
                source = body["content"].as_str().expect("version source").to_owned();
                json!({"version":2}).to_string()
            }
            "GET /v1/pages/pag_test" => json!({"latestVersion":2,"format":"html"}).to_string(),
            "GET /v1/pages/pag_test/versions/2/source" => {
                kind = "text/plain";
                source.clone()
            }
            "POST /v1/chat/completions" => {
                json!({"model":"fixture", "choices":[{"message":{"content":"Answer"}}], "nexus":{"cost_usd":0.0}})
                    .to_string()
            }
            "GET /v1/pages" => json!({"pages":[{"id":"pag_test"}]}).to_string(),
            _ => panic!("unexpected route: {route}"),
        };
        let last = route == "GET /v1/pages";
        requests.push((route, body));
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
            payload.len()
        );
        stream.get_mut().write_all(response.as_bytes()).await.expect("reply");
        if last {
            return requests;
        }
    }
}

struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Mcp {
    fn start(home: &Path, paths: &Paths, url: &str) -> Self {
        let mut command = nexus_workbench::process::async_command(env!("CARGO_BIN_EXE_nexus-host"));
        command.arg(SERVE_ARG).env_clear();
        // Windows sockets do not start without `SystemRoot`.
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let mut child = command
            .current_dir(home)
            .env("HOME", home)
            .env(URL_VAR, url)
            .env(TOKEN_VAR, "nx_fixture_tools")
            .env("NEXUS_MCP_REDACTION_DIR", &paths.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start MCP");
        Self {
            input: child.stdin.take().expect("stdin"),
            output: BufReader::new(child.stdout.take().expect("stdout")),
            child,
        }
    }

    async fn call(&mut self, name: &str, arguments: Value, refused: bool) -> String {
        let message =
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .expect("call");
        let mut line = String::new();
        self.output.read_line(&mut line).await.expect("reply");
        let reply: Value = serde_json::from_str(&line).expect("JSON-RPC");
        assert_eq!(reply["id"], 1);
        let result = &reply["result"];
        assert_eq!(result["isError"].as_bool().unwrap_or_default(), refused, "{name}");
        // Page source starts with a separate safety notice. Only the next block contains the source.
        let index = if name == "getPageSource" {
            assert_eq!(result["content"][0]["text"], nexus_client::mcp::OUTSIDE_DATA);
            1
        } else {
            0
        };
        let text = result["content"][index]["text"].as_str().expect("text");
        if refused {
            let error: Value = serde_json::from_str(text).expect("refusal JSON");
            assert_eq!(error, json!({"error":{"message":"Secret redaction is unavailable."}}));
        }
        text.to_string()
    }
}

// Exercise the loopback transport after the real host stops. Never forward an arbitrary error to stderr.
async fn refuse(listener: TcpListener) {
    for error in ["Secret redaction is unavailable.", SECRET] {
        let (stream, _) = listener.accept().await.expect("redaction connection");
        let mut ws = tokio_tungstenite::accept_async(stream).await.expect("WebSocket");
        nexus_host::client::next_json(&mut ws).await.expect("hello");
        let hello = json!({"hello":{"version":"fixture","protocol":1,"machine":"local"}});
        ws.send(Message::text(hello.to_string())).await.expect("answer hello");
        let call = nexus_host::client::next_json(&mut ws).await.expect("request");
        assert_eq!(call["call"], "host_redact_mcp_body");
        let reply = json!({"id":call["id"],"error":error});
        ws.send(Message::text(reply.to_string())).await.expect("refusal");
    }
}

#[tokio::test]
async fn builtin_pages_and_ask_follow_the_running_hosts_secrets() {
    timeout(Duration::from_secs(30), page_flow()).await.expect("page flow");
}

async fn page_flow() {
    let home = tempfile::tempdir().expect("home");
    let paths = Paths::at(home.path().join("host"));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("Gateway");
    let url = format!("http://{}", listener.local_addr().expect("loopback"));
    let seen = tokio::spawn(gateway(listener));
    let (stop, done) = tokio::sync::watch::channel(false);
    let (ready, listening) = tokio::sync::oneshot::channel();
    let host = tokio::spawn(nexus_host::serve(
        paths.clone(),
        home.path().to_owned(),
        nexus_host::Listen::Socket,
        done,
        nexus_workbench::process::Shell::sh(),
        move |_| ready.send(()).expect("listening"),
    ));
    listening.await.expect("host ready");
    let rotate = |value: &str| {
        nexus_client::config::write_private(&paths.dir.join("agent.env"), format!("GH_TOKEN={value}\n").as_bytes())
            .expect("agent environment");
    };
    rotate(SECRET);
    let mut mcp = Mcp::start(home.path(), &paths, &url);
    let tiny = json!({"body":{"title":"Tiny","format":"md","content":"hi"}});
    assert!(mcp.call("createPage", tiny.clone(), false).await.contains("pag_test"));
    let pages = home.path().join(".nexus/pages");
    std::fs::create_dir_all(&pages).expect("page directory");
    let file = pages.join("report.html");
    std::fs::write(&file, format!("<p>{SECRET}</p>")).expect("HTML");
    let html = json!({"body":{"title":"Report","format":"html","contentPath":file}});
    mcp.call("createPage", html, false).await;
    // Keep the same MCP and host alive across a change to the secret inputs.
    rotate(ROTATED);
    let update =
        json!({"id":"pag_test","body":{"format":"html","title":"V2","content":format!("<b>{ROTATED} {SECRET}</b>")}});
    mcp.call("writePageVersion", update.clone(), false).await;
    let latest = mcp
        .call("getPageSource", json!({"id":"pag_test","version":"latest"}), false)
        .await;
    assert_eq!(latest, "<b>[redacted] [redacted]</b>");
    assert_eq!(
        std::fs::read_to_string(pages.join("pag_test/v2.html")).expect("saved source"),
        latest
    );
    let ask = json!({"question":format!("Explain {ROTATED}")});
    assert!(mcp.call("ask", ask.clone(), false).await.contains("Answer"));

    // A broken redaction connection must block every body. A final read acts as a barrier at the Gateway.
    stop.send(true).expect("stop");
    host.await.expect("host task").expect("host stopped");
    for (tool, args) in [("createPage", tiny), ("writePageVersion", update), ("ask", ask)] {
        mcp.call(tool, args, true).await;
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("refusing host");
    std::fs::write(
        paths.port(),
        listener.local_addr().expect("loopback").port().to_string(),
    )
    .expect("port");
    let refusing = tokio::spawn(refuse(listener));
    for _ in 0..2 {
        let refusal = mcp.call("ask", json!({"question":ROTATED}), true).await;
        assert!(!refusal.contains(SECRET) && !refusal.contains(ROTATED));
    }
    refusing.await.expect("refusing host");
    let listed = mcp.call("listPages", json!({}), false).await;
    assert_eq!(
        serde_json::from_str::<Value>(&listed).expect("pages")["pages"][0]["id"],
        "pag_test"
    );
    drop(mcp.input);
    let output = mcp.child.wait_with_output().await.expect("exit");
    assert!(output.status.success());
    let requests = seen.await.expect("Gateway task");
    let routes: Vec<_> = requests.iter().map(|(route, _)| route.as_str()).collect();
    assert_eq!(
        routes,
        [
            "POST /v1/pages",
            "POST /v1/pages",
            "POST /v1/pages/pag_test/versions",
            "GET /v1/pages/pag_test",
            "GET /v1/pages/pag_test/versions/2/source",
            "POST /v1/chat/completions",
            "GET /v1/pages",
        ]
    );
    assert!(
        requests
            .iter()
            .all(|(_, body)| ![SECRET, ROTATED].iter().any(|s| body.to_string().contains(s)))
    );
    assert_eq!(requests[0].1["content"], "hi");
    assert_eq!(requests[1].1["content"], "<p>[redacted]</p>");
    assert_eq!(requests[2].1["content"], "<b>[redacted] [redacted]</b>");
    assert!(requests[5].1["messages"].to_string().contains("Explain [redacted]"));
    let categories = ["connection", "connection", "connection", "host-refusal", "connection"];
    let expected: String = categories
        .iter()
        .map(|category| format!("nexus-host --mcp: redaction: {category}\n"))
        .collect();
    assert_eq!(String::from_utf8(output.stderr).expect("stderr"), expected);
}

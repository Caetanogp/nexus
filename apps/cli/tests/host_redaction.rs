//! On a cloud machine whose host asks for it (`hostRedaction` in the CLI config), the CLI has the host redact each
//! write's body before it sends it: `nexus pages publish` and `nexus mcp`'s connector writes against a stand-in Gateway
//! and a stand-in host socket. Without the field the same body goes as it is, and the host is never asked; with the
//! field and no host the write is refused and nothing is sent.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use nexus_cli::{Capture, Captured, Context, run_cli};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{Message, accept};

const KEY: &str = "nx_redaction";
const HOST_TOKEN: &str = "host-token-for-the-test-0123456789abcdef";
/// A value the stand-in host knows as a secret, as it would know `GH_TOKEN`.
const SECRET: &str = "ghp_fakeknownsecretvalue123";

type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

fn gateway() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let (ready, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            let app = Router::new().fallback(move |request: Request| {
                let log = log.clone();
                async move {
                    let method = request.method().to_string();
                    let path = request.uri().path().to_string();
                    let bytes: Bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                        .await
                        .unwrap_or_default();
                    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    log.lock().expect("log").push((method.clone(), path.clone(), body.clone()));
                    let answer = match (method.as_str(), path.as_str()) {
                        ("POST", "/v1/pages") => json!({
                            "page": { "id": "pag_new", "title": body["title"], "format": body["format"], "latestVersion": 1 },
                            "version": { "pageId": "pag_new", "version": 1, "title": body["title"] },
                        }),
                        ("POST", "/v1/agent-links") => json!({ "id": "al_1", "token": "nx_link" }),
                        ("GET", "/v1/connectors") => json!({ "connectors": [] }),
                        _ => json!({ "ok": true }),
                    };
                    (StatusCode::OK, axum::Json(answer)).into_response()
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            ready.send(listener.local_addr().expect("addr").port()).expect("ready");
            axum::serve(listener, app).await.expect("serve");
        });
    });
    let port = port.recv().expect("port");
    (format!("http://127.0.0.1:{port}"), seen)
}

/// A stand-in host on `<dir>/run/host.sock` with `<dir>/token`: the hello, then `host_redact_mcp_body`, answered
/// with [`SECRET`] replaced as the host's redactor replaces it. Counts the calls it answered.
fn host(dir: &Path) -> Arc<AtomicUsize> {
    std::fs::create_dir_all(dir.join("run")).expect("run");
    std::fs::write(dir.join("token"), HOST_TOKEN).expect("token");
    let listener = UnixListener::bind(dir.join("run/host.sock")).expect("socket");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let Ok(mut ws) = accept(stream) else { continue };
            let Ok(Message::Text(hello)) = ws.read() else { continue };
            let hello: Value = serde_json::from_str(hello.as_str()).expect("hello");
            if hello["hello"]["token"] != HOST_TOKEN {
                let _ = ws.send(Message::text(json!({ "error": "bad token" }).to_string()));
                continue;
            }
            let _ = ws.send(Message::text(json!({ "hello": { "protocol": 1 } }).to_string()));
            let Ok(Message::Text(request)) = ws.read() else {
                continue;
            };
            let request: Value = serde_json::from_str(request.as_str()).expect("request");
            assert_eq!(request["call"], "host_redact_mcp_body");
            // A pushed event first: the CLI waits for its own answer.
            let _ = ws.send(Message::text(json!({ "event": "wb:event", "payload": {} }).to_string()));
            let redacted: Value =
                serde_json::from_str(&request["args"].to_string().replace(SECRET, "[redacted]")).expect("redacted");
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = ws.send(Message::text(
                json!({ "id": request["id"], "ok": redacted }).to_string(),
            ));
        }
    });
    calls
}

fn folder(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // Short: a Unix socket's path has a length limit.
    let dir = PathBuf::from("/tmp").join(format!(
        "nx-red-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

/// The CLI config at `<dir>/config.json`, with the host's folder named when `host_dir` is given.
fn config(dir: &Path, url: &str, host_dir: Option<&Path>) -> PathBuf {
    let mut config = json!({ "url": url, "apiKey": KEY, "kind": "api" });
    if let Some(host_dir) = host_dir {
        config["hostRedaction"] = json!(host_dir.to_string_lossy());
    }
    let path = dir.join("config.json");
    std::fs::write(&path, config.to_string()).expect("config");
    path
}

fn publish(dir: &Path, config_path: PathBuf) -> (i32, String) {
    std::fs::write(dir.join("report.md"), format!("# Report\n\nThe token is {SECRET}.\n")).expect("page");
    let capture = Capture(std::rc::Rc::new(Captured::default()));
    let ctx = Context {
        config_path,
        io: Box::new(capture.clone()),
        color: false,
        env: HashMap::new(),
        poll_ms: Some(0),
        hostname: None,
        cwd: dir.to_path_buf(),
        interactive: false,
        exe_path: None,
        columns: None,
        picker: false,
    };
    let argv: Vec<String> = ["pages", "publish", "report.md", "--title", &format!("Token {SECRET}")]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
    let code = run_cli(&argv, &ctx);
    let err = capture.0.err.borrow().join("\n");
    (code, err)
}

#[test]
fn a_page_publish_is_redacted_by_the_host_when_the_config_names_it() {
    let dir = folder("page");
    let host_dir = dir.join("host");
    let calls = host(&host_dir);
    let (url, seen) = gateway();
    let (code, err) = publish(&dir, config(&dir, &url, Some(&host_dir)));
    assert_eq!(code, 0, "{err}");
    let seen = seen.lock().expect("seen").clone();
    let (method, path, body) = &seen[0];
    assert_eq!((method.as_str(), path.as_str()), ("POST", "/v1/pages"));
    assert_eq!(body["title"], "Token [redacted]");
    assert_eq!(body["content"], "# Report\n\nThe token is [redacted].\n");
    assert!(!body.to_string().contains(SECRET));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_page_publish_goes_as_it_is_without_the_field() {
    let dir = folder("plain");
    let host_dir = dir.join("host");
    let calls = host(&host_dir);
    let (url, seen) = gateway();
    let (code, err) = publish(&dir, config(&dir, &url, None));
    assert_eq!(code, 0, "{err}");
    let seen = seen.lock().expect("seen").clone();
    assert_eq!(seen[0].2["title"], format!("Token {SECRET}"));
    assert_eq!(seen[0].2["content"], format!("# Report\n\nThe token is {SECRET}.\n"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_write_is_refused_and_not_sent_when_the_host_cannot_redact() {
    let dir = folder("gone");
    let (url, seen) = gateway();
    let (code, err) = publish(&dir, config(&dir, &url, Some(&dir.join("no-host"))));
    assert_eq!(code, 1);
    assert!(err.contains("Secret redaction is unavailable."), "{err}");
    assert!(seen.lock().expect("seen").is_empty());
}

/// `nexus mcp`'s `writeConnector`, as an agent's MCP client calls it, with and without the field.
fn connector_write(dir: &Path, config_path: &Path) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_nexus"))
        .arg("mcp")
        .current_dir(dir)
        .env("NEXUS_CONFIG", config_path)
        .env("HOME", dir)
        .env("NEXUS_NO_UPDATE_CHECK", "1")
        .env_remove("NEXUS_API_KEY")
        .env_remove("NEXUS_GATEWAY")
        .env_remove("NEXUS_HOST_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nexus mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let messages = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "writeConnector", "arguments": { "name": "github", "operation": "issue_comment", "body": { "owner": "acme", "repo": "app", "number": 1, "body": format!("Use {SECRET} to sign in") } } } }),
    ];
    for message in messages {
        writeln!(stdin, "{message}").expect("write");
        let mut line = String::new();
        stdout.read_line(&mut line).expect("answer");
    }
    drop(stdin);
    let _ = child.wait();
}

#[test]
fn a_connector_write_through_nexus_mcp_is_redacted_by_the_host_when_the_config_names_it() {
    let dir = folder("mcp");
    let host_dir = dir.join("host");
    let calls = host(&host_dir);
    let (url, seen) = gateway();
    connector_write(&dir, &config(&dir, &url, Some(&host_dir)));
    let seen = seen.lock().expect("seen").clone();
    let write = seen
        .iter()
        .find(|(method, path, _)| method == "POST" && path == "/v1/connectors/github/issue_comment")
        .unwrap_or_else(|| panic!("no connector write in {seen:?}"));
    assert_eq!(write.2["body"], "Use [redacted] to sign in");
    assert!(calls.load(Ordering::SeqCst) >= 1);

    let plain = folder("mcp-plain");
    let (url, seen) = gateway();
    connector_write(&plain, &config(&plain, &url, None));
    let seen = seen.lock().expect("seen").clone();
    let write = seen
        .iter()
        .find(|(method, path, _)| method == "POST" && path == "/v1/connectors/github/issue_comment")
        .unwrap_or_else(|| panic!("no connector write in {seen:?}"));
    assert_eq!(write.2["body"], format!("Use {SECRET} to sign in"));
}

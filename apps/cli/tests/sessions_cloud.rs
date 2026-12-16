//! `nexus sessions start --cloud` against a stand-in Gateway: what the start sends, what it prints, how `--wait` reads
//! the session until it runs or ends, and the plain words for sessions that are off (404) or a budget that is out (402).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use nexus_cli::{Capture, Captured, Context, run_cli};
use serde_json::{Value, json};

const KEY: &str = "nx_me";
/// A session that starts, then runs.
const RUNS: &str = "cs_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// A session that fails while it starts.
const FAILS: &str = "cs_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const FLAKY: &str = "cs_cccccccccccccccccccccccccccccccccccccccc";

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    body: Value,
}

fn session(id: &str, state: &str) -> Value {
    json!({
        "id": id, "state": state, "repo": "acme/web", "agent": "claude", "model": null, "payer": "nexus",
        "title": "Fix the flaky test", "threadId": null, "error": if state == "failed" { json!("setup failed") } else { Value::Null },
    })
}

fn answer(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).expect("status"), axum::Json(body)).into_response()
}

/// The answer to a start: the prompt picks it.
fn started(body: &Value) -> Response {
    match body["prompt"].as_str().unwrap_or_default() {
        "off" => answer(404, json!({ "error": { "message": "Not found", "code": "not_found" } })),
        "broke" => answer(
            402,
            json!({ "error": { "message": "Nothing covers 15 minutes of cloud compute", "code": "budget_exceeded" } }),
        ),
        "fail" => answer(201, session(FAILS, "starting")),
        "flaky" => answer(201, session(FLAKY, "starting")),
        _ => answer(201, session(RUNS, "starting")),
    }
}

fn gateway() -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let (ready, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            let app = Router::new().fallback(move |headers: HeaderMap, request: Request| {
                let log = log.clone();
                async move {
                    let method = request.method().to_string();
                    let path = request.uri().path().to_string();
                    let bytes: Bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                        .await
                        .unwrap_or_default();
                    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    let reads = {
                        let mut log = log.lock().expect("log");
                        log.push(Seen {
                            method: method.clone(),
                            path: path.clone(),
                            body: body.clone(),
                        });
                        log.iter().filter(|seen| seen.method == "GET").count()
                    };
                    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {KEY}")) {
                        return answer(401, json!({ "error": { "message": "invalid API key" } }));
                    }
                    match (method.as_str(), path.as_str()) {
                        ("POST", "/v1/sessions") => started(&body),
                        // The first read still starts; the next one runs.
                        ("GET", p) if p == format!("/v1/sessions/{RUNS}") => {
                            answer(200, session(RUNS, if reads < 2 { "starting" } else { "running" }))
                        }
                        ("GET", p) if p == format!("/v1/sessions/{FAILS}") => answer(200, session(FAILS, "failed")),
                        // The first read is a passing 503; the next one runs.
                        ("GET", p) if p == format!("/v1/sessions/{FLAKY}") => {
                            if reads < 2 {
                                answer(
                                    503,
                                    json!({ "error": { "message": "try again", "code": "unavailable" } }),
                                )
                            } else {
                                answer(200, session(FLAKY, "running"))
                            }
                        }
                        _ => answer(404, json!({ "error": { "message": "no such route" } })),
                    }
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

struct Run {
    code: i32,
    out: String,
    err: String,
    seen: Vec<Seen>,
}

fn run_as(argv: &[&str], signed_in: bool) -> Run {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "nexus-sessions-cloud-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let (url, seen) = gateway();
    std::fs::create_dir_all(&dir).expect("dir");
    let config_path = dir.join("config.json");
    let config = if signed_in {
        json!({ "url": url, "apiKey": KEY, "kind": "cli", "org": "acme" })
    } else {
        json!({ "url": url })
    };
    std::fs::write(&config_path, config.to_string()).expect("config");
    let capture = Capture(std::rc::Rc::new(Captured::default()));
    let ctx = Context {
        config_path,
        io: Box::new(capture.clone()),
        color: false,
        env: HashMap::new(),
        poll_ms: Some(0),
        hostname: None,
        cwd: dir,
        interactive: false,
        exe_path: None,
        columns: None,
        picker: false,
    };
    let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
    let code = run_cli(&argv, &ctx);
    let seen = seen.lock().expect("seen").clone();
    let out = capture.0.out.borrow().join("\n");
    let err = capture.0.err.borrow().join("\n");
    Run { code, out, err, seen }
}

fn run(argv: &[&str]) -> Run {
    run_as(argv, true)
}

#[test]
fn a_cloud_start_sends_the_picks_and_its_key_and_prints_the_id() {
    let started = run(&[
        "sessions",
        "start",
        "--cloud",
        "Fix the flaky test",
        "--repo",
        "acme/web",
        "--agent",
        "claude",
        "--model",
        "claude-sonnet-4-5",
        "--title",
        "Flaky test",
        "--idempotency-key",
        "nightly-1",
    ]);
    assert_eq!(started.code, 0, "{}", started.err);
    assert_eq!(started.seen.len(), 1, "no wait, no read");
    let sent = &started.seen[0];
    assert_eq!((sent.method.as_str(), sent.path.as_str()), ("POST", "/v1/sessions"));
    assert_eq!(
        sent.body,
        json!({
            "prompt": "Fix the flaky test", "repo": "acme/web", "agent": "claude", "model": "claude-sonnet-4-5",
            "title": "Flaky test", "idempotencyKey": "nightly-1",
        })
    );
    assert!(started.out.contains(RUNS), "{}", started.out);

    // With no key, the CLI makes one, so a retry of the same run is the same session.
    let bare = run(&["sessions", "start", "Look around", "--cloud", "--json"]);
    assert_eq!(bare.code, 0, "{}", bare.err);
    assert_eq!(bare.seen[0].body["prompt"], "Look around");
    assert!(
        bare.seen[0].body["idempotencyKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty())
    );
    assert!(bare.seen[0].body.get("repo").is_none());
    let printed: Value = serde_json::from_str(&bare.out).expect("json");
    assert_eq!(printed["id"], RUNS);
}

#[test]
fn wait_reads_the_session_until_it_runs_or_fails() {
    let running = run(&["sessions", "start", "--cloud", "Go", "--wait"]);
    assert_eq!(running.code, 0, "{}", running.err);
    let reads: Vec<&str> = running
        .seen
        .iter()
        .filter(|seen| seen.method == "GET")
        .map(|seen| seen.path.as_str())
        .collect();
    let path = format!("/v1/sessions/{RUNS}");
    assert_eq!(reads, [path.as_str(), path.as_str()]);
    assert!(running.out.contains(&format!("{RUNS} is running")), "{}", running.out);

    let failed = run(&["sessions", "start", "--cloud", "fail", "--wait", "--json"]);
    assert_eq!(failed.code, 1, "{}", failed.err);
    let printed: Value = serde_json::from_str(&failed.out).expect("json");
    assert_eq!(printed["state"], "failed");
}

/// One failed read (a passing 503) does not end the wait: the session is running a read later.
#[test]
fn wait_survives_one_failed_read() {
    let waited = run(&["sessions", "start", "--cloud", "flaky", "--wait"]);
    assert_eq!(waited.code, 0, "{}", waited.err);
    assert!(waited.out.contains(&format!("{FLAKY} is running")), "{}", waited.out);
}

#[test]
fn off_and_out_of_budget_say_so_plainly() {
    let off = run(&["sessions", "start", "--cloud", "off"]);
    assert_eq!(off.code, 1);
    assert!(
        off.err.contains("Cloud sessions are off on this Gateway"),
        "{}",
        off.err
    );

    let broke = run(&["sessions", "start", "--cloud", "broke"]);
    assert_eq!(broke.code, 1);
    assert!(broke.err.contains("budget"), "{}", broke.err);
    assert!(broke.err.contains("Nothing covers 15 minutes"), "{}", broke.err);
}

#[test]
fn a_cloud_start_refuses_desktop_flags_a_missing_prompt_and_no_sign_in() {
    for argv in [
        &["sessions", "start", "--cloud"][..],
        &["sessions", "start", "--cloud", "Go", "--project", "."][..],
        &["sessions", "start", "--cloud", "Go", "--worktree"][..],
        &["sessions", "start", "--cloud", "Go", "--mode", "plan"][..],
        &["sessions", "start", "--cloud", "Go", "--wait", "--timeout", "soon"][..],
    ] {
        let refused = run(argv);
        assert_eq!(refused.code, 2, "{argv:?}: {}", refused.err);
        assert!(refused.seen.is_empty(), "{argv:?}");
    }
    let signed_out = run_as(&["sessions", "start", "--cloud", "Go"], false);
    assert_eq!(signed_out.code, 1);
    assert!(signed_out.err.contains("not logged in"), "{}", signed_out.err);
    assert!(signed_out.seen.is_empty());
}

/// A zero timeout is no wait at all: it is refused before the start, as `sessions wait --timeout 0` is.
#[test]
fn a_cloud_start_refuses_a_zero_timeout() {
    let refused = run(&["sessions", "start", "--cloud", "Go", "--wait", "--timeout", "0"]);
    assert_eq!(refused.code, 2, "{}", refused.err);
    assert!(refused.seen.is_empty(), "nothing started: {:?}", refused.seen);
}

/// Without --cloud the start goes to Nexus for desktop, which has no --wait, --repo or --idempotency-key: a script that
/// leaves out --cloud must not get an exit 0 that never waited or a start in the wrong repo.
#[test]
fn a_desktop_start_refuses_cloud_flags() {
    for flag in [
        &["--wait"][..],
        &["--timeout", "60"][..],
        &["--repo", "acme/web"][..],
        &["--idempotency-key", "k1"][..],
        &["--title", "T"][..],
    ] {
        let argv: Vec<&str> = ["sessions", "start", "Go"]
            .into_iter()
            .chain(flag.iter().copied())
            .collect();
        let refused = run(&argv);
        assert_eq!(refused.code, 2, "{argv:?}: {}", refused.err);
        assert!(refused.err.contains("--cloud"), "{argv:?}: {}", refused.err);
    }
}

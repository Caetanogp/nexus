//! `nexus publish` against a stand-in Gateway: each skill is written to the person's skills first, then one setup is
//! published unlisted (or `--public`), a rerun updates the same slug, rules come from CLAUDE.md and AGENTS.md, and the
//! link and install lines are printed. Usage errors (exit 2) send nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use nexus_cli::{Capture, Captured, Context, run_cli};
use serde_json::{Value, json};

const KEY: &str = "nx_publish";
const REVIEW: &str = "---\nname: review\ndescription: Review a change before it merges.\n---\n\nRead the diff.\n";
const NOTES: &str = "---\nname: notes\ndescription: Write release notes.\n---\n\nList the changes.\n";

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    body: Value,
}

fn answer(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).expect("status"), axum::Json(body)).into_response()
}

fn name_of(content: &str) -> String {
    content
        .lines()
        .find_map(|line| line.strip_prefix("name: "))
        .unwrap_or("")
        .to_string()
}

/// Gateway with `items` already published. `catalog: false` is a Gateway with no catalog.
fn route(method: &str, path: &str, body: &Value, items: &[Value], catalog: bool) -> Response {
    match (method, path) {
        ("GET", "/v1/profile/items") if !catalog => answer(404, json!({ "error": { "message": "not found" } })),
        ("GET", "/v1/profile/items") => answer(200, json!({ "items": items })),
        ("POST", "/v1/skills") => {
            let name = name_of(body["content"].as_str().unwrap_or(""));
            answer(
                201,
                json!({
                    "skill": { "id": format!("skl_{name}"), "name": name },
                    "version": { "version": 1, "description": "Review a change before it merges.", "bytes": 10 },
                }),
            )
        }
        ("POST", "/v1/profile/items") => {
            let mut item = body.clone();
            item["handle"] = json!("maya");
            item["version"] = json!(1);
            answer(201, item)
        }
        ("PATCH", path) if path.starts_with("/v1/profile/items/") => {
            let mut item = items[0].clone();
            if let Some(visibility) = body.get("visibility") {
                item["visibility"] = visibility.clone();
            }
            item["version"] = json!(2);
            answer(200, item)
        }
        _ => answer(404, json!({ "error": { "message": "no such endpoint" } })),
    }
}

fn gateway(items: Vec<Value>, catalog: bool) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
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
                let items = items.clone();
                async move {
                    let method = request.method().to_string();
                    let path = request.uri().path().to_string();
                    let bytes: Bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                        .await
                        .unwrap_or_default();
                    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    log.lock().expect("log").push(Seen {
                        method: method.clone(),
                        path: path.clone(),
                        body: body.clone(),
                    });
                    route(&method, &path, &body, &items, catalog)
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

fn new_dir(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir()
        .join(format!("nexus-publish-{}-{n}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn write(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, text).expect("write");
}

fn run_in(dir: &Path, items: Vec<Value>, catalog: bool, argv: &[&str]) -> Run {
    let (url, seen) = gateway(items, catalog);
    let config_path = dir.join("config.json");
    std::fs::write(&config_path, json!({ "url": url, "apiKey": KEY }).to_string()).expect("config");
    let capture = Capture(std::rc::Rc::new(Captured {
        can_stream: true,
        ..Captured::default()
    }));
    let ctx = Context {
        config_path,
        io: Box::new(capture.clone()),
        color: false,
        env: HashMap::from([("NEXUS_UI_URL".to_string(), "https://nexus.inc/app".to_string())]),
        poll_ms: Some(0),
        hostname: None,
        cwd: dir.to_path_buf(),
        interactive: false,
        exe_path: None,
        columns: None,
        picker: false,
    };
    let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
    let code = run_cli(&argv, &ctx);
    let seen = seen.lock().expect("seen").clone();
    Run {
        code,
        out: capture.0.out.borrow().join("\n"),
        err: capture.0.err.borrow().join("\n"),
        seen,
    }
}

fn requests(r: &Run) -> Vec<String> {
    r.seen
        .iter()
        .map(|seen| format!("{} {}", seen.method, seen.path))
        .collect()
}

#[test]
fn one_skill_folder_is_published_unlisted_with_its_link_and_install_lines() {
    let dir = new_dir("work");
    write(&dir, "review/SKILL.md", REVIEW);
    write(&dir, "review/scripts/check.sh", "echo ok\n");
    let r = run_in(&dir, vec![], true, &["publish", "review"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(
        requests(&r),
        ["GET /v1/profile/items", "POST /v1/skills", "POST /v1/profile/items"]
    );
    assert!(
        r.out
            .contains("review: sent SKILL.md only. Not sent: scripts/check.sh."),
        "{}",
        r.out
    );
    let body = &r.seen[2].body;
    assert_eq!(body["slug"], "review");
    assert_eq!(body["kind"], "setup");
    assert_eq!(body["visibility"], "unlisted");
    assert_eq!(body["summary"], "Review a change before it merges.");
    assert_eq!(
        body["manifest"]["skills"],
        json!([{ "id": "skl_review", "version": 1 }])
    );
    assert_eq!(body["manifest"]["rules"], json!([]));
    assert!(r.out.contains("https://nexus.inc/maya/setups/review"), "{}", r.out);
    assert!(
        r.out.contains("mkdir -p ~/.claude/skills/review && curl -fsSL https://nexus.inc/maya/setups/review/skills/review/SKILL.md -o ~/.claude/skills/review/SKILL.md"),
        "{}",
        r.out
    );
    assert!(r.out.contains("nexus publish review --public"), "{}", r.out);
}

#[test]
fn a_folder_of_skills_with_rules_is_one_setup_named_after_the_folder() {
    let dir = new_dir("my-kit");
    write(&dir, ".claude/skills/review/SKILL.md", REVIEW);
    write(&dir, "skills/notes/SKILL.md", NOTES);
    write(&dir, "CLAUDE.md", "Run the tests.\n");
    write(&dir, "AGENTS.md", "Run the tests.\n");
    let r = run_in(&dir, vec![], true, &["publish", ".", "--public"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let body = &r.seen.last().expect("publish").body;
    assert_eq!(body["slug"], "my-kit");
    assert_eq!(body["visibility"], "public");
    assert_eq!(body["manifest"]["skills"].as_array().expect("skills").len(), 2);
    // The same text in both files is one rule, named after the setup.
    assert_eq!(
        body["manifest"]["rules"],
        json!([{ "name": "my-kit", "content": "Run the tests.\n" }])
    );
    assert!(
        r.out
            .contains("curl -fsSL https://nexus.inc/maya/setups/my-kit/rules/my-kit.md >> AGENTS.md"),
        "{}",
        r.out
    );
}

#[test]
fn a_rerun_updates_the_same_slug_and_never_unlists_it() {
    let dir = new_dir("work");
    write(&dir, "review/SKILL.md", REVIEW);
    let published =
        json!({ "slug": "review", "kind": "setup", "handle": "maya", "visibility": "public", "version": 1 });
    let r = run_in(&dir, vec![published], true, &["publish", "review"]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(
        requests(&r),
        [
            "GET /v1/profile/items",
            "POST /v1/skills",
            "PATCH /v1/profile/items/review"
        ]
    );
    assert!(r.seen[2].body.get("visibility").is_none());
    assert!(r.out.contains("Updated setup review, version 2 (public)"), "{}", r.out);
}

#[test]
fn nothing_to_publish_and_no_catalog_send_no_skill() {
    let dir = new_dir("empty");
    let r = run_in(&dir, vec![], true, &["publish", "."]);
    assert_eq!(r.code, 2, "{}", r.out);
    assert!(r.seen.is_empty());
    assert!(r.err.contains("Found nothing to publish"), "{}", r.err);

    write(&dir, "review/SKILL.md", REVIEW);
    let r = run_in(&dir, vec![], false, &["publish", "review"]);
    assert_eq!(r.code, 1);
    assert_eq!(requests(&r), ["GET /v1/profile/items"]);
    assert!(r.err.contains("no catalog"), "{}", r.err);
}

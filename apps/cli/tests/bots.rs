//! `nexus bots` and `nexus policy bots` against a stand-in Gateway: what each command sends, what it prints, that it
//! follows the Gateway's whoami unless NEXUS_BOTS forces it on or off, and that a Gateway that does not serve bots yet (404 or 501) is said in words.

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
const ID: &str = "bot_ci";
const NEXUS: &str = "bot_nexus";

/// What the stand-in serves: every bot route, the contract's routes only (the rest 404), bots off (404 everywhere), or
/// the contract's 501 stubs.
#[derive(Clone, Copy, PartialEq)]
enum Gateway {
    Served,
    ContractOnly,
    Off,
    Stubs,
}

fn bot(id: &str, paused: bool) -> Value {
    let nexus = id == NEXUS;
    let mut bot = json!({
        "id": id, "kind": if nexus { "nexus" } else { "custom" }, "name": if nexus { "Nexus" } else { "CI Doctor" },
        "job": "Keep CI green\nand say why it broke", "ownerKind": "person", "ownerUserId": "usr_me",
        "agent": "claude-code", "pays": "plan", "runsOn": "cloud", "projects": ["storefront"], "skills": [],
        "connectors": [], "audience": "projects", "trust": "replies",
        "limits": { "runsPerHour": 20, "maxWorkers": 2 }, "grants": { "merge": false, "deploy": false },
        "paused": paused, "skippedCount": 0, "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T00:00:00Z",
    });
    if paused {
        bot["pausedReason"] = json!("owner");
    }
    bot
}

fn policy(team: Option<&str>) -> Value {
    let mut policy = json!({
        "scope": if team.is_some() { "team" } else { "organization" }, "enabled": true, "trustCap": "replies",
        "crossOwnerMessaging": true, "default": true,
    });
    if let Some(team) = team {
        policy["team"] = json!(team);
    }
    policy
}

fn answer(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).expect("status"), axum::Json(body)).into_response()
}

fn not_found() -> Response {
    answer(404, json!({ "error": { "message": "not found", "code": "not_found" } }))
}

fn route(gateway: Gateway, method: &str, path: &str, query: Option<&str>, body: &[u8]) -> Response {
    let bots = path == "/v1/bots" || path.starts_with("/v1/bots/") || path == "/v1/policies/bots";
    match gateway {
        Gateway::Off if bots => return not_found(),
        Gateway::Stubs if bots => {
            return answer(
                501,
                json!({ "error": { "message": "not served yet", "code": "not_ported" } }),
            );
        }
        _ => {}
    }
    // Whoami says bots are on (`features.bots`) unless they are off, where it leaves `bots` out.
    if path == "/v1/auth/whoami" {
        let mut features = json!({ "wiki": false, "apps": false, "agentSessionAudit": false });
        if gateway != Gateway::Off {
            features["bots"] = json!(true);
        }
        return answer(
            200,
            json!({ "kind": "person", "tenantId": "ten_acme", "userId": "usr_me", "features": features }),
        );
    }
    let sent: Value = serde_json::from_slice(body).unwrap_or_default();
    let one = format!("/v1/bots/{ID}");
    let nexus = format!("/v1/bots/{NEXUS}");
    let proposed = path.ends_with("/runs") || path.ends_with("/memory");
    if proposed && gateway == Gateway::ContractOnly {
        return not_found();
    }
    match (method, path) {
        ("GET", "/v1/bots") => answer(200, json!({ "bots": [bot(NEXUS, false), bot(ID, true)] })),
        ("POST", "/v1/bots") => {
            let mut created = bot(ID, false);
            created["name"] = sent["name"].clone();
            answer(201, created)
        }
        ("GET", path) if path == one => answer(200, bot(ID, false)),
        ("PATCH", path) if path == nexus && sent.get("name").is_some() => answer(
            409,
            json!({ "error": { "message": "Nexus can't be renamed", "code": "nexus_bot" } }),
        ),
        ("PATCH", path) if path == one => answer(200, bot(ID, false)),
        ("DELETE", path) if path == nexus => answer(
            409,
            json!({ "error": { "message": "Nexus can't be deleted", "code": "nexus_bot" } }),
        ),
        ("DELETE", path) if path == one => answer(200, json!({ "id": ID, "deleted": true })),
        ("POST", path) if path == format!("{one}/pause") => answer(200, bot(ID, true)),
        ("POST", path) if path == format!("{one}/resume") => answer(200, bot(ID, false)),
        ("POST", path) if path == format!("{one}/runs") => answer(
            201,
            json!({ "id": "run_1", "botId": ID, "chainId": "chn_1", "hop": 0, "status": "queued", "sessionIds": [],
                    "spendMicros": 0, "queuedAt": "2026-12-07T12:00:00Z" }),
        ),
        ("GET", path) if path == format!("{one}/runs") => answer(
            200,
            json!({ "runs": [{ "id": "run_1", "botId": ID, "chainId": "chn_1", "hop": 0, "status": "done",
                               "sessionIds": ["ses_1"], "spendMicros": 1_250_000, "queuedAt": "2026-12-07T12:00:00Z",
                               "outcomeLine": "CI green again" }] }),
        ),
        ("GET", path) if path == format!("{one}/memory") => answer(
            200,
            json!({ "items": [
                { "kind": "line", "botId": ID, "seq": 7, "line": "Ana owns the release calendar", "source": "run_1",
                  "trusted": false, "pinned": false, "createdAt": "2026-12-07T12:00:00Z" },
                { "kind": "summary", "level": 1, "index": 0, "fromSeq": 0, "toSeq": 6, "text": "CI broke twice on Fridays" },
            ] }),
        ),
        ("GET", "/v1/policies/bots") => match query.and_then(|query| query.strip_prefix("team=")) {
            Some("ghost") => not_found(),
            team => answer(200, policy(team)),
        },
        ("PUT", "/v1/policies/bots") => {
            let mut saved = policy(None);
            for (field, value) in sent.as_object().cloned().unwrap_or_default() {
                saved[field] = value;
            }
            saved["default"] = json!(false);
            answer(200, saved)
        }
        _ => not_found(),
    }
}

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    body: Value,
}

fn gateway(mode: Gateway) -> (String, Arc<Mutex<Vec<Seen>>>) {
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
                    let query = request.uri().query().map(String::from);
                    let bytes: Bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                        .await
                        .unwrap_or_default();
                    log.lock().expect("log").push(Seen {
                        method: method.clone(),
                        path: query
                            .as_ref()
                            .map_or_else(|| path.clone(), |query| format!("{path}?{query}")),
                        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
                    });
                    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {KEY}")) {
                        return answer(
                            401,
                            json!({ "error": { "message": "invalid API key", "code": "authentication_error" } }),
                        );
                    }
                    route(mode, &method, &path, query.as_deref(), &bytes)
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
    out: Vec<String>,
    err: String,
    seen: Vec<Seen>,
}

impl Run {
    fn text(&self) -> String {
        self.out.join("\n")
    }
}

/// `argv` against a stand-in in `mode`, with NEXUS_BOTS set to `switch` (None: unset).
fn run_with(mode: Gateway, switch: Option<&str>, argv: &[&str]) -> Run {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "nexus-bots-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let (url, seen) = gateway(mode);
    std::fs::create_dir_all(&dir).expect("dir");
    let config_path = dir.join("config.json");
    let config = json!({ "url": url, "apiKey": KEY, "kind": "cli", "org": "acme" });
    std::fs::write(&config_path, config.to_string()).expect("config");
    let capture = Capture(std::rc::Rc::new(Captured::default()));
    let mut env = HashMap::new();
    if let Some(switch) = switch {
        env.insert("NEXUS_BOTS".to_string(), switch.to_string());
    }
    let ctx = Context {
        config_path,
        io: Box::new(capture.clone()),
        color: false,
        env,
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
    let out = capture.0.out.borrow().clone();
    let err = capture.0.err.borrow().join("\n");
    Run { code, out, err, seen }
}

fn run(argv: &[&str]) -> Run {
    run_with(Gateway::Served, Some("on"), argv)
}

#[test]
fn unset_the_switch_follows_the_gateway_and_off_hides_bots() {
    // The Gateway's bots off: whoami leaves `bots` out, and the CLI is what it was before bots.
    let hidden = run_with(Gateway::Off, None, &["bots", "list"]);
    assert_ne!(hidden.code, 0);
    assert!(
        hidden.seen.iter().all(|seen| !seen.path.starts_with("/v1/bots")),
        "{:?}",
        hidden.seen
    );
    let policy = run_with(Gateway::Off, None, &["policy", "bots"]);
    assert_eq!(policy.code, 2);
    assert!(
        policy.seen.iter().all(|seen| seen.path == "/v1/auth/whoami"),
        "{:?}",
        policy.seen
    );
    let help = run_with(Gateway::Off, None, &["help"]);
    assert!(!help.text().contains("nexus bots"), "{}", help.text());
    assert!(
        help.seen.iter().all(|seen| seen.path != "/v1/auth/whoami"),
        "only nexus bots asks whoami: {:?}",
        help.seen
    );

    // The Gateway's bots on: whoami says so, and the commands are there without the switch.
    let listed = run_with(Gateway::Served, None, &["bots", "list"]);
    assert_eq!(listed.code, 0, "{}", listed.err);
    assert_eq!(listed.seen[0].path, "/v1/auth/whoami");
    assert!(listed.text().contains("CI Doctor"), "{}", listed.text());
    let policy = run_with(Gateway::Served, None, &["policy", "bots"]);
    assert_eq!(policy.code, 0, "{}", policy.err);
    let shown = run_with(Gateway::Served, None, &["bots", "--help"]);
    assert_eq!(shown.code, 0, "{}", shown.err);
    assert!(shown.text().contains("bots memory <id>"), "{}", shown.text());

    // NEXUS_BOTS=off hides them whatever the Gateway says, and asks neither whoami nor a bot route.
    for argv in [&["bots", "list"][..], &["policy", "bots"][..]] {
        let off = run_with(Gateway::Served, Some("off"), argv);
        assert_ne!(off.code, 0, "{argv:?}");
        assert!(
            off.seen
                .iter()
                .all(|seen| seen.path != "/v1/auth/whoami" && !seen.path.contains("bots")),
            "{argv:?}: {:?}",
            off.seen
        );
    }

    // NEXUS_BOTS=on shows them without asking whoami, even where the Gateway has them off.
    let forced = run_with(Gateway::Served, Some("on"), &["bots", "--help"]);
    assert_eq!(forced.code, 0, "{}", forced.err);
    assert!(forced.seen.is_empty());
    let refused = run_with(Gateway::Off, Some("on"), &["bots", "list"]);
    assert!(refused.err.contains("not available yet"), "{}", refused.err);
}

#[test]
fn list_show_pause_resume_and_delete_name_the_bot() {
    let listed = run(&["bots", "list"]);
    assert_eq!(listed.code, 0, "{}", listed.err);
    let text = listed.text();
    assert!(
        text.contains(&format!("{NEXUS}  Nexus  active  nexus  Keep CI green")),
        "{text}"
    );
    assert!(
        text.contains(&format!("{ID}  CI Doctor  paused (owner)  personal")),
        "{text}"
    );

    let json = run(&["bots", "list", "--json"]);
    let printed: Value = serde_json::from_str(&json.text()).expect("json");
    assert_eq!(printed["bots"][0]["id"], NEXUS);

    let shown = run(&["bots", "show", ID]);
    assert_eq!(shown.code, 0, "{}", shown.err);
    assert!(
        shown.text().contains("20 runs an hour, 2 workers at once"),
        "{}",
        shown.text()
    );

    let paused = run(&["bots", "pause", ID]);
    assert_eq!(paused.code, 0, "{}", paused.err);
    assert_eq!(
        (paused.seen[0].method.as_str(), paused.seen[0].path.as_str()),
        ("POST", "/v1/bots/bot_ci/pause")
    );
    assert!(paused.text().contains("Paused CI Doctor"));
    let resumed = run(&["bots", "resume", ID]);
    assert_eq!(resumed.seen[0].path, "/v1/bots/bot_ci/resume");
    assert!(resumed.text().contains("Resumed CI Doctor."));

    let unconfirmed = run(&["bots", "delete", ID]);
    assert_eq!(unconfirmed.code, 2);
    assert!(unconfirmed.seen.is_empty());
    let deleted = run(&["bots", "delete", ID, "--yes"]);
    assert_eq!(deleted.code, 0, "{}", deleted.err);
    assert_eq!(deleted.seen[0].method, "DELETE");

    let missing = run(&["bots", "show", "bot_missing"]);
    assert_eq!(missing.code, 1);
    assert!(missing.err.contains("No such bot bot_missing."), "{}", missing.err);
}

#[test]
fn create_without_agent_copies_the_nexus_bots_agent() {
    let created = run(&[
        "bots",
        "create",
        "--name",
        "CI Doctor",
        "--job",
        "Keep CI green",
        "--yes",
    ]);
    assert_eq!(created.code, 0, "{}", created.err);
    let posted: Vec<_> = created.seen.iter().filter(|seen| seen.method == "POST").collect();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].body["agent"], json!("claude-code"));

    let asked = run(&["bots", "create", "--name", "CI Doctor", "--job", "Keep CI green"]);
    assert_eq!(asked.code, 2);
    assert!(asked.seen.iter().all(|seen| seen.method == "GET"));
    assert!(asked.err.contains("running claude-code on cloud"), "{}", asked.err);
}

#[test]
fn create_asks_first_and_sends_nothing_until_confirmed() {
    let asked = run(&[
        "bots",
        "create",
        "--name",
        "CI Doctor",
        "--job",
        "Keep CI green",
        "--agent",
        "claude-code",
    ]);
    assert_eq!(asked.code, 2);
    assert!(asked.seen.is_empty());
    assert!(
        asked.err.contains("This creates \"CI Doctor\": your personal bot"),
        "{}",
        asked.err
    );
    assert!(asked.err.contains("--yes"), "{}", asked.err);

    let created = run(&[
        "bots",
        "create",
        "--name",
        "CI Doctor",
        "--job",
        "Keep CI green",
        "--agent",
        "claude-code",
        "--projects",
        "storefront, payments-api",
        "--private",
        "--max-workers",
        "1",
        "--yes",
    ]);
    assert_eq!(created.code, 0, "{}", created.err);
    assert_eq!(created.seen.len(), 1);
    assert_eq!(
        created.seen[0].body,
        json!({
            "name": "CI Doctor", "job": "Keep CI green", "ownerKind": "person", "agent": "claude-code",
            "runsOn": "cloud", "projects": ["storefront", "payments-api"], "audience": "private",
            "limits": { "runsPerHour": 20, "maxWorkers": 1 },
        })
    );
    assert!(created.text().contains(&format!("Created bot {ID}: CI Doctor")));

    for argv in [
        &["bots", "create", "--name", "x", "--yes"][..],
        &[
            "bots",
            "create",
            "--name",
            "x",
            "--job",
            "y",
            "--agent",
            "a",
            "--owner",
            "bot_nexus",
            "--yes",
        ],
        &[
            "bots", "create", "--name", "x", "--job", "y", "--agent", "a", "--trust", "admin", "--yes",
        ],
        &[
            "bots",
            "create",
            "--name",
            "x",
            "--job",
            "y",
            "--agent",
            "a",
            "--max-workers",
            "many",
            "--yes",
        ],
        &["bots", "edit", ID],
        &["bots", "show"],
        &["bots", "fly"],
    ] {
        let refused = run(argv);
        assert_eq!(refused.code, 2, "{argv:?}");
        assert!(refused.seen.is_empty(), "{argv:?}");
    }
}

#[test]
fn edit_keeps_the_other_limit_and_nexus_keeps_its_name() {
    let edited = run(&[
        "bots",
        "edit",
        ID,
        "--job",
        "Keep CI green",
        "--runs-per-hour",
        "5",
        "--model",
        "none",
    ]);
    assert_eq!(edited.code, 0, "{}", edited.err);
    let patch = edited.seen.iter().find(|seen| seen.method == "PATCH").expect("a patch");
    assert_eq!(
        patch.body,
        json!({ "job": "Keep CI green", "model": null, "limits": { "runsPerHour": 5, "maxWorkers": 2 } })
    );

    let renamed = run(&["bots", "edit", NEXUS, "--name", "Puck"]);
    assert_eq!(renamed.code, 1);
    assert!(
        renamed.err.contains("Nexus can't be deleted or renamed."),
        "{}",
        renamed.err
    );
    let deleted = run(&["bots", "delete", NEXUS, "--yes"]);
    assert!(deleted.err.contains("You can pause it"), "{}", deleted.err);
}

#[test]
fn run_logs_and_memory_read_the_bot() {
    let woke = run(&["bots", "run", ID, "--prompt", "Check last night's e2e"]);
    assert_eq!(woke.code, 0, "{}", woke.err);
    assert_eq!(woke.seen[0].path, "/v1/bots/bot_ci/runs");
    assert_eq!(woke.seen[0].body, json!({ "prompt": "Check last night's e2e" }));
    assert!(woke.text().contains("run run_1 is queued"), "{}", woke.text());

    let logs = run(&["bots", "logs", ID, "--limit", "5"]);
    assert_eq!(logs.seen[0].path, "/v1/bots/bot_ci/runs?limit=5");
    assert!(
        logs.text().contains("run_1  done  1 session  $1.25  CI green again"),
        "{}",
        logs.text()
    );

    let memory = run(&["bots", "memory", ID, "--search", "release"]);
    assert_eq!(memory.seen[0].path, "/v1/bots/bot_ci/memory?q=release");
    assert!(
        memory
            .text()
            .contains("7  2026-12-07T12:00:00Z  Ana owns the release calendar  (untrusted)"),
        "{}",
        memory.text()
    );
    assert!(
        memory.text().contains("0-6  (summary)  CI broke twice on Fridays"),
        "{}",
        memory.text()
    );
}

#[test]
fn a_gateway_that_does_not_serve_bots_yet_says_so() {
    for mode in [Gateway::Off, Gateway::Stubs] {
        for argv in [
            &["bots", "list"][..],
            &["bots", "show", ID],
            &["bots", "pause", ID],
            &["bots", "create", "--name", "x", "--job", "y", "--agent", "a", "--yes"],
            &["policy", "bots"],
        ] {
            let refused = run_with(mode, Some("on"), argv);
            assert_eq!(refused.code, 1, "{argv:?}");
            assert!(
                refused.err.contains("Bots are not available yet"),
                "{argv:?}: {}",
                refused.err
            );
        }
    }
    let json = run_with(Gateway::Stubs, Some("on"), &["bots", "list", "--json"]);
    assert!(
        json.err.contains("bots_unavailable") || json.text().contains("bots_unavailable"),
        "{}",
        json.err
    );

    // The bot reads, but its runs are not served yet: not a missing bot.
    let logs = run_with(Gateway::ContractOnly, Some("on"), &["bots", "logs", ID]);
    assert_eq!(logs.code, 1);
    assert!(logs.err.contains("not available yet"), "{}", logs.err);
    assert!(logs.err.contains("GET /v1/bots/bot_ci/runs"), "{}", logs.err);
}

#[test]
fn the_bots_policy_reads_and_sets() {
    let shown = run(&["policy", "bots"]);
    assert_eq!(shown.code, 0, "{}", shown.err);
    assert_eq!(shown.seen[0].path, "/v1/policies/bots");
    assert!(shown.text().contains("on, Nexus included"), "{}", shown.text());
    assert!(shown.text().contains("The default: nobody has chosen."));

    let team = run(&["policy", "bots", "show", "--team", "web"]);
    assert_eq!(team.seen[0].path, "/v1/policies/bots?team=web");
    assert!(team.text().contains("team web"), "{}", team.text());
    let ghost = run(&["policy", "bots", "--team", "ghost"]);
    assert!(ghost.err.contains("No such team ghost."), "{}", ghost.err);

    let set = run(&[
        "policy",
        "bots",
        "set",
        "--trust-cap",
        "ask_first",
        "--cross-owner-messaging",
        "off",
    ]);
    assert_eq!(set.code, 0, "{}", set.err);
    assert_eq!(set.seen[0].method, "PUT");
    assert_eq!(
        set.seen[0].body,
        json!({ "trustCap": "ask_first", "crossOwnerMessaging": false })
    );
    assert!(set.text().contains("Saved the Bots policy."));

    for argv in [
        &["policy", "bots", "set"][..],
        &["policy", "bots", "set", "--enabled", "maybe"],
        &["policy", "bots", "drop"],
    ] {
        let refused = run(argv);
        assert_eq!(refused.code, 2, "{argv:?}");
        assert!(refused.seen.is_empty(), "{argv:?}");
    }
}

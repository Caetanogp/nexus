//! `nexus members remove` against a stand-in Gateway (`members.test.ts`): it finds the person by email or user id, asks
//! before it removes, and sends no DELETE for an unknown email, a refusal or a dry run.
//!
//! `nexus members invite` into an organization with no free seat: an owner is asked to buy seats (`--add-seats`
//! answers yes), anyone else is told who can add them, and nothing is sent without a yes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use nexus_cli::{Capture, Captured, Context, run_cli};
use serde_json::{Value, json};

const KEY: &str = "nx_members";

/// Each request's method, path and JSON body.
type Log = Arc<Mutex<Vec<(String, String, Value)>>>;

/// The stand-in organization: whether the key may buy seats (`org.billing`), and whether Nexus sets its seats.
#[derive(Clone, Copy)]
struct Org {
    billing: bool,
    grant: bool,
}

const OWNER: Org = Org {
    billing: true,
    grant: false,
};

fn answer(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).expect("status"), axum::Json(body)).into_response()
}

fn no_free_seat(can_buy: bool) -> Response {
    answer(
        409,
        json!({ "error": { "message": "no seat is free", "type": "conflict", "code": "no_free_seat",
            "nexus": { "needed": 1, "free": 0, "pending": 1, "available": 0, "canBuy": can_buy } } }),
    )
}

/// `POST /v1/orgs/invitations`, by the first email: `full@` needs a seat, `race@` finds its seat gone at the send
/// (the next dry run says so), `gone@` too but the next dry run fails, `card@` has its card declined for the seat,
/// `stuck@` needs a seat nobody can buy.
/// `dry_runs` is how many dry runs came before this call.
fn invitations(body: &Value, org: Org, dry_runs: usize) -> Response {
    let email = body.pointer("/emails/0").and_then(Value::as_str).unwrap_or("");
    let dry_run = body.get("dryRun") == Some(&json!(true));
    let buy = body.get("addSeats") == Some(&json!(true));
    // `stuck@`: a paid plan that cannot add seats now.
    let can_buy = !org.grant && email != "stuck@acme.test";
    let racing = matches!(email, "race@acme.test" | "gone@acme.test");
    let needed = if racing && dry_runs == 0 { 0 } else { 1 };
    if dry_run && email == "gone@acme.test" && dry_runs > 0 {
        return answer(
            500,
            json!({ "error": { "message": "try again", "type": "server_error" } }),
        );
    }
    if dry_run {
        return answer(
            200,
            json!({ "dryRun": true, "role": "member", "checkedClerk": true, "toSend": 1,
                "results": [{ "email": email, "status": "would_invite" }], "counts": { "would_invite": 1 },
                "seats": { "limit": 3, "free": 1, "pending": 1, "available": 0, "needed": needed, "canBuy": can_buy,
                    "perSeatUsd": "5.00", "amountDueUsd": "3.21", "interval": "month" } }),
        );
    }
    if !buy {
        return no_free_seat(can_buy);
    }
    if !org.billing {
        return answer(
            403,
            json!({ "error": { "message": "buying seats needs billing", "type": "forbidden", "code": "seats_need_billing" } }),
        );
    }
    if email == "card@acme.test" {
        return answer(
            402,
            json!({ "error": { "message": "the card was declined", "type": "payment_required", "code": "payment_failed" } }),
        );
    }
    answer(
        200,
        json!({ "dryRun": false, "role": "member", "checkedClerk": true, "toSend": 1, "seatsAdded": 1,
            "results": [{ "email": email, "status": "sent", "invitationId": "inv_1" }], "counts": { "sent": 1 } }),
    )
}

fn route(method: &str, path: &str, body: &Value, org: Org, dry_runs: usize) -> Response {
    match (method, path) {
        ("GET", "/v1/tenants/me") => answer(
            200,
            json!({ "role": if org.billing { "owner" } else { "admin" },
                "permissions": if org.billing { json!(["members.invite", "org.billing"]) } else { json!(["members.invite"]) } }),
        ),
        ("GET", "/v1/orgs/seats") => answer(
            200,
            json!({ "limit": 3, "source": if org.grant { "grant" } else { "stripe" }, "assigned": 2, "free": 1, "members": [] }),
        ),
        ("POST", "/v1/orgs/invitations") => invitations(body, org, dry_runs),
        ("POST", "/v1/orgs/members/usr_gone/recover") => no_free_seat(true),
        ("GET", "/v1/orgs/members") => answer(
            200,
            json!({ "members": [
                { "userId": "usr_ada", "email": "ada@acme.test", "role": "owner", "joinedAt": "2026-10-01T00:00:00.000Z" },
                { "userId": "usr_bob", "email": "Bob@acme.test", "role": "member", "joinedAt": "2026-10-02T00:00:00.000Z" },
                { "userId": "usr_dee", "email": "dee@acme.test", "role": "admin", "joinedAt": "2026-10-03T00:00:00.000Z" },
            ] }),
        ),
        ("DELETE", "/v1/orgs/members/usr_bob") => answer(200, json!({ "removed": true })),
        ("DELETE", "/v1/orgs/members/usr_ada") => answer(
            409,
            json!({ "error": { "message": "the owner cannot be removed; transfer ownership first", "type": "conflict", "code": "owner_role" } }),
        ),
        // The key is Dee's own.
        ("DELETE", "/v1/orgs/members/usr_dee") => answer(
            409,
            json!({ "error": { "message": "you cannot remove yourself; ask another owner or admin", "type": "conflict", "code": "self_removal" } }),
        ),
        _ => answer(
            404,
            json!({ "error": { "message": "no such endpoint", "type": "not_found" } }),
        ),
    }
}

fn gateway(org: Org) -> (String, Log) {
    let seen: Log = Arc::default();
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
                    let bytes = to_bytes(request.into_body(), 1 << 16).await.expect("body");
                    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    let dry_runs = {
                        let mut log = log.lock().expect("log");
                        let dry_runs = log
                            .iter()
                            .filter(|(_, _, seen)| seen.get("dryRun") == Some(&json!(true)))
                            .count();
                        log.push((method.clone(), path.clone(), body.clone()));
                        dry_runs
                    };
                    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {KEY}")) {
                        return answer(
                            401,
                            json!({ "error": { "message": "invalid API key", "type": "authentication_error" } }),
                        );
                    }
                    route(&method, &path, &body, org, dry_runs)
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
    deletes: Vec<String>,
    /// The bodies of each `POST /v1/orgs/invitations`, in order.
    invitations: Vec<Value>,
}

/// Run `argv`; `terminal` is what a person types on a terminal, `None` without one.
fn run(argv: &[&str], terminal: Option<&str>) -> Run {
    run_in(OWNER, argv, terminal)
}

fn run_in(org: Org, argv: &[&str], terminal: Option<&str>) -> Run {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "nexus-members-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let (url, seen) = gateway(org);
    std::fs::create_dir_all(&dir).expect("dir");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        json!({ "url": url, "apiKey": KEY, "org": "acme" }).to_string(),
    )
    .expect("config");
    let capture = Capture(std::rc::Rc::new(Captured {
        stdin: terminal.unwrap_or_default().to_string(),
        ..Captured::default()
    }));
    let ctx = Context {
        config_path,
        io: Box::new(capture.clone()),
        color: false,
        env: HashMap::new(),
        poll_ms: Some(0),
        hostname: None,
        cwd: dir,
        interactive: terminal.is_some(),
        exe_path: None,
        columns: None,
        picker: false,
    };
    let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
    let code = run_cli(&argv, &ctx);
    let seen = seen.lock().expect("seen");
    let deletes = seen
        .iter()
        .filter(|(method, _, _)| method == "DELETE")
        .map(|(_, path, _)| path.clone())
        .collect();
    let invitations = seen
        .iter()
        .filter(|(method, path, _)| method == "POST" && path == "/v1/orgs/invitations")
        .map(|(_, _, body)| body.clone())
        .collect();
    Run {
        code,
        out: capture.0.out.borrow().join("\n"),
        err: capture.0.err.borrow().join("\n"),
        deletes,
        invitations,
    }
}

/// Whether each invitation call was a dry run, and whether it bought seats.
fn calls(run: &Run) -> Vec<(bool, bool)> {
    run.invitations
        .iter()
        .map(|body| {
            (
                body.get("dryRun") == Some(&json!(true)),
                body.get("addSeats") == Some(&json!(true)),
            )
        })
        .collect()
}

#[test]
fn add_seats_buys_the_seat_and_sends() {
    let sent = run(&["members", "invite", "full@acme.test", "--add-seats"], None);
    assert_eq!(sent.code, 0, "{}{}", sent.out, sent.err);
    assert_eq!(calls(&sent), [(true, false), (false, true)]);
    assert_eq!(sent.invitations[1]["expect"], json!(1));
    assert!(
        sent.out.contains(
            "Inviting full@acme.test needs 1 more seat. Each seat is $5 a month. You pay $3.21 today, prorated."
        ),
        "{}",
        sent.out
    );
    assert!(sent.out.contains("Added 1 seat to the plan."), "{}", sent.out);
}

#[test]
fn on_a_terminal_it_asks_before_it_buys_a_seat() {
    let declined = run(&["members", "invite", "full@acme.test"], Some("\n"));
    assert_eq!(declined.code, 1);
    assert!(
        declined.out.contains("Add 1 seat for $3.21 today and invite? [y/N]"),
        "{}",
        declined.out
    );
    assert!(declined.err.contains("Nothing was sent."), "{}", declined.err);
    assert_eq!(calls(&declined), [(true, false)]);
    let confirmed = run(&["members", "invite", "full@acme.test"], Some("y\n"));
    assert_eq!(confirmed.code, 0, "{}{}", confirmed.out, confirmed.err);
    assert_eq!(calls(&confirmed), [(true, false), (false, true)]);
}

#[test]
fn without_a_terminal_or_add_seats_nothing_is_sent() {
    let refused = run(&["members", "invite", "full@acme.test"], None);
    assert_eq!(refused.code, 1);
    assert!(refused.err.contains("No seat is free."), "{}", refused.err);
    assert!(refused.err.contains("--add-seats"), "{}", refused.err);
    assert_eq!(calls(&refused), [(true, false)]);
    let json = run(&["members", "invite", "full@acme.test", "--json"], Some("y\n"));
    assert_eq!(json.code, 1);
    assert_eq!(calls(&json), [(true, false)]);
}

#[test]
fn someone_who_cannot_buy_seats_is_told_who_can() {
    let admin = Org {
        billing: false,
        grant: false,
    };
    let refused = run_in(admin, &["members", "invite", "full@acme.test", "--add-seats"], None);
    assert_eq!(refused.code, 1);
    assert!(
        refused.err.contains("No seat is free. Ask an owner to add seats."),
        "{}",
        refused.err
    );
    assert_eq!(calls(&refused), [(true, false)]);
    let grant = Org {
        billing: true,
        grant: true,
    };
    let refused = run_in(grant, &["members", "invite", "full@acme.test", "--add-seats"], None);
    assert_eq!(refused.code, 1);
    assert!(
        refused
            .err
            .contains("Your plan's seats are all in use. Contact us to add seats."),
        "{}",
        refused.err
    );
    assert_eq!(calls(&refused), [(true, false)]);
    let stuck = run(&["members", "invite", "stuck@acme.test", "--add-seats"], None);
    assert_eq!(stuck.code, 1);
    assert!(
        stuck
            .err
            .contains("Your plan can't add seats right now. Check Billing."),
        "{}",
        stuck.err
    );
    assert_eq!(calls(&stuck), [(true, false)]);
}

#[test]
fn a_seat_taken_before_the_send_asks_again_then_buys_it() {
    let sent = run(&["members", "invite", "race@acme.test", "--add-seats"], None);
    assert_eq!(sent.code, 0, "{}{}", sent.out, sent.err);
    // The refusal has no prices: a fresh dry run gives them.
    assert_eq!(
        calls(&sent),
        [(true, false), (false, false), (true, false), (false, true)]
    );
    assert!(sent.out.contains("You pay $3.21 today, prorated."), "{}", sent.out);
    let refused = run(&["members", "invite", "race@acme.test"], None);
    assert_eq!(refused.code, 1);
    assert!(refused.err.contains("No seat is free."), "{}", refused.err);
    assert_eq!(calls(&refused), [(true, false), (false, false), (true, false)]);
    // The fresh dry run failed: the question still goes, with no price.
    let unpriced = run(&["members", "invite", "gone@acme.test", "--add-seats"], None);
    assert_eq!(unpriced.code, 0, "{}{}", unpriced.out, unpriced.err);
    assert!(
        unpriced.out.contains("You pay a prorated amount today."),
        "{}",
        unpriced.out
    );
}

#[test]
fn a_declined_card_sends_nothing() {
    let declined = run(&["members", "invite", "card@acme.test", "--add-seats"], None);
    assert_eq!(declined.code, 1);
    assert!(declined.err.contains("the card was declined"), "{}", declined.err);
    assert_eq!(calls(&declined), [(true, false), (false, true)]);
}

#[test]
fn a_recovery_with_no_free_seat_says_so() {
    let refused = run(&["members", "recover", "usr_gone"], None);
    assert_eq!(refused.code, 1);
    assert!(
        refused
            .err
            .contains("This organization has no free seat. Ask its owner to add one."),
        "{}",
        refused.err
    );
}

#[test]
fn an_email_finds_the_member_and_removes_them_with_yes() {
    let removed = run(&["members", "remove", "BOB@acme.test", "--yes"], None);
    assert_eq!(removed.code, 0, "{}{}", removed.out, removed.err);
    assert_eq!(removed.deletes, ["/v1/orgs/members/usr_bob"]);
    assert!(removed.out.contains("Removed Bob@acme.test"), "{}", removed.out);
    assert!(removed.out.contains("nexus members recover usr_bob"), "{}", removed.out);
    let json = run(&["members", "remove", "usr_bob", "--yes", "--json"], None);
    assert_eq!(
        serde_json::from_str::<Value>(&json.out).expect("json"),
        json!({ "removed": true, "userId": "usr_bob", "email": "Bob@acme.test" })
    );
}

#[test]
fn an_unknown_email_errors_and_sends_no_delete() {
    let unknown = run(&["members", "remove", "cy@acme.test", "--yes"], None);
    assert_eq!(unknown.code, 1);
    assert!(unknown.err.contains("cy@acme.test is not a member"), "{}", unknown.err);
    assert!(unknown.deletes.is_empty());
}

#[test]
fn without_a_terminal_it_needs_yes_and_sends_no_delete() {
    let refused = run(&["members", "remove", "bob@acme.test"], None);
    assert_eq!(refused.code, 2);
    assert!(
        refused.err.contains("nexus members remove bob@acme.test --yes"),
        "{}",
        refused.err
    );
    assert!(refused.deletes.is_empty());
    let usage = run(&["members", "remove"], None);
    assert_eq!(usage.code, 2);
    assert!(usage.deletes.is_empty());
}

#[test]
fn on_a_terminal_it_asks_and_only_yes_removes() {
    let declined = run(&["members", "remove", "bob@acme.test"], Some("\n"));
    assert_eq!(declined.code, 1);
    assert!(declined.out.contains("[y/N]"), "{}", declined.out);
    assert!(declined.out.contains("Nothing changed."), "{}", declined.out);
    assert!(declined.deletes.is_empty());
    let confirmed = run(&["members", "remove", "bob@acme.test"], Some("y\n"));
    assert_eq!(confirmed.code, 0, "{}{}", confirmed.out, confirmed.err);
    assert_eq!(confirmed.deletes, ["/v1/orgs/members/usr_bob"]);
}

#[test]
fn a_dry_run_sends_no_delete() {
    let dry = run(&["members", "remove", "bob@acme.test", "--dry-run"], None);
    assert_eq!(dry.code, 0, "{}", dry.err);
    assert!(dry.out.contains("Dry run: nothing changed."), "{}", dry.out);
    assert!(
        dry.out.contains("Bob@acme.test (member) would be removed"),
        "{}",
        dry.out
    );
    assert!(dry.deletes.is_empty());
    let owner = run(&["members", "remove", "usr_ada", "--dry-run", "--json"], None);
    assert_eq!(
        serde_json::from_str::<Value>(&owner.out).expect("json"),
        json!({ "dryRun": true, "userId": "usr_ada", "email": "ada@acme.test", "role": "owner" })
    );
    assert!(owner.deletes.is_empty());
}

#[test]
fn gateway_refusing_the_owner_says_what_to_do() {
    let owner = run(&["members", "remove", "ada@acme.test", "--yes"], None);
    assert_eq!(owner.code, 1);
    assert!(owner.err.contains("Transfer ownership"), "{}", owner.err);
}

#[test]
fn gateway_refusing_a_self_removal_says_what_to_do() {
    let herself = run(&["members", "remove", "dee@acme.test", "--yes"], None);
    assert_eq!(herself.code, 1);
    assert!(herself.err.contains("Ask another owner or admin"), "{}", herself.err);
}

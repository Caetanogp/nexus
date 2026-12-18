//! Signing in is enough under Gateway's device trust (`GET /v1/devices` answers `trust: "gateway"`): `nexus auth login`
//! registers this computer, and a run without a key registers it. Every computer, a new one too, keeps asking for
//! approvals until `nexus devices trust gateway`, and Phone control is off until the person turns it on. Under
//! approvals signing in registers only the person's first device, which Gateway trusts at once; any other computer
//! pairs.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use nexus_cli::{Capture, Captured, Context, run_cli};
use nexus_client::e2e::{self, DeviceKey};
use nexus_workbench::session_sync::{KeyStore, approver};
use serde_json::{Value, json};

/// A Gateway with one person's devices, under `trust`.
struct Fake {
    trust: Mutex<&'static str>,
    devices: Mutex<Vec<Value>>,
    /// Each request's method, path and JSON body.
    seen: Mutex<Vec<(String, String, Value)>>,
    /// `GET /v1/devices` is refused.
    refuse_devices: bool,
}

impl Fake {
    fn new(trust: &'static str) -> Arc<Fake> {
        Arc::new(Fake {
            trust: Mutex::new(trust),
            devices: Mutex::default(),
            seen: Mutex::default(),
            refuse_devices: false,
        })
    }

    fn registrations(&self) -> usize {
        self.seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|(method, path, _)| method == "POST" && path == "/v1/devices")
            .count()
    }

    fn answer(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let trust = *self.trust.lock().expect("trust");
        match (method, path) {
            ("POST", "/v1/auth/device") => (
                200,
                json!({ "user_code": "ABCD-EFGH", "device_code": "dc_1", "interval": 0, "expires_in": 60 }),
            ),
            ("POST", "/v1/auth/token") => (
                200,
                json!({
                    "access_token": "nxc_person",
                    "tenant": { "id": "ten_acme", "slug": "acme", "name": "Acme" },
                    "user": { "id": "user_ada", "email": "ada@example.com" },
                    "role": "owner",
                }),
            ),
            ("GET", "/v1/auth/whoami") => (
                200,
                json!({ "kind": "person", "userId": "user_ada", "tenantId": "ten_acme" }),
            ),
            ("GET", "/v1/devices") if self.refuse_devices => (
                403,
                json!({ "error": { "message": "devices are unavailable", "type": "permission_error" } }),
            ),
            ("GET", "/v1/devices") => (
                200,
                json!({ "trust": trust, "devices": *self.devices.lock().expect("devices") }),
            ),
            ("POST", "/v1/devices") => {
                // Gateway trusts a device at once under its own trust, and under approvals the person's first one;
                // any other waits.
                let mut devices = self.devices.lock().expect("devices");
                let first = !devices.iter().any(|device| device["state"] == "trusted");
                let state = if trust == "gateway" || first {
                    "trusted"
                } else {
                    "pending"
                };
                let at = devices
                    .iter()
                    .position(|device| device["encryptionKey"] == body["encryptionKey"]);
                let device = json!({
                    "id": format!("dev_{}", at.unwrap_or(devices.len())),
                    "name": body["name"],
                    "encryptionKey": body["encryptionKey"],
                    "signingKey": body["signingKey"],
                    "state": state,
                    "createdAt": time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .expect("time"),
                });
                match at {
                    Some(at) => devices[at] = device.clone(),
                    None => devices.push(device.clone()),
                }
                (201, device)
            }
            _ => (
                404,
                json!({ "error": { "message": "no such endpoint", "type": "not_found" } }),
            ),
        }
    }
}

fn serve(fake: Arc<Fake>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut words = line.split_whitespace();
            let method = words.next().unwrap_or_default().to_string();
            let path = words.next().unwrap_or_default().to_string();
            let mut length = 0;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).is_err() {
                    break;
                }
                let header = header.trim();
                if header.is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let (status, answer) = fake.answer(&method, &path, &body);
            fake.seen.lock().expect("seen").push((method, path, body));
            let answer = answer.to_string();
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    url
}

/// A folder of the CLI's own: its config, device key file and session sync stores.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        let dir = std::env::temp_dir().join(format!("nexus-sign-in-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        Home(dir)
    }

    fn signed_in(url: &str) -> Home {
        let home = Home::new();
        std::fs::write(
            home.0.join("config.json"),
            json!({ "url": url, "apiKey": "nxc_person", "kind": "cli" }).to_string(),
        )
        .expect("config");
        home
    }

    fn context(&self, captured: &Rc<Captured>) -> Context {
        Context {
            config_path: self.0.join("config.json"),
            io: Box::new(Capture(captured.clone())),
            color: false,
            // The key stays in the folder, never the person's keychain.
            env: HashMap::from([("NEXUS_DEVICE_KEY_STORE".to_string(), "file".to_string())]),
            poll_ms: Some(0),
            hostname: Some("laptop".into()),
            cwd: self.0.clone(),
            interactive: false,
            exe_path: None,
            columns: None,
            picker: false,
        }
    }

    /// One `nexus` command: its exit code, stdout and stderr.
    fn nexus(&self, argv: &[&str]) -> (i32, String, String) {
        let captured = Rc::new(Captured::default());
        let ctx = self.context(&captured);
        let argv: Vec<String> = argv.iter().map(|arg| arg.to_string()).collect();
        let code = run_cli(&argv, &ctx);
        let out = captured.out.borrow().join("\n");
        let err = captured.err.borrow().join("\n");
        (code, out, err)
    }

    fn json(&self, argv: &[&str]) -> Value {
        // The messages name the command only, not what it returned: a command's output can hold account details.
        let (code, out, _) = self.nexus(argv);
        assert!(code == 0 || code == 1, "{argv:?} did not exit 0 or 1");
        serde_json::from_str(&out).unwrap_or_else(|_| panic!("{argv:?} printed no JSON"))
    }

    fn has_key(&self) -> bool {
        self.0.join("device-keys.json").exists()
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn login(home: &Home, url: &str) -> (i32, String, String) {
    home.nexus(&["auth", "login", "--url", url, "--no-browser"])
}

/// `nexus devices control --json` on a computer where `nexus devices serve` is neither installed nor running.
fn control_json(enabled: bool, trust: &str) -> Value {
    json!({
        "enabled": enabled,
        "remoteControlConsent": null,
        "trust": trust,
        "serve": { "installed": false, "running": false, "folders": 0 },
    })
}

#[test]
fn under_gateway_trust_signing_in_registers_this_computer_and_waits_for_the_opt_in() {
    let fake = Fake::new("gateway");
    let url = serve(fake.clone());
    let home = Home::new();
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert!(out.contains("Signed in to acme"), "{out}");
    // A new computer keeps asking for approvals until the person opts in.
    assert!(out.contains("keeps asking for approvals"), "{out}");
    assert!(out.contains("nexus devices trust gateway"), "{out}");
    assert!(!out.contains("nexus devices serve --install"), "{out}");
    assert!(!home.path().join("Library/LaunchAgents").exists());
    assert!(!home.path().join(".config/systemd").exists());
    assert_eq!(fake.registrations(), 1);
    assert!(home.has_key());
    let registered = fake.devices.lock().expect("devices")[0].clone();
    assert_eq!(registered["name"], "nexus CLI on laptop");
    assert_eq!(registered["state"], "trusted");

    assert_eq!(
        home.json(&["devices", "trust", "--json"]),
        json!({ "trust": "gateway", "follows": "approvals", "registration": null })
    );
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "approvals")
    );

    // The person opts in. Signing in again registers nothing new.
    let opted = home.json(&["devices", "trust", "gateway", "--json"]);
    assert_eq!(opted["follows"], "gateway");
    let (code, out, _) = login(&home, &url);
    assert_eq!(code, 0);
    assert!(out.contains("This computer is a trusted device."), "{out}");
    // One line suggests the phone's way in. Nothing is installed.
    assert!(out.contains("run `nexus devices serve --install`"), "{out}");
    assert_eq!(fake.registrations(), 1);

    // Phone control stays off until the person turns it on, and an explicit off sticks.
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "gateway")
    );
    home.nexus(&["devices", "control", "on"]);
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(true, "gateway")
    );
    home.nexus(&["devices", "control", "off"]);
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "gateway")
    );
    // `pair` has nothing left to do and does not wait.
    let paired = home.json(&["devices", "pair", "--json"]);
    assert_eq!(paired["status"], "trusted");
    assert_eq!(paired["confirmed"], true);
    assert_eq!(fake.registrations(), 1);
}

/// Another of the person's devices, in `state`, that Gateway lists.
fn another_device(fake: &Fake, state: &str) {
    let key = DeviceKey::generate();
    fake.devices.lock().expect("devices").push(json!({
        "id": "dev_phone",
        "name": "Phone",
        "encryptionKey": e2e::b64u(&key.encryption_key()),
        "signingKey": e2e::b64u(&key.signing_key()),
        "state": state,
        "createdAt": "2026-11-20T10:00:00Z",
    }));
}

#[test]
fn under_approvals_signing_in_makes_the_first_device_trusted_with_no_pairing() {
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::new();
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        out.contains("This computer is your first trusted device, so nobody needs to approve it."),
        "{out}"
    );
    assert_eq!(fake.registrations(), 1);
    assert!(home.has_key());
    let registered = fake.devices.lock().expect("devices")[0].clone();
    assert_eq!(registered["name"], "nexus CLI on laptop");
    assert_eq!(registered["state"], "trusted");
    // `pair` has nothing left to do: a first device has no approver to confirm.
    let paired = home.json(&["devices", "pair", "--json"]);
    assert_eq!(paired["status"], "trusted");
    assert_eq!(paired["confirmed"], true);
    // Signing in again registers nothing: this computer is trusted now, so it is not a first device.
    let (code, out, _) = home.nexus(&["auth", "login", "--url", &url, "--no-browser", "--json"]);
    assert_eq!(code, 0);
    let answer: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(answer["thisComputer"], "approvals");
    assert_eq!(fake.registrations(), 1);
}

#[test]
fn under_approvals_signing_in_registers_nothing_when_another_device_is_trusted_or_revoked() {
    for state in ["trusted", "revoked"] {
        let fake = Fake::new("approvals");
        another_device(&fake, state);
        let url = serve(fake.clone());
        let home = Home::new();
        let (code, out, err) = login(&home, &url);
        assert_eq!(code, 0, "{out} {err}");
        assert!(
            out.contains("Your organization approves new devices. Run nexus devices pair"),
            "{state}: {out}"
        );
        assert_eq!(fake.registrations(), 0, "{state}");
        assert!(!home.has_key(), "{state}: the keychain is not touched");
    }
}

/// `nexus devices serve` at a terminal on a computer with no key, with `stdin` to answer the offer.
fn serve_at_terminal(home: &Home, stdin: &str) -> (i32, String, String) {
    let captured = Rc::new(Captured {
        stdin: stdin.to_string(),
        ..Captured::default()
    });
    let mut ctx = home.context(&captured);
    ctx.interactive = true;
    let code = run_cli(&["devices".to_string(), "serve".to_string()], &ctx);
    let out = captured.out.borrow().join("\n") + &captured.written.borrow();
    let err = captured.err.borrow().join("\n");
    (code, out, err)
}

#[test]
fn serve_without_a_key_offers_to_pair_the_first_device_and_registers_only_on_yes() {
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    // No, and end of input (a closed or piped stdin), both register nothing.
    for stdin in ["n\n", ""] {
        let (code, out, err) = serve_at_terminal(&home, stdin);
        assert_eq!(code, 1, "{stdin:?}: {out} {err}");
        assert!(out.contains("Make it your first trusted device now?"), "{out}");
        assert!(err.contains("has no device key"), "{err}");
        assert_eq!(fake.registrations(), 0, "{stdin:?}");
        assert!(!home.has_key(), "{stdin:?}");
    }

    // Yes pairs it as `nexus auth login` does: the same registration, which Gateway trusts as the first device.
    let client = nexus_cli::client::Client::new(nexus_cli::client::ClientOptions {
        api_key: Some("nxc_person".into()),
        ..nexus_cli::client::ClientOptions::new(&url)
    });
    let captured = Rc::new(Captured::default());
    let ctx = home.context(&captured);
    let directory = json!({ "trust": "approvals", "devices": [] });
    let registered =
        nexus_cli::this_computer::pair_first_device(&client, &ctx, &url, "nexus CLI on laptop", &directory)
            .expect("registered");
    assert_eq!(
        registered.registration,
        nexus_cli::this_computer::Registration::FirstDevice
    );
    assert!(registered.key.is_some());
    assert_eq!(fake.registrations(), 1);
}

#[test]
fn serve_without_a_key_does_not_offer_pairing_when_another_device_is_trusted() {
    let fake = Fake::new("approvals");
    another_device(&fake, "trusted");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    let (code, out, err) = serve_at_terminal(&home, "y\n");
    assert_eq!(code, 1, "{out} {err}");
    assert!(!out.contains("first trusted device"), "{out}");
    assert!(err.contains("has no device key"), "{err}");
    assert_eq!(fake.registrations(), 0);
}

#[test]
fn a_first_device_registration_that_gateway_keeps_pending_waits_and_says_so() {
    // Another device became trusted between the read and the registration: Gateway decides, and this one waits.
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    another_device(&fake, "trusted");
    let client = nexus_cli::client::Client::new(nexus_cli::client::ClientOptions {
        api_key: Some("nxc_person".into()),
        ..nexus_cli::client::ClientOptions::new(&url)
    });
    let captured = Rc::new(Captured::default());
    let ctx = home.context(&captured);
    let read_before = json!({ "trust": "approvals", "devices": [] });
    let registered =
        nexus_cli::this_computer::pair_first_device(&client, &ctx, &url, "nexus CLI on laptop", &read_before)
            .expect("registered");
    assert_eq!(registered.registration, nexus_cli::this_computer::Registration::Waiting);
    assert!(registered.key.is_none());
}

#[test]
fn under_approvals_signing_in_points_to_pairing_and_leaves_phone_control_off() {
    let fake = Fake::new("approvals");
    another_device(&fake, "trusted");
    let url = serve(fake.clone());
    let home = Home::new();
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        out.contains("Your organization approves new devices. Run nexus devices pair"),
        "{out}"
    );
    assert_eq!(fake.registrations(), 0);
    assert!(!out.contains("nexus devices serve"));
    assert!(!home.has_key(), "the keychain is not touched under approvals");
    // Phone control stays off until the person turns it on.
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "approvals")
    );
    home.nexus(&["devices", "control", "on"]);
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(true, "approvals")
    );
    // There is no Gateway trust to opt in to.
    let (code, _, err) = home.nexus(&["devices", "trust", "gateway"]);
    assert_eq!(code, 1);
    assert!(err.contains("Your organization approves new devices"), "{err}");
}

#[test]
fn a_failed_registration_never_fails_the_sign_in() {
    let fake = Arc::new(Fake {
        refuse_devices: true,
        ..Arc::into_inner(Fake::new("gateway")).expect("fake")
    });
    let url = serve(fake.clone());
    let home = Home::new();
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        out.contains("This computer did not register for session sync (devices are unavailable). Run nexus devices pair to try again."),
        "{out}"
    );
    let (code, out, _) = home.nexus(&["auth", "login", "--url", &url, "--no-browser", "--json"]);
    assert_eq!(code, 0);
    let answer: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(answer["thisComputer"], "failed");
}

#[test]
fn pairing_under_gateway_trust_registers_a_key_left_pending_from_approvals_and_finishes() {
    let fake = Fake::new("approvals");
    another_device(&fake, "trusted");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    let pending = home.json(&["devices", "pair", "--no-wait", "--json"]);
    assert_eq!(pending["status"], "pending");
    // The organization moves to Gateway's trust: `pair` registers the same key again, and nobody approves it. This
    // computer still waits for the person's opt-in.
    *fake.trust.lock().expect("trust") = "gateway";
    let (code, out, err) = home.nexus(&["devices", "pair"]);
    assert_eq!(code, 1, "{out} {err}");
    assert!(err.contains("nexus devices trust gateway"), "{err}");
    home.nexus(&["devices", "trust", "gateway"]);
    let (code, out, err) = home.nexus(&["devices", "pair"]);
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        out.contains("This computer is a trusted device: nexus CLI on laptop"),
        "{out}"
    );
    assert!(out.contains("nobody needs to approve it"), "{out}");
    assert_eq!(fake.registrations(), 2);
    assert_eq!(fake.devices.lock().expect("devices").len(), 2, "the same key");
}

/// What a run does at its start with no key: whether it got one, and the lines it said.
fn run_start(home: &Home, url: &str, token: &str, interactive: bool) -> (bool, String) {
    let captured = Rc::new(Captured::default());
    let mut ctx = home.context(&captured);
    ctx.interactive = interactive;
    let said = std::cell::RefCell::new(Vec::<String>::new());
    let key =
        nexus_cli::this_computer::for_run(&ctx, url, token, &|line: &str| said.borrow_mut().push(line.to_string()));
    let said = said.borrow().join("\n");
    (key.is_some(), said)
}

fn requests(fake: &Fake) -> usize {
    fake.seen.lock().expect("seen").len()
}

#[test]
fn a_run_without_a_key_registers_under_gateway_trust_and_points_to_pairing_under_approvals() {
    for (trust, registers) in [("gateway", true), ("approvals", false)] {
        let fake = Fake::new(trust);
        let url = serve(fake.clone());
        let home = Home::signed_in(&url);
        let (key, said) = run_start(&home, &url, "nxc_person", true);
        assert_eq!(key, registers, "{trust}");
        assert_eq!(fake.registrations(), usize::from(registers), "{trust}");
        if registers {
            // Registered, and this computer waits for the person's opt-in.
            assert!(said.contains("nexus devices trust gateway"), "{said}");
        } else {
            assert!(said.contains("Run `nexus devices pair`"), "{said}");
            assert!(!home.has_key());
        }
    }
}

#[test]
fn a_remembered_answer_costs_a_run_no_request_and_no_line() {
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    let (key, said) = run_start(&home, &url, "nxc_person", true);
    assert!(!key);
    assert!(said.contains("not paired yet"), "{said}");
    let asked = requests(&fake);
    for interactive in [true, false] {
        let (key, said) = run_start(&home, &url, "nxc_person", interactive);
        assert!(!key);
        assert_eq!(said, "", "said once per answer");
        assert_eq!(requests(&fake), asked, "Gateway is not asked again");
    }
    // A new sign-in goes through `nexus auth login`, which forgets the answer (`a_sign_in_clears_the_remembered_answer`).
    // Nothing is derived from the token itself.
    let remembered = std::fs::read_to_string(home.path().join("device-registration.json")).unwrap_or_default();
    assert!(
        !remembered.contains("nxc_person") && !remembered.contains("token"),
        "{remembered}"
    );
}

#[test]
fn a_non_interactive_run_stays_quiet() {
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    let (key, said) = run_start(&home, &url, "nxc_person", false);
    assert!(!key);
    assert_eq!(said, "");
}

#[test]
fn a_sign_in_clears_the_remembered_answer() {
    let fake = Fake::new("approvals");
    let url = serve(fake.clone());
    let home = Home::signed_in(&url);
    run_start(&home, &url, "nxc_person", true);
    // The organization moves to Gateway's trust: a run still goes by what it remembers…
    *fake.trust.lock().expect("trust") = "gateway";
    let (key, _) = run_start(&home, &url, "nxc_person", true);
    assert!(!key);
    assert_eq!(fake.registrations(), 0);
    // …until the person signs in again, which registers this computer and forgets the old answer.
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert_eq!(fake.registrations(), 1);
    let remembered = std::fs::read_to_string(home.path().join("device-registration.json")).unwrap_or_default();
    assert!(!remembered.contains(&url), "{remembered}");
}

#[test]
fn a_gateway_that_does_not_answer_lets_the_run_start_without_sync() {
    // Connections queue on this socket, and nobody answers them.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let home = Home::signed_in(&url);
    let started = std::time::Instant::now();
    let (key, said) = run_start(&home, &url, "nxc_person", true);
    assert!(!key, "the agent starts without sync");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(said.contains("did not answer, so this run does not sync"), "{said}");
    drop(listener);
}

/// Makes this computer one that relied on approvals: the person confirmed its approver here.
fn relied_on_approvals(home: &Home, url: &str) {
    let (a, b) = (DeviceKey::generate(), DeviceKey::generate());
    let message = e2e::approval_message("dev_b", &b.encryption_key(), &b.signing_key()).expect("message");
    let row = |id: &str, key: &DeviceKey, approver: Option<(&str, String)>| {
        json!({
            "id": id,
            "name": id,
            "encryptionKey": e2e::b64u(&key.encryption_key()),
            "signingKey": e2e::b64u(&key.signing_key()),
            "state": "trusted",
            "approvedBy": approver.as_ref().map(|(by, _)| by),
            "approvalSignature": approver.as_ref().map(|(_, signature)| signature),
        })
    };
    let devices = [
        row("dev_a", &a, None),
        row("dev_b", &b, Some(("dev_a", e2e::b64u(&a.sign(&message))))),
    ];
    let keys = KeyStore::open(&home.path().join("session-sync-keys.sqlite3")).expect("keys");
    approver::confirm(&keys, &approver::owner(url, "user_ada"), &devices, &b, "dev_a").expect("confirmed");
}

#[test]
fn a_computer_that_relied_on_approvals_follows_gateway_trust_only_after_it_opts_in() {
    let fake = Fake::new("gateway");
    let url = serve(fake.clone());
    let home = Home::new();
    relied_on_approvals(&home, &url);
    let (code, out, err) = login(&home, &url);
    assert_eq!(code, 0, "{out} {err}");
    assert!(out.contains("keeps asking for approvals"), "{out}");
    assert!(out.contains("nexus devices trust gateway"), "{out}");
    assert_eq!(
        home.json(&["devices", "trust", "--json"]),
        json!({ "trust": "gateway", "follows": "approvals", "registration": null })
    );
    // Phone control follows the trust this computer follows: approvals, so off.
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "approvals")
    );
    let (code, out, _) = home.nexus(&["devices", "control"]);
    assert_eq!(code, 0);
    assert!(out.contains("nexus devices trust gateway"), "{out}");

    let opted = home.json(&["devices", "trust", "gateway", "--json"]);
    assert_eq!(opted["follows"], "gateway");
    assert_eq!(opted["registration"], "trusted");
    // Phone control stays off until the person turns it on.
    assert_eq!(
        home.json(&["devices", "control", "--json"]),
        control_json(false, "gateway")
    );
}

//! `nexus devices serve` against a stand-in Gateway that keeps the computer routes as Gateway does: devices under
//! Gateway's trust, presence, the request inbox, claims and replies. The service's own engine, `GatewayBackend` and
//! `nexus_client::e2e` do the rest. The phone's side is sealed here, as `sealComputerRequest` seals it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use nexus_client::e2e::{self, DeviceKey};
use nexus_workbench::computer::Invitation;
use nexus_workbench::session_sync::Identity;
use nexus_workbench::session_sync::control_loop::{
    device_grants, regrant_device, revoke_device_grant, set_cli_control,
};
use serde_json::{Value, json};
use sha2::Digest as _;

use super::*;

const TENANT: &str = "ten_acme";
const PERSON: &str = "user_ada";
const NAME: &str = "nexus CLI on test";

/// The stand-in Gateway's state.
struct Fake {
    devices: Mutex<Vec<Value>>,
    presences: Mutex<HashMap<String, Value>>,
    /// Each request: its computer, id, state, envelope, hash and reply.
    requests: Mutex<Vec<Value>>,
    inbox_reads: Mutex<usize>,
    /// `gateway` or `approvals`, as `GET /v1/devices` names it.
    trust: Mutex<&'static str>,
    /// The phones' sealed connection requests, and the decisions this computer published.
    pairings: Mutex<Vec<Value>>,
    decisions: Mutex<Vec<Value>>,
    /// The status and body of `GET /v1/orgs/settings`.
    settings: Mutex<(u16, Value)>,
}

/// A device that `approver` approved, as Gateway lists it under approvals.
fn approved(id: &str, key: &DeviceKey, approver: (&str, &DeviceKey)) -> Value {
    let mut listed = device(id, key, "trusted");
    let message = e2e::approval_message(id, &key.encryption_key(), &key.signing_key()).expect("approval");
    listed["approvedBy"] = json!(approver.0);
    listed["approvalSignature"] = json!(e2e::b64u(&approver.1.sign(&message)));
    listed
}

fn device(id: &str, key: &DeviceKey, state: &str) -> Value {
    json!({
        "id": id,
        "kind": "device",
        "name": id,
        "state": state,
        "encryptionKey": e2e::b64u(&key.encryption_key()),
        "signingKey": e2e::b64u(&key.signing_key()),
        "createdAt": "2026-11-30T10:00:00Z",
    })
}

impl Fake {
    fn answer(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match (method, parts.as_slice()) {
            ("GET", ["v1", "auth", "whoami"]) => {
                (200, json!({ "kind": "person", "userId": PERSON, "tenantId": TENANT }))
            }
            ("GET", ["v1", "devices"]) => (
                200,
                json!({ "trust": *self.trust.lock().expect("trust"), "devices": *self.devices.lock().expect("devices") }),
            ),
            ("GET", ["v1", "devices", _, "pairing-requests"]) => {
                let rows: Vec<Value> = self
                    .pairings
                    .lock()
                    .expect("pairings")
                    .iter()
                    .map(|envelope| json!({ "state": "pending", "envelope": envelope }))
                    .collect();
                (200, json!({ "requests": rows }))
            }
            ("POST", ["v1", "devices", _, "pairing-requests", _, "finish"]) => {
                self.decisions.lock().expect("decisions").push(body);
                (200, json!({ "state": "finished" }))
            }
            ("GET", ["v1", "orgs", "settings"]) => self.settings.lock().expect("settings").clone(),
            ("GET", ["v1", "computers"]) => {
                let presences: Vec<Value> = self.presences.lock().expect("presences").values().cloned().collect();
                (200, json!({ "computers": presences }))
            }
            ("PUT", ["v1", "computers", computer, "presence"]) => {
                self.presences
                    .lock()
                    .expect("presences")
                    .insert(computer.to_string(), body);
                (200, json!({}))
            }
            ("GET", ["v1", "computers", computer, "requests", "inbox"]) => {
                *self.inbox_reads.lock().expect("reads") += 1;
                let rows: Vec<Value> = self
                    .requests
                    .lock()
                    .expect("requests")
                    .iter()
                    .filter(|row| row["computer"] == *computer && row["state"] == "queued")
                    .cloned()
                    .collect();
                (200, json!({ "requests": rows }))
            }
            ("POST", ["v1", "computers", _, "requests", id, step @ ("claim" | "reply")]) => {
                let mut requests = self.requests.lock().expect("requests");
                let Some(row) = requests.iter_mut().find(|row| row["id"] == *id) else {
                    return (
                        404,
                        json!({ "error": { "code": "computer_request_not_found", "message": "gone" } }),
                    );
                };
                if *step == "claim" {
                    row["state"] = json!("claimed");
                    (200, json!({ "claimed": true }))
                } else {
                    row["state"] = json!("replied");
                    row["reply"] = body;
                    (200, json!({}))
                }
            }
            _ => (404, json!({ "error": { "code": "not_found", "message": "not found" } })),
        }
    }

    fn row(&self, id: &str) -> Value {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .find(|row| row["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// Serves `fake` on a free port, on its own thread, and answers its address.
fn serve(fake: Arc<Fake>) -> String {
    let (ready, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
                let fake = fake.clone();
                async move {
                    let method = request.method().to_string();
                    let path = request.uri().path().to_string();
                    let bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                        .await
                        .unwrap_or_default();
                    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                    let (status, answer) = fake.answer(&method, &path, body);
                    (
                        axum::http::StatusCode::from_u16(status).expect("status"),
                        [("content-type", "application/json")],
                        answer.to_string(),
                    )
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            ready.send(listener.local_addr().expect("addr").port()).expect("ready");
            axum::serve(listener, app).await.expect("serve");
        });
    });
    format!("http://127.0.0.1:{}", port.recv().expect("port"))
}

/// What a signed message frames: the domain, the scope and each part, length-prefixed.
fn frame(domain: &str, scope: &Value, parts: &[String]) -> String {
    let mut text = format!("{domain}\n");
    for part in [&scope["gateway"], &scope["tenantId"], &scope["personId"]]
        .into_iter()
        .map(|value| value.as_str().unwrap_or_default().to_string())
        .chain(parts.iter().cloned())
    {
        text.push_str(&format!("{}:{part}", part.len()));
    }
    text
}

fn b64u(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .expect("base64url")
}

/// A presence as a runner signs it.
fn signed_presence(scope: &Value, computer: &str, runner: (&str, &DeviceKey), enabled: bool) -> Value {
    let now = nexus_workbench::now_ms();
    let (expires, caps) = (now + 45_000, ["changes", "projects", "settings", "start"]);
    let message = frame(
        "nexus-computer-presence-v1",
        scope,
        &[
            computer.into(),
            runner.0.into(),
            "Desktop".into(),
            "1".into(),
            now.to_string(),
            expires.to_string(),
            enabled.to_string(),
            caps.join(","),
        ],
    );
    json!({"version":1,"scope":scope,"computerId":computer,"runnerDeviceId":runner.0,"name":"Desktop","generation":1,
        "issuedAt":now,"expiresAt":expires,"enabled":enabled,"capabilities":caps,
        "signature":e2e::b64u(&runner.1.sign(&message))})
}

/// Whether `presence` carries a valid signature of `runner`, over the fields the phone checks.
fn presence_signed_by(presence: &Value, runner: &DeviceKey) -> bool {
    let mut caps: Vec<String> = presence["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .map(|cap| cap.as_str().expect("capability").to_string())
        .collect();
    caps.sort();
    let text = |name: &str| presence[name].to_string().trim_matches('"').to_string();
    let message = frame(
        "nexus-computer-presence-v1",
        &presence["scope"],
        &[
            text("computerId"),
            text("runnerDeviceId"),
            text("name"),
            text("generation"),
            text("issuedAt"),
            text("expiresAt"),
            text("enabled"),
            caps.join(","),
        ],
    );
    e2e::verify(
        &runner.signing_key(),
        &message,
        &b64u(presence["signature"].as_str().expect("signature")),
    )
}

/// The world of one test: the stand-in Gateway, this computer's folders and keys, a phone, and a stand-in agent.
struct World {
    fake: Arc<Fake>,
    url: String,
    root: PathBuf,
    cli: DeviceKey,
    phone: DeviceKey,
    places: Places,
    agent: PathBuf,
    marker: PathBuf,
}

impl World {
    fn new() -> World {
        let root = std::env::temp_dir().join(format!("nexus-devices-serve-{}", uuid::Uuid::new_v4()));
        let config = root.join("config");
        for dir in [config.join("computer"), root.join("repo"), root.join("bin")] {
            std::fs::create_dir_all(&dir).expect("dir");
        }
        let (cli, phone) = (DeviceKey::generate(), DeviceKey::generate());
        let fake = Arc::new(Fake {
            devices: Mutex::new(vec![
                device("dev_cli", &cli, "trusted"),
                device("dev_phone", &phone, "trusted"),
            ]),
            presences: Mutex::default(),
            requests: Mutex::default(),
            inbox_reads: Mutex::default(),
            trust: Mutex::new("gateway"),
            pairings: Mutex::default(),
            decisions: Mutex::default(),
            settings: Mutex::new((200, json!({ "sessionContent": "user" }))),
        });
        let url = serve(fake.clone());
        // The person opted in to Gateway's trust on this computer and turned Phone control on.
        let keys = config.join("session-sync-keys.sqlite3");
        KeyStore::open(&keys)
            .expect("keys")
            .trust_gateway(&nexus_workbench::session_sync::approver::owner(&url, PERSON))
            .expect("opted in");
        let identity = Identity {
            scope: crate::session_log::scope(&url, TENANT),
            user: PERSON.into(),
        };
        set_cli_control(
            &Store::open(&config.join("session-log.sqlite3")).expect("log"),
            &identity,
            true,
        )
        .expect("Phone control on");
        let agent = root.join("bin").join("claude");
        // A stand-in Claude Code: it notes each start, and a session's process waits on its input as the real one does.
        nexus_workbench::process::write_fake_script(
            &agent,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$NEXUS_TEST_MARKER\"\ncase \" $* \" in\n  *\" --session-id \"*) cat > /dev/null ;;\nesac\nexit 0\n",
        );
        World {
            places: Places {
                dir: config.join("computer"),
                log: config.join("session-log.sqlite3"),
                keys,
                home: root.clone(),
                desktop: None,
                // These tests drive the service through the fake Gateway's mailbox.
                legacy_mailbox: true,
            },
            marker: root.join("agent-starts.txt"),
            fake,
            url,
            cli,
            phone,
            agent,
            root,
        }
    }

    fn identity(&self) -> Identity {
        Identity {
            scope: crate::session_log::scope(&self.url, TENANT),
            user: PERSON.into(),
        }
    }

    fn add_folder(&self) -> String {
        let store = Store::open(&self.places.store()).expect("store");
        store
            .add_project(&self.root.join("repo"), nexus_workbench::now_ms())
            .expect("folder")
            .id
    }

    /// The service's workbench over the stand-in Gateway, with the stand-in agent.
    async fn serving(&self) -> Serving {
        open(self.host().await, &self.places, NAME).await.expect("open")
    }

    /// A world where the organization approves new devices: this computer is the root, and it approved the phone.
    fn approvals() -> World {
        let world = World::new();
        *world.fake.trust.lock().expect("trust") = "approvals";
        *world.fake.devices.lock().expect("devices") = vec![
            device("dev_cli", &world.cli, "trusted"),
            approved("dev_phone", &world.phone, ("dev_cli", &world.cli)),
        ];
        set_cli_control(&Store::open(&world.places.log).expect("log"), &world.identity(), true)
            .expect("Phone control on");
        world
    }

    /// The service's host over the stand-in Gateway, with the stand-in agent.
    async fn host(&self) -> ServeHost {
        let client = Client::new(ClientOptions {
            api_key: Some("token".into()),
            ..ClientOptions::new(&self.url)
        });
        let keys = Arc::new(KeyStore::open(&self.places.keys).expect("keys"));
        let backend = GatewayBackend::connect(
            client.clone(),
            self.identity().scope,
            DeviceKey::from_secret_bytes(&self.cli.secret_bytes()),
            keys,
            true,
        )
        .await
        .expect("backend");
        let env = HashMap::from([
            ("PATH".to_string(), std::env::var("PATH").unwrap_or_default()),
            ("HOME".to_string(), self.root.to_string_lossy().into_owned()),
            (
                "NEXUS_TEST_MARKER".to_string(),
                self.marker.to_string_lossy().into_owned(),
            ),
        ]);
        ServeHost::new(
            Arc::new(backend),
            client,
            &self.url,
            "token",
            env,
            self.places.dir.clone(),
        )
        .starting_directly(self.agent.clone())
    }

    /// Waits for this computer's presence, as the service published it.
    async fn presence(&self, enabled: bool) -> Value {
        until("the service's presence", || {
            self.fake
                .presences
                .lock()
                .expect("presences")
                .values()
                .find(|presence| presence["runnerDeviceId"] == "dev_cli" && presence["enabled"] == enabled)
                .cloned()
        })
        .await
    }

    /// Queues a request sealed by `sender` for the computer `presence` names, as the phone does. Answers its id.
    fn ask(&self, presence: &Value, sender: (&str, &DeviceKey), operation: Value) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let scope = &presence["scope"];
        let computer = presence["computerId"].as_str().expect("computer").to_string();
        let generation = presence["generation"].as_i64().expect("generation");
        let now = nexus_workbench::now_ms();
        let expires = now
            + if operation["kind"] == "startSession" {
                15_000
            } else {
                30_000
            };
        let payload = json!({"version":1,"kind":"computerRequest","scope":scope,"computerId":computer,"id":id,
            "senderDeviceId":sender.0,"runnerDeviceId":"dev_cli","generation":generation,"issuedAt":now,
            "expiresAt":expires,"operation":operation});
        let key = e2e::ContentKey::generate(0);
        let locked = e2e::b64u(&key.lock_for(&id, "dev_cli", &self.cli.encryption_key()).expect("lock"));
        let sealed = e2e::b64u(
            &key.seal_event(&id, 0, &serde_json::to_vec(&payload).expect("payload"))
                .expect("seal"),
        );
        let message = frame(
            "nexus-computer-request-v1",
            scope,
            &[
                computer.clone(),
                id.clone(),
                sender.0.into(),
                "dev_cli".into(),
                generation.to_string(),
                now.to_string(),
                expires.to_string(),
                locked.clone(),
                sealed.clone(),
            ],
        );
        let signature = e2e::b64u(&sender.1.sign(&message));
        let hash = e2e::b64u(&sha2::Sha256::digest(
            format!("{message}{}:{signature}", signature.len()).as_bytes(),
        ));
        let envelope = json!({"version":1,"scope":scope,"computerId":computer,"id":id,"senderDeviceId":sender.0,
            "runnerDeviceId":"dev_cli","generation":generation,"issuedAt":now,"expiresAt":expires,
            "lockedKey":locked,"sealed":sealed,"signature":signature});
        self.fake.requests.lock().expect("requests").push(json!({
            "computer": computer, "id": id, "state": "queued", "envelope": envelope, "requestHash": hash,
        }));
        id
    }

    /// The reply to `id`, opened with the phone's key.
    async fn reply(&self, id: &str) -> Value {
        let row = until("the service's reply", || {
            let row = self.fake.row(id);
            (row["state"] == "replied").then_some(row)
        })
        .await;
        let reply = &row["reply"];
        let key = self
            .phone
            .unlock_content_key(id, 0, "dev_phone", &b64u(reply["lockedKey"].as_str().expect("locked")))
            .expect("the reply is locked for the phone");
        let opened = key
            .open_event(id, 0, &b64u(reply["sealed"].as_str().expect("sealed")))
            .expect("open");
        serde_json::from_slice::<Value>(&opened).expect("payload")["result"].clone()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Polls `found` for up to 30 seconds: a presence is published again every 15.
async fn until<T>(what: &str, found: impl Fn() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(value) = found() {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not come");
}

/// Runs the service beside `steps`, then stops it.
async fn beside(
    world: &World,
    serving: &Serving,
    said: &Mutex<Vec<String>>,
    steps: impl std::future::Future<Output = ()>,
) {
    let (stop, stopping) = watch::channel(false);
    let say = |line: &str| said.lock().expect("said").push(line.to_string());
    tokio::join!(run(serving, &world.places, stopping, &say), async move {
        steps.await;
        let _ = stop.send(true);
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trusted_phone_starts_a_headless_session_in_a_folder_the_person_added() {
    let world = World::new();
    let folder = world.add_folder();
    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    beside(&world, &serving, &said, async {
        // The presence is this computer's, signed with its device key, so the phone lists it.
        let presence = world.presence(true).await;
        assert!(presence_signed_by(&presence, &world.cli));
        assert_eq!(presence["name"], NAME);
        assert_eq!(presence["scope"]["tenantId"], TENANT);
        let phone = ("dev_phone", &world.phone);

        let described = world.ask(&presence, phone, json!({ "kind": "describeProjects" }));
        let projects = world.reply(&described).await;
        assert_eq!(projects["kind"], "projects");
        let choice = &projects["projects"][0];
        assert_eq!(choice["id"], folder);
        assert_eq!(choice["name"], "repo");
        assert_eq!(choice["settings"]["agent"], "claude");
        assert!(projects["projects"][1].is_null(), "only the folders the person added");

        let started = world.ask(
            &presence,
            phone,
            json!({"kind":"startSession","projectId":folder,"revision":choice["revision"],"text":"Fix the flaky test"}),
        );
        let created = world.reply(&started).await;
        assert_eq!(created["kind"], "created");
        assert_eq!(created["origin"]["kind"], "computer");
        assert_eq!(created["origin"]["name"], NAME);
        // The engine started the agent headless, in stream-json, on its own conversation id.
        let starts = until("the agent's start", || {
            std::fs::read_to_string(&world.marker)
                .ok()
                .filter(|starts| starts.contains("--session-id"))
        })
        .await;
        assert!(starts.contains("stream-json"));
        let line = until("the service's line", || {
            said.lock()
                .expect("said")
                .iter()
                .find(|line| line.starts_with("Your phone started a Claude Code session"))
                .cloned()
        })
        .await;
        assert!(line.contains("nexus claude --resume "));
    })
    .await;
    let threads = serving.workbench.threads().expect("threads");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].project_id, folder);
    // Under Gateway's trust the phone needed no connection code.
    let store = Store::open(&world.places.store()).expect("store");
    assert!(device_grants(&store, &world.identity()).expect("grants").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoked_or_unapproved_phone_is_refused() {
    let world = World::new();
    world.add_folder();
    let (gone, waiting) = (DeviceKey::generate(), DeviceKey::generate());
    world.fake.devices.lock().expect("devices").extend([
        device("dev_gone", &gone, "revoked"),
        device("dev_waiting", &waiting, "pending"),
    ]);
    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    beside(&world, &serving, &said, async {
        let presence = world.presence(true).await;
        let describe = || json!({ "kind": "describeProjects" });
        let revoked = world.ask(&presence, ("dev_gone", &gone), describe());
        let unapproved = world.ask(&presence, ("dev_waiting", &waiting), describe());
        let trusted = world.ask(&presence, ("dev_phone", &world.phone), describe());
        // The trusted phone's reply proves a pass read the inbox after the others were queued.
        assert_eq!(world.reply(&trusted).await["kind"], "projects");
        assert_eq!(
            world.fake.row(&revoked)["state"],
            "queued",
            "never claimed nor answered"
        );
        assert_eq!(world.fake.row(&unapproved)["state"], "queued");
    })
    .await;
    assert!(serving.workbench.threads().expect("threads").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn under_gateway_trust_a_device_revoked_here_is_refused_until_granted_again() {
    let world = World::new();
    let folder = world.add_folder();
    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    let phone = ("dev_phone", &world.phone);
    let describe = || json!({ "kind": "describeProjects" });
    beside(&world, &serving, &said, async {
        let presence = world.presence(true).await;
        // `nexus devices phone revoke`: the phone had no grant here, and is refused all the same.
        let store = Store::open(&world.places.store()).expect("store");
        assert!(!revoke_device_grant(&store, &world.identity(), "dev_phone").expect("revoke"));
        let refused = world.ask(&presence, phone, describe());
        assert_eq!(world.reply(&refused).await["code"], "device_not_connected");

        // `nexus devices phone grant`: it is let back in.
        regrant_device(&store, &world.identity(), "dev_phone").expect("grant");
        let again = world.ask(&presence, phone, describe());
        assert_eq!(world.reply(&again).await["projects"][0]["id"], folder);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_phone_control_off_the_service_takes_no_request_until_it_is_on() {
    let world = World::new();
    let folder = world.add_folder();
    let log = Store::open(&world.places.log).expect("log");
    set_cli_control(&log, &world.identity(), false).expect("off");
    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    beside(&world, &serving, &said, async {
        let off = world.presence(false).await;
        let refused = world.ask(&off, ("dev_phone", &world.phone), json!({ "kind": "describeProjects" }));
        tokio::time::sleep(Duration::from_millis(4500)).await;
        assert_eq!(
            *world.fake.inbox_reads.lock().expect("reads"),
            0,
            "the inbox is not read"
        );
        assert_eq!(world.fake.row(&refused)["state"], "queued");

        // `nexus devices control on`: the service follows, under a new generation.
        set_cli_control(&log, &world.identity(), true).expect("on");
        let on = world.presence(true).await;
        assert!(on["generation"].as_i64() > off["generation"].as_i64());
        let taken = world.ask(&on, ("dev_phone", &world.phone), json!({ "kind": "describeProjects" }));
        assert_eq!(world.reply(&taken).await["projects"][0]["id"], folder);
        assert_eq!(
            world.fake.row(&refused)["state"],
            "queued",
            "a request of the old generation never runs"
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn while_the_desktop_app_answers_here_the_service_stays_out_of_the_list() {
    let mut world = World::new();
    world.add_folder();
    // The desktop app's store on this computer names its computer, and its presence says it answers the phone.
    let desktop = uuid::Uuid::new_v4().to_string();
    let store = world.root.join("desktop").join("workbench.sqlite3");
    std::fs::create_dir_all(store.parent().expect("dir")).expect("dir");
    let db = rusqlite::Connection::open(&store).expect("desktop store");
    db.execute_batch(
        "create table computer_identity(id integer primary key, computer_id text not null, name text not null);",
    )
    .expect("table");
    db.execute("insert into computer_identity values(1,?1,'Desktop')", [&desktop])
        .expect("identity");
    drop(db);
    assert_eq!(desktop_computer(&store).as_deref(), Some(desktop.as_str()));
    world.places.desktop = Some(store);
    let desktop_key = DeviceKey::generate();
    world
        .fake
        .devices
        .lock()
        .expect("devices")
        .push(device("dev_desktop", &desktop_key, "trusted"));
    let scope = json!({ "gateway": world.url, "tenantId": TENANT, "personId": PERSON });
    world.fake.presences.lock().expect("presences").insert(
        desktop.clone(),
        signed_presence(&scope, &desktop, ("dev_desktop", &desktop_key), true),
    );

    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    beside(&world, &serving, &said, async {
        until("the service's line", || {
            said.lock()
                .expect("said")
                .iter()
                .any(|line| line == YIELDS)
                .then_some(())
        })
        .await;
        assert!(!serving.host.serving());
        tokio::time::sleep(Duration::from_secs(3)).await;
        let listed = world.fake.presences.lock().expect("presences").clone();
        assert!(
            listed.values().all(|presence| presence["runnerDeviceId"] != "dev_cli"),
            "the service published no presence"
        );
        assert_eq!(*world.fake.inbox_reads.lock().expect("reads"), 0);
    })
    .await;
}

/// The host's subscription check against a Gateway whose organization settings answer `status` and `body`. Each call
/// gets its own Gateway: a successful settings read is shared for 30 s by every client of one credential on one Gateway
/// (`nexus-client`'s `shared_read.rs`), so a second answer on the same Gateway would not be read.
async fn subscriptions_check_against(status: u16, body: Value) -> std::result::Result<bool, String> {
    use nexus_workbench::api::Machine as _;

    let world = World::new();
    *world.fake.settings.lock().expect("settings") = (status, body);
    let machine = ServeMachine {
        home: world.root.clone(),
        host: Arc::new(world.host().await),
    };
    machine.subscriptions_check().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_or_failed_subscription_check_says_why_and_a_real_no_reads_as_before() {
    let message = json!({ "error": { "code": "rate_limited", "message": "more than 600 requests a minute" } });
    for status in [429, 503] {
        let error = subscriptions_check_against(status, message.clone())
            .await
            .expect_err("a refused check is not the policy");
        assert!(error.contains(&format!("HTTP {status}")), "{error}");
        assert!(!error.contains("turned off"), "{error}");
    }
    // The answer has no setting: the check failed, the organization did not say no.
    assert!(
        subscriptions_check_against(200, json!({ "sessionContent": "user" }))
            .await
            .is_err()
    );
    for allowed in [false, true] {
        assert_eq!(
            subscriptions_check_against(200, json!({ "agentSubscriptions": allowed })).await,
            Ok(allowed)
        );
    }
}

/// Whether `invitation` is signed by `key` over the fields the kit's `phoneInvitationMessage` frames.
fn invitation_signed(invitation: &Invitation, key: &DeviceKey) -> bool {
    let scope = serde_json::to_value(&invitation.scope).expect("scope");
    let message = frame(
        &format!("nexus-phone-invitation-v{}", invitation.version),
        &scope,
        &[
            invitation.invite_id.clone(),
            invitation.computer_id.clone(),
            invitation.computer_name.clone(),
            invitation.inviter_device_id.clone(),
            invitation.encryption_key.clone(),
            invitation.signing_key.clone(),
            invitation.expires_at.to_string(),
            e2e::b64u(&sha2::Sha256::digest(b64u(&invitation.secret))),
        ],
    );
    e2e::verify(&key.signing_key(), &message, &b64u(&invitation.signature))
}

/// The phone's sealed request for `invitation`, as the kit's `sealPhonePairing` seals it after a scan.
fn phone_pairing(invitation: &Invitation, phone: (&str, &DeviceKey)) -> Value {
    let id = uuid::Uuid::new_v4().to_string();
    let scope = serde_json::to_value(&invitation.scope).expect("scope");
    let expires = invitation.expires_at;
    let payload = json!({"version":1,"kind":"phonePairing","scope":scope,"id":id,"inviteId":invitation.invite_id,
        "computerId":invitation.computer_id,"inviterDeviceId":invitation.inviter_device_id,"senderDeviceId":phone.0,
        "expiresAt":expires,"secret":invitation.secret,"encryptionKey":e2e::b64u(&phone.1.encryption_key()),
        "signingKey":e2e::b64u(&phone.1.signing_key())});
    let public: [u8; 32] = b64u(&invitation.encryption_key).try_into().expect("public key");
    let key = e2e::ContentKey::generate(0);
    let locked = e2e::b64u(&key.lock_for(&id, &invitation.inviter_device_id, &public).expect("lock"));
    let sealed = e2e::b64u(
        &key.seal_event(&id, 0, &serde_json::to_vec(&payload).expect("payload"))
            .expect("seal"),
    );
    let message = frame(
        "nexus-phone-pairing-v1",
        &scope,
        &[
            id.clone(),
            invitation.invite_id.clone(),
            invitation.inviter_device_id.clone(),
            phone.0.into(),
            expires.to_string(),
            locked.clone(),
            sealed.clone(),
        ],
    );
    json!({"version":1,"scope":scope,"id":id,"inviteId":invitation.invite_id,
        "inviterDeviceId":invitation.inviter_device_id,"senderDeviceId":phone.0,"expiresAt":expires,
        "lockedKey":locked,"sealed":sealed,"signature":e2e::b64u(&phone.1.sign(&message))})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn under_approvals_only_a_phone_this_computer_connected_starts_sessions() {
    let world = World::approvals();
    let folder = world.add_folder();
    let serving = world.serving().await;
    // `nexus devices phone` beside the running service.
    let connecting = attach(world.host().await, &world.places).expect("attach");
    let said = Mutex::new(Vec::new());
    let phone = ("dev_phone", &world.phone);
    let describe = || json!({ "kind": "describeProjects" });
    beside(&world, &serving, &said, async {
        let presence = world.presence(true).await;
        // A trusted phone this computer never connected is refused, and starts nothing.
        let refused = world.ask(&presence, phone, describe());
        assert_eq!(world.reply(&refused).await["code"], "device_not_connected");
        let start = world.ask(
            &presence,
            phone,
            json!({"kind":"startSession","projectId":folder,"revision":"any","text":"Not yet"}),
        );
        assert_eq!(world.reply(&start).await["code"], "device_not_connected");

        // The desktop's invitation, as the phone scans it from the QR code.
        let invitation = connecting.phone_invitation_begin().await.expect("invitation");
        assert_eq!(invitation.version, 2, "the phone hears a signed decision");
        assert_eq!(invitation.inviter_device_id, "dev_cli");
        assert_eq!(invitation.computer_id, presence["computerId"]);
        assert!(invitation_signed(&invitation, &world.cli));
        let link = phone::link(&invitation, None).expect("link");
        let encoded = link
            .strip_prefix("xyz.nexus.app://connect#invite=")
            .expect("the phone app's link");
        assert_eq!(
            serde_json::from_slice::<Value>(&b64u(encoded)).expect("invitation"),
            serde_json::to_value(&invitation).expect("invitation")
        );
        world
            .fake
            .pairings
            .lock()
            .expect("pairings")
            .push(phone_pairing(&invitation, phone));
        let asked = connecting
            .phone_invitation_poll(invitation.invite_id.clone())
            .await
            .expect("poll");
        assert_eq!(asked.state, "approving");
        let code = e2e::short_code(&e2e::fingerprint(
            &world.phone.encryption_key(),
            Some(&world.phone.signing_key()),
        ));
        assert_eq!(asked.code.as_deref(), Some(code.as_str()), "the code the phone shows");
        let done = connecting
            .phone_invitation_approve(invitation.invite_id.clone(), "dev_phone".into(), code)
            .await
            .expect("approve phone");
        assert_eq!(done.state, "connected");
        let posted = world.fake.decisions.lock().expect("decisions")[0]["decision"].clone();
        let decision: nexus_workbench::computer::PairingDecision = serde_json::from_value(posted).expect("decision");
        assert_eq!(decision.state, "approved");
        assert_eq!(decision.sender_device_id.as_deref(), Some("dev_phone"));
        assert!(e2e::verify(
            &world.cli.signing_key(),
            &decision.message(),
            &b64u(&decision.signature)
        ));
        let store = Store::open(&world.places.store()).expect("store");
        assert_eq!(
            device_grants(&store, &world.identity()).expect("grants"),
            vec!["dev_phone".to_string()]
        );

        // Connected, the phone starts a session.
        let described = world.ask(&presence, phone, describe());
        let projects = world.reply(&described).await;
        assert_eq!(projects["kind"], "projects");
        let started = world.ask(
            &presence,
            phone,
            json!({"kind":"startSession","projectId":folder,"revision":projects["projects"][0]["revision"],"text":"Now"}),
        );
        assert_eq!(world.reply(&started).await["kind"], "created");

        // Disconnected, it is refused again.
        assert!(revoke_device_grant(&store, &world.identity(), "dev_phone").expect("revoke"));
        let again = world.ask(&presence, phone, describe());
        assert_eq!(world.reply(&again).await["code"], "device_not_connected");
    })
    .await;
}

#[test]
fn the_desktop_answers_only_while_its_presence_is_awake_with_phone_control_on() {
    let now = 1_000_000;
    let list = |enabled: bool, expires: i64| json!({ "computers": [{ "computerId": "desk", "enabled": enabled, "expiresAt": expires }] });
    assert!(desktop_serves(&list(true, now + 1), "desk", now));
    assert!(
        !desktop_serves(&list(false, now + 1), "desk", now),
        "Remote control off"
    );
    assert!(!desktop_serves(&list(true, now), "desk", now), "asleep");
    assert!(!desktop_serves(&list(true, now + 1), "other", now), "another computer");
    assert!(!desktop_serves(&json!({}), "desk", now));
    assert_eq!(desktop_computer(Path::new("/nonexistent/workbench.sqlite3")), None);
}

#[test]
fn install_writes_a_launchd_agent_and_a_systemd_user_unit_under_home() {
    let home = std::env::temp_dir().join(format!("nexus-serve-home-{}", uuid::Uuid::new_v4()));
    let program = Path::new("/Applications/Nexus & Co/bin/nexus");
    let service = install::Service {
        program,
        env: vec![("NEXUS_CONFIG", "/Users/ada/.nexus/factory/config.json".into())],
        log: Path::new("/Users/ada/.nexus/factory/computer/serve.log"),
    };

    assert!(!install::installed(install::Manager::Launchd, &home));
    let plist = install::write(install::Manager::Launchd, &home, &service).expect("plist");
    assert_eq!(plist, home.join("Library/LaunchAgents/xyz.nexus.cli.serve.plist"));
    assert!(install::installed(install::Manager::Launchd, &home));
    let text = std::fs::read_to_string(&plist).expect("read");
    assert!(text.contains("<string>xyz.nexus.cli.serve</string>"));
    assert!(text.contains(
        "<string>/Applications/Nexus &amp; Co/bin/nexus</string>\n    <string>devices</string>\n    <string>serve</string>"
    ));
    assert!(text.contains("<key>NEXUS_CONFIG</key>\n    <string>/Users/ada/.nexus/factory/config.json</string>"));
    assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
    assert!(
        text.contains("<key>SuccessfulExit</key>\n    <false/>"),
        "restarts only after a failure"
    );
    assert!(text.contains("<string>/Users/ada/.nexus/factory/computer/serve.log</string>"));

    let unit = install::write(install::Manager::Systemd, &home, &service).expect("unit");
    assert_eq!(unit, home.join(".config/systemd/user/nexus-devices-serve.service"));
    let text = std::fs::read_to_string(&unit).expect("read");
    assert!(text.contains("ExecStart=\"/Applications/Nexus & Co/bin/nexus\" devices serve\n"));
    assert!(text.contains("Environment=\"NEXUS_CONFIG=/Users/ada/.nexus/factory/config.json\"\n"));
    assert!(text.contains("Restart=on-failure\n"));
    assert!(text.contains("WantedBy=default.target\n"));
    let percent = install::text(
        install::Manager::Systemd,
        &install::Service {
            program: Path::new("/opt/100%/nexus"),
            env: vec![],
            log: Path::new("/tmp/log"),
        },
    );
    assert!(
        percent.contains("ExecStart=\"/opt/100%%/nexus\""),
        "a specifier is escaped"
    );
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn the_status_says_how_to_start_it_and_when_it_has_no_folder() {
    let style = Style::new(false);
    let off = Status {
        installed: false,
        running: false,
        folders: 0,
    };
    assert_eq!(off.lines(&style).len(), 1);
    assert!(off.lines(&style)[0].contains("nexus devices serve --install"));
    let running = Status {
        installed: true,
        running: true,
        folders: 0,
    };
    let lines = running.lines(&style);
    assert!(lines[0].contains("This computer answers your phone"));
    assert!(lines[1].contains("nexus devices folders add"));
    assert_eq!(Status { folders: 2, ..running }.lines(&style).len(), 1);
    assert_eq!(
        running.json(),
        json!({ "installed": true, "running": true, "folders": 0 })
    );
}

/// With the switch on, an agent the service starts gets its own empty CLI config in the service's folder, not the
/// person's that the service itself signs in with. Off, it keeps the service's environment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_the_switch_on_an_agent_starts_on_an_empty_cli_config() {
    let world = World::new();
    let request = nexus_workbench::LaunchRequest {
        thread_id: "thread-1".into(),
        agent: SessionAgent::Claude,
        cwd: world.root.join("repo"),
        model: None,
        via: nexus_workbench::event::Via::Nexus,
        provider: None,
        required_payer: None,
        account_dir: None,
        args: vec!["--session-id".into(), "s1".into()],
        scope: world.identity().scope.into(),
        prompt_counts: None,
        memory_sharing: Default::default(),
    };
    let dir = world.places.dir.join(nexus_workbench::agent_cli_config::DIR);

    let off = nexus_workbench::Host::launch(&world.host().await, request.clone())
        .await
        .expect("launched");
    assert!(!off.spawn.env.contains_key("NEXUS_CONFIG"), "off by default");
    assert!(!dir.exists());

    let host = world.host().await.with_empty_cli_config(true);
    let on = nexus_workbench::Host::launch(&host, request).await.expect("launched");
    assert_eq!(
        on.spawn.env.get("NEXUS_CONFIG").map(PathBuf::from),
        Some(dir.join("config.json"))
    );
    assert!(dir.is_dir(), "the folder is made");
    assert!(
        !dir.join("config.json").exists(),
        "no config is written: the CLI reads it as signed out"
    );
    assert_eq!(
        on.spawn.env["HOME"], off.spawn.env["HOME"],
        "the rest of the environment stays"
    );
}

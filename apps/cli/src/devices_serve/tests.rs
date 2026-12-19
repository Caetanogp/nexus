//! `nexus devices serve` against a stand-in Gateway that keeps the computer routes as Gateway does: devices under
//! Gateway's trust, presence and phone pairing. The service's own engine, `GatewayBackend` and `nexus_client::e2e` do
//! the rest. The phone's side is sealed here, as the kit seals it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use nexus_client::e2e::{self, DeviceKey};
use nexus_workbench::computer::Invitation;
use nexus_workbench::session_sync::Identity;
use nexus_workbench::session_sync::control_loop::{device_grants, set_cli_control};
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
            _ => (404, json!({ "error": { "code": "not_found", "message": "not found" } })),
        }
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
async fn the_service_publishes_a_presence_the_phone_verifies_and_follows_the_switch() {
    let world = World::new();
    world.add_folder();
    let serving = world.serving().await;
    let said = Mutex::new(Vec::new());
    beside(&world, &serving, &said, async {
        // The presence is this computer's, signed with its device key, so the phone lists it.
        let on = world.presence(true).await;
        assert!(presence_signed_by(&on, &world.cli));
        assert_eq!(on["name"], NAME);
        assert_eq!(on["scope"]["tenantId"], TENANT);

        // `nexus devices control off`: the service follows, under a new generation.
        let log = Store::open(&world.places.log).expect("log");
        set_cli_control(&log, &world.identity(), false).expect("off");
        let off = world.presence(false).await;
        assert!(presence_signed_by(&off, &world.cli));
        assert!(off["generation"].as_i64() > on["generation"].as_i64());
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
async fn under_approvals_a_phone_connects_with_the_code_and_gets_a_grant_here() {
    let world = World::approvals();
    world.add_folder();
    let serving = world.serving().await;
    // `nexus devices phone` beside the running service.
    let connecting = attach(world.host().await, &world.places).expect("attach");
    let said = Mutex::new(Vec::new());
    let phone = ("dev_phone", &world.phone);
    beside(&world, &serving, &said, async {
        let presence = world.presence(true).await;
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
    })
    .await;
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

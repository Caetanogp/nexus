//! A CLI run reads its own thread's phone commands. Gateway lists an inbox 20 at a time, oldest first, so another
//! thread's commands in the device inbox can fill that read. A thread's own inbox holds only that thread.
use super::*;
use crate::session_sync::keystore::KeyStore;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions};
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Mutex;

/// A Gateway that vouches for the laptop and the phone, and lists the laptop's inboxes.
struct Inbox {
    devices: Mutex<Value>,
    /// The device inbox.
    device: Mutex<Value>,
    /// Each thread's inbox. A thread with none answers 404, as an older Gateway without that read does.
    threads: Mutex<HashMap<String, Value>>,
    /// Each command read, as path and query, and each directory read.
    reads: Mutex<Vec<String>>,
}

impl Inbox {
    fn answer(&self, request: &Request<Incoming>) -> Response<Full<Bytes>> {
        let path = request.uri().path();
        let query: HashMap<String, String> =
            url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
                .into_owned()
                .collect();
        if path.ends_with("/code-commands") || path.ends_with("/commands") || path == "/v1/devices" {
            self.reads.lock().expect("reads").push(request.uri().to_string());
        }
        let not_found = (404, json!({ "code": "not_found" }));
        let (status, answer) = match (request.method().as_str(), path) {
            ("GET", "/v1/auth/whoami") => (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" })),
            ("GET", "/v1/devices") => (200, self.devices.lock().expect("devices").clone()),
            ("GET", "/v1/devices/dev_laptop/code-commands") => (200, self.device.lock().expect("device").clone()),
            ("GET", path)
                if path.starts_with("/v1/threads/")
                    && query.get("runnerDeviceId").map(String::as_str) == Some("dev_laptop") =>
            {
                let thread = path.trim_start_matches("/v1/threads/").trim_end_matches("/commands");
                let listed = self.threads.lock().expect("threads").get(thread).cloned();
                listed.map_or(not_found, |listed| (200, listed))
            }
            ("POST", path) if path.ends_with("/claim") => (200, json!({ "claimed": true })),
            ("POST", path) if path.ends_with("/result") => (200, json!({})),
            ("PUT", path) if path.ends_with("/presence") => (200, json!({})),
            _ => not_found,
        };
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(answer.to_string())))
            .expect("response")
    }

    /// Each command read, as path and query.
    fn reads(&self) -> Vec<String> {
        let mut reads = self.reads.lock().expect("reads").clone();
        reads.retain(|read| read != "/v1/devices");
        reads
    }

    fn directory_reads(&self) -> usize {
        let reads = self.reads.lock().expect("reads");
        reads.iter().filter(|read| *read == "/v1/devices").count()
    }
}

struct Fixture {
    backend: GatewayBackend,
    inbox: Arc<Inbox>,
    laptop_key: [u8; 32],
    phone: DeviceKey,
    root: std::path::PathBuf,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn row(id: &str, key: &DeviceKey) -> Value {
    json!({
        "id": id, "kind": "device", "state": "trusted",
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": null, "approvalSignature": null, "approvedAt": "2026-11-26T00:00:00Z",
    })
}

impl Fixture {
    async fn new() -> Fixture {
        let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
        let inbox = Arc::new(Inbox {
            devices: Mutex::new(
                json!({ "trust": "gateway", "devices": [row("dev_laptop", &laptop), row("dev_phone", &phone)] }),
            ),
            device: Mutex::new(json!({ "commands": [] })),
            threads: Mutex::default(),
            reads: Mutex::default(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let serving = inbox.clone();
        let server = nexus_task::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serving = serving.clone();
                nexus_task::spawn(async move {
                    let service = service_fn(move |request| {
                        let answer = serving.answer(&request);
                        async move { Ok::<_, Infallible>(answer) }
                    });
                    if let Err(error) = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await
                    {
                        eprintln!("test gateway: {error}");
                    }
                });
            }
        });
        let root = std::env::temp_dir().join(format!("nexus-control-inbox-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
        // The person opted in to Gateway's trust on this laptop.
        keys.trust_gateway(&crate::session_sync::approver::owner(&url, "ada"))
            .expect("opted in");
        let laptop_key = laptop.encryption_key();
        let backend = GatewayBackend::connect(
            Client::new(ClientOptions::new(&url)),
            "scope".into(),
            laptop,
            keys,
            true,
        )
        .await
        .expect("backend");
        Fixture {
            backend,
            inbox,
            laptop_key,
            phone,
            root,
            server,
        }
    }

    /// Lets the directory's last read go stale, as `DIRECTORY_FRESH` passing does.
    fn later(&self) {
        self.backend.directory_changed();
    }

    /// Revokes the phone in Gateway, and lets the directory's last read go stale.
    fn revoke_phone(&self) {
        let laptop = self.inbox.devices.lock().expect("devices")["devices"][0].clone();
        *self.inbox.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": [laptop] });
        self.later();
    }

    fn device_inbox(&self, commands: Vec<Value>) {
        *self.inbox.device.lock().expect("device") = json!({ "commands": commands });
    }

    fn thread_inbox(&self, thread: &str, commands: Vec<Value>) {
        self.inbox
            .threads
            .lock()
            .expect("threads")
            .insert(thread.into(), json!({ "commands": commands }));
    }

    /// A command from the phone for the laptop, sealed for the laptop and signed by the phone.
    fn sent(&self, thread: &str, text: &str) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let key = e2e::ContentKey::generate(0);
        let payload = json!({"version":1,"threadId":thread,"action":{"kind":"send","text":text}});
        let locked = e2e::b64u(&key.lock_for(&id, "dev_laptop", &self.laptop_key).expect("lock"));
        let sealed = e2e::b64u(
            &key.seal_event(&id, 0, &serde_json::to_vec(&payload).expect("JSON"))
                .expect("seal"),
        );
        let expires_at = crate::now_ms() + 30_000;
        let message =
            format!("nexus-code-command-v1\n{thread}\n{id}\ndev_phone\ndev_laptop\n{expires_at}\n{locked}\n{sealed}");
        json!({
            "id": id, "threadId": thread, "senderDeviceId": "dev_phone", "runnerDeviceId": "dev_laptop",
            "expiresAt": expires_at, "lockedKey": locked, "sealed": sealed,
            "signature": e2e::b64u(&self.phone.sign(&message)), "state": "queued",
        })
    }
}

fn texts(commands: &[crate::session_sync::control::Command]) -> Vec<String> {
    commands
        .iter()
        .map(|command| match &command.action {
            crate::session_sync::control::Action::Send { text } => text.clone(),
            _ => "not a message".into(),
        })
        .collect()
}

/// Another thread's 20 commands fill the device inbox. The thread's own inbox still lists its command, and the device
/// inbox is not read.
#[tokio::test]
async fn a_thread_s_commands_come_from_its_own_inbox() {
    let fixture = Fixture::new().await;
    let (mine, other) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    fixture.device_inbox((0..20).map(|n| fixture.sent(&other, &format!("other {n}"))).collect());
    fixture.thread_inbox(&mine, vec![fixture.sent(&mine, "mine")]);
    let commands = fixture.backend.control_thread_commands(&mine).await.expect("read");
    assert_eq!(texts(&commands), ["mine"]);
    assert_eq!(
        fixture.inbox.reads(),
        [format!("/v1/threads/{mine}/commands?runnerDeviceId=dev_laptop")]
    );
}

/// A command reads the directory once. The read verifies the sender, and the claim and the result reuse the id it
/// verified for this device. Reads of commands within `DIRECTORY_FRESH` verify that one read again; a later one reads
/// the directory again.
#[tokio::test]
async fn a_command_reads_the_directory_once() {
    let fixture = Fixture::new().await;
    let thread = uuid::Uuid::new_v4().to_string();
    let sent = fixture.sent(&thread, "mine");
    let id = sent["id"].as_str().expect("id").to_string();
    fixture.thread_inbox(&thread, vec![sent]);
    fixture.later();
    let before = fixture.inbox.directory_reads();
    let commands = fixture.backend.control_thread_commands(&thread).await.expect("read");
    assert_eq!(texts(&commands), ["mine"]);
    assert!(fixture.backend.control_claim(&thread, &id).await.expect("claim"));
    fixture
        .backend
        .control_finish(&thread, &id, true)
        .await
        .expect("result");
    assert_eq!(fixture.inbox.directory_reads(), before + 1);
    fixture.backend.control_thread_commands(&thread).await.expect("read");
    assert_eq!(fixture.inbox.directory_reads(), before + 1, "within DIRECTORY_FRESH");
    fixture.later();
    fixture.backend.control_thread_commands(&thread).await.expect("read");
    assert_eq!(fixture.inbox.directory_reads(), before + 2);
}

/// A presence names only this device. A verification in the last 30 s stands for it, so its heartbeat does not read
/// the directory. With none, the presence verifies the directory itself.
#[tokio::test]
async fn a_presence_reuses_a_recent_verification() {
    let fixture = Fixture::new().await;
    let info = || crate::computer::Info {
        available: true,
        computer_id: uuid::Uuid::new_v4().to_string(),
        name: "Laptop".into(),
        enabled: true,
        scope: None,
        runner_device_id: None,
        generation: 1,
    };
    let presence = |info| crate::computer::Transport::presence(&fixture.backend, info, true);
    fixture.later();
    let before = fixture.inbox.directory_reads();
    presence(info()).await.expect("presence");
    assert_eq!(
        fixture.inbox.directory_reads(),
        before + 1,
        "the first presence verifies"
    );
    fixture.later();
    presence(info()).await.expect("presence");
    presence(info()).await.expect("presence");
    assert_eq!(fixture.inbox.directory_reads(), before + 1, "this device's id stands");
}

/// Reads that ask at once, as an upload's key, the command pass and presence do, share one read of the directory.
#[tokio::test]
async fn reads_that_ask_at_once_share_one_directory_read() {
    let fixture = Fixture::new().await;
    let thread = uuid::Uuid::new_v4().to_string();
    fixture.thread_inbox(&thread, vec![fixture.sent(&thread, "mine")]);
    fixture.later();
    let before = fixture.inbox.directory_reads();
    let reads = (0..8).map(|_| fixture.backend.control_thread_inbox(&thread));
    for inbox in futures::future::join_all(reads).await {
        assert_eq!(texts(&inbox.expect("read").commands), ["mine"]);
    }
    assert_eq!(fixture.inbox.directory_reads(), before + 1);
}

/// The device link's cached directory stands in for the mailbox no longer than `DIRECTORY_FRESH`: with the cache warm, a
/// phone revoked on another device is refused at the first read of the inbox after it.
#[tokio::test]
async fn the_links_cache_does_not_delay_a_revocation_in_the_mailbox() {
    let fixture = Fixture::new().await;
    let thread = uuid::Uuid::new_v4().to_string();
    fixture.thread_inbox(&thread, vec![fixture.sent(&thread, "mine")]);
    assert!(
        fixture.backend.link_phone("dev_phone", None).await.is_some(),
        "the link's read warms the cache"
    );
    let before = fixture.inbox.directory_reads();
    fixture.revoke_phone();
    assert!(
        fixture.backend.cache.devices().is_some(),
        "the link's cache still stands"
    );
    let inbox = fixture.backend.control_thread_inbox(&thread).await.expect("read");
    assert!(inbox.commands.is_empty(), "the revoked phone's command does not open");
    assert_eq!(
        fixture.inbox.directory_reads(),
        before + 1,
        "the mailbox read the directory itself"
    );
}

/// A known id for this device does not delay a revocation: the first read after `DIRECTORY_FRESH` leaves out the
/// revoked phone's command. A directory that refuses this device forgets its id, so a claim checks again and fails.
#[tokio::test]
async fn a_revocation_takes_effect_within_the_directory_s_freshness() {
    let fixture = Fixture::new().await;
    let thread = uuid::Uuid::new_v4().to_string();
    let sent = fixture.sent(&thread, "mine");
    let id = sent["id"].as_str().expect("id").to_string();
    fixture.thread_inbox(&thread, vec![sent]);
    let commands = fixture.backend.control_thread_commands(&thread).await.expect("read");
    assert_eq!(texts(&commands), ["mine"]);
    fixture.revoke_phone();
    let commands = fixture.backend.control_thread_commands(&thread).await.expect("read");
    assert!(commands.is_empty(), "the revoked phone's command does not open");
    *fixture.inbox.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": [] });
    fixture.later();
    assert!(fixture.backend.control_thread_commands(&thread).await.is_err());
    assert!(fixture.backend.control_claim(&thread, &id).await.is_err());
}

/// A thread's read refuses as the device inbox does, against the directory read with it: a revoked phone's command
/// comes back refused, its sender unverified, so the loop rejects it. An older Gateway's device inbox keeps the
/// refused commands to the thread too.
#[tokio::test]
async fn a_thread_s_read_returns_the_commands_it_refuses() {
    let fixture = Fixture::new().await;
    let (mine, other) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    let sent = fixture.sent(&mine, "mine");
    let id = sent["id"].as_str().expect("id").to_string();
    fixture.thread_inbox(&mine, vec![sent.clone()]);
    let opened = fixture.backend.control_thread_inbox(&mine).await.expect("read");
    assert_eq!(texts(&opened.commands), ["mine"]);
    assert!(opened.refused.is_empty());
    fixture.revoke_phone();
    let refused = fixture.backend.control_thread_inbox(&mine).await.expect("read");
    assert!(refused.commands.is_empty(), "the revoked phone's command does not open");
    let [one] = refused.refused.as_slice() else {
        panic!("one refused command: {:?}", refused.refused);
    };
    assert_eq!(
        (one.id.as_str(), one.thread_id.as_str(), one.reason, one.verified),
        (
            id.as_str(),
            mine.as_str(),
            crate::session_sync::control::Refusal::UnknownSender,
            false
        )
    );
    fixture.inbox.threads.lock().expect("threads").clear();
    fixture.device_inbox(vec![fixture.sent(&other, "other"), sent]);
    let fallback = fixture.backend.control_thread_inbox(&mine).await.expect("read");
    assert_eq!(
        fallback
            .refused
            .iter()
            .map(|refused| refused.thread_id.as_str())
            .collect::<Vec<_>>(),
        [mine.as_str()],
        "another thread's refused command stays out"
    );
}

/// An older Gateway answers 404 for a thread's inbox. The runner reads the device inbox and keeps only this thread's
/// commands.
#[tokio::test]
async fn an_older_gateway_s_device_inbox_is_kept_to_the_thread() {
    let fixture = Fixture::new().await;
    let (mine, other) = (uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
    fixture.device_inbox(vec![fixture.sent(&other, "other"), fixture.sent(&mine, "mine")]);
    let commands = fixture.backend.control_thread_commands(&mine).await.expect("read");
    assert_eq!(texts(&commands), ["mine"]);
    assert_eq!(
        fixture.inbox.reads(),
        [
            format!("/v1/threads/{mine}/commands?runnerDeviceId=dev_laptop"),
            "/v1/devices/dev_laptop/code-commands".to_string(),
        ]
    );
}

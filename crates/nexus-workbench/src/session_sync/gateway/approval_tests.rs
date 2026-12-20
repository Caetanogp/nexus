//! The keys an approval carries, against a stand-in Gateway that keeps key copies: the laptop's own keys in the order
//! asked, at most [`APPROVAL_KEYS`], and nothing for a device it remembers as revoked.
use super::*;
use crate::session_sync::{APPROVAL_KEYS, ApprovalDevice};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions};
use std::convert::Infallible;
use std::sync::Mutex;

/// A Gateway that lists `devices` and keeps every key copy it is given.
#[derive(Default)]
struct Stand {
    devices: Mutex<Value>,
    copies: Mutex<Vec<Value>>,
}

impl Stand {
    async fn answer(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let method = request.method().as_str().to_string();
        let path = request.uri().path().to_string();
        let body = request.into_body().collect().await.map(|body| body.to_bytes());
        let sent: Value = serde_json::from_slice(&body.unwrap_or_default()).unwrap_or(Value::Null);
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let (status, answer) = match (method.as_str(), parts.as_slice()) {
            ("GET", ["v1", "auth", "whoami"]) => {
                (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" }))
            }
            ("GET", ["v1", "devices"]) => (200, self.devices.lock().expect("devices").clone()),
            ("GET", ["v1", "orgs", "settings"]) => (200, json!({ "sessionContent": "user" })),
            ("PUT", ["v1", "threads", thread, "keys"]) => {
                let mut copies = self.copies.lock().expect("copies");
                for key in sent["keys"].as_array().into_iter().flatten() {
                    copies.push(json!({
                        "threadId": thread, "keyVersion": sent["keyVersion"], "deviceId": key["deviceId"],
                    }));
                }
                (200, json!({}))
            }
            _ => (404, json!({ "code": "not_found" })),
        };
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(answer.to_string())))
            .expect("response")
    }
}

fn row(id: &str, key: &DeviceKey, state: &str) -> Value {
    json!({
        "id": id, "kind": "device", "state": state,
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": null, "approvalSignature": null,
    })
}

struct Fixture {
    stand: Arc<Stand>,
    backend: GatewayBackend,
    root: std::path::PathBuf,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// The laptop's backend, where Gateway vouches for the person's devices (`devices`).
    async fn new(laptop: &DeviceKey, devices: Vec<Value>) -> Fixture {
        let stand = Arc::new(Stand::default());
        *stand.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": devices });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let serving = stand.clone();
        let server = nexus_task::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serving = serving.clone();
                nexus_task::spawn(async move {
                    let service = service_fn(move |request| {
                        let serving = serving.clone();
                        async move { Ok::<_, Infallible>(serving.answer(request).await) }
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        let root = std::env::temp_dir().join(format!("nexus-approval-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
        keys.trust_gateway(&crate::session_sync::approver::owner(&url, "ada"))
            .expect("opted in");
        let backend = GatewayBackend::connect(
            Client::new(ClientOptions::new(&url)),
            format!("{url}|acme"),
            DeviceKey::from_secret_bytes(&laptop.secret_bytes()),
            keys,
            true,
        )
        .await
        .expect("backend")
        .with_team_policy_file(root.join("no-team-policy.json"));
        Fixture {
            stand,
            backend,
            root,
            server,
        }
    }

    fn list(&self, devices: Vec<Value>) {
        *self.stand.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": devices });
        self.backend.directory_changed();
    }
}

fn approving(phone: &DeviceKey) -> ApprovalDevice {
    ApprovalDevice {
        id: "dev_phone".into(),
        encryption_key: e2e::b64u(&phone.encryption_key()),
        signing_key: e2e::b64u(&phone.signing_key()),
    }
}

/// An approval carries every version of the laptop's own threads in the order asked, recorded as given. Once it
/// stands, the phone holds those versions.
#[tokio::test]
async fn an_approval_carries_the_laptops_own_keys_in_order() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(
        &laptop,
        vec![
            row("dev_laptop", &laptop, "trusted"),
            row("dev_phone", &phone, "pending"),
        ],
    )
    .await;
    let own: Vec<String> = (0..2).map(|_| uuid::Uuid::now_v7().to_string()).collect();
    let mut keys = Vec::new();
    for thread in &own {
        keys.push(f.backend.key(thread, None, ContentPolicy::UserOnly).await.expect("key"));
    }
    let order = [own[1].clone(), own[0].clone()];
    let sealed = f
        .backend
        .approval_keys(&approving(&phone), &order)
        .await
        .expect("approval");
    let threads: Vec<&str> = sealed
        .keys
        .iter()
        .map(|copy| copy["threadId"].as_str().expect("id"))
        .collect();
    assert_eq!(threads, [own[1].as_str(), own[0].as_str()]);
    assert_eq!(sealed.sent, [(own[1].clone(), 0), (own[0].clone(), 0)]);
    let bytes = |copy: &Value, name: &str| {
        base64::Engine::decode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            copy[name].as_str().expect("text"),
        )
        .expect("base64url")
    };
    let copy = &sealed.keys[1];
    let locked = bytes(copy, "lockedKey");
    let message = e2e::thread_key_message(&own[0], 0, "dev_phone", &locked).expect("message");
    assert!(e2e::verify(&laptop.signing_key(), &message, &bytes(copy, "signature")));
    let opened = phone
        .unlock_content_key(&own[0], 0, "dev_phone", &locked)
        .expect("the phone opens it");
    let event = keys[0].seal(&own[0], 0, b"mine").expect("seal");
    assert_eq!(opened.open_event(&own[0], 0, &event).expect("open"), b"mine");

    // Until Gateway takes the approval the backfill still counts the phone as lacking them; after it, not.
    assert!(
        !f.backend.keys.all(&own[0]).expect("keys")[0]
            .holders
            .contains("dev_phone")
    );
    f.backend.approval_stood("dev_phone", &sealed.sent);
    for thread in &own {
        assert!(
            f.backend.keys.all(thread).expect("keys")[0]
                .holders
                .contains("dev_phone")
        );
    }
}

#[tokio::test]
async fn an_approval_carries_at_most_its_limit_and_leaves_the_rest_to_the_backfill() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(&laptop, vec![row("dev_laptop", &laptop, "trusted")]).await;
    let own: Vec<String> = (0..=APPROVAL_KEYS).map(|_| uuid::Uuid::now_v7().to_string()).collect();
    for thread in &own {
        f.backend.key(thread, None, ContentPolicy::UserOnly).await.expect("key");
    }
    let sealed = f
        .backend
        .approval_keys(&approving(&phone), &own)
        .await
        .expect("approval");
    assert_eq!(sealed.keys.len(), APPROVAL_KEYS);
    assert_eq!(
        sealed.sent.last().map(|(thread, _)| thread),
        Some(&own[APPROVAL_KEYS - 1])
    );
}

/// A key the laptop cannot open fails the seal. The approval still goes, with no keys, and once it stands the next
/// directory read counts as gained, so the backfill gives the phone the key.
#[tokio::test]
async fn an_approval_whose_keys_cannot_be_sealed_goes_without_them_and_the_backfill_runs() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(
        &laptop,
        vec![
            row("dev_laptop", &laptop, "trusted"),
            row("dev_phone", &phone, "pending"),
        ],
    )
    .await;
    let thread = uuid::Uuid::now_v7().to_string();
    let garbled = StoredKey {
        epoch: 0,
        holder: "dev_laptop".into(),
        locked: vec![0; 72],
        holders: BTreeSet::new(),
    };
    f.backend.keys.insert(&thread, &garbled).expect("a key");
    let trusted = f.backend.directory().await.expect("directory");
    let recipient = Holder {
        id: "dev_phone".into(),
        keys: Keys {
            encryption: phone.encryption_key(),
            signing: Some(phone.signing_key()),
        },
    };
    let order = [thread.clone()];
    assert!(f.backend.seal_approval(&recipient, &trusted, &order).await.is_err());

    let (body, sent) = f
        .backend
        .pairing_approval(&recipient, &trusted, &order)
        .await
        .expect("the approval still goes");
    assert_eq!(body["keys"], json!([]));
    assert!(sent.is_empty());

    let gained = f.backend.holders_gained();
    f.backend.approval_stood("dev_phone", &sent);
    f.backend.directory().await.expect("directory");
    assert!(f.backend.holders_gained() > gained);
    assert!(
        !f.backend.keys.all(&thread).expect("keys")[0]
            .holders
            .contains("dev_phone")
    );
}

/// A phone the laptop once saw revoked gets no keys, even when Gateway lists it as trusted again.
#[tokio::test]
async fn a_device_remembered_as_revoked_gets_nothing() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let devices = |state: &str| vec![row("dev_laptop", &laptop, "trusted"), row("dev_phone", &phone, state)];
    let f = Fixture::new(&laptop, devices("trusted")).await;
    let thread = uuid::Uuid::now_v7().to_string();
    f.backend
        .key(&thread, None, ContentPolicy::UserOnly)
        .await
        .expect("key");

    f.list(devices("revoked"));
    f.backend.directory().await.expect("the laptop reads the revocation");
    f.list(devices("trusted"));

    let sealed = f
        .backend
        .approval_keys(&approving(&phone), &[thread])
        .await
        .expect("approval");
    assert!(sealed.keys.is_empty());
}

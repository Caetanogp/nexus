//! Forwarding against a stand-in Gateway that keeps key copies: a laptop seals its copy of a CLI run's thread key for a
//! phone that lacks it and never rotates; it never forwards a copy no trusted device signed, nor to a device it
//! remembers as revoked; an approval carries the laptop's own keys, then forwarded ones. And the rule that a key made
//! before a device was revoked stops sealing.
use super::*;
use crate::session_sync::ApprovalDevice;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions};
use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::Mutex;

const THREAD: &str = "0193a1b2-c3d4-7e5f-8a9b-1c1d2e3f4a5b";

/// A Gateway that lists `devices` and keeps every key copy it is given.
#[derive(Default)]
struct Stand {
    devices: Mutex<Value>,
    copies: Mutex<Vec<Value>>,
    /// Every request, as `METHOD /path`.
    calls: Mutex<Vec<String>>,
    /// Each `PUT /v1/threads/{id}/keys` fails while set.
    put_fails: AtomicBool,
    /// Each `GET /v1/devices/{id}/keys` fails while set.
    list_fails: AtomicBool,
}

fn query<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    request.uri().query()?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

impl Stand {
    async fn answer(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let method = request.method().as_str().to_string();
        let path = request.uri().path().to_string();
        self.calls.lock().expect("calls").push(format!("{method} {path}"));
        let device = query(&request, "device").map(str::to_string);
        let body = request.into_body().collect().await.map(|body| body.to_bytes());
        let sent: Value = serde_json::from_slice(&body.unwrap_or_default()).unwrap_or(Value::Null);
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let not_found = (404, json!({ "code": "not_found" }));
        let (status, answer) = match (method.as_str(), parts.as_slice()) {
            ("GET", ["v1", "auth", "whoami"]) => {
                (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" }))
            }
            ("GET", ["v1", "devices"]) => (200, self.devices.lock().expect("devices").clone()),
            ("GET", ["v1", "orgs", "settings"]) => (200, json!({ "sessionContent": "user" })),
            ("GET", ["v1", "devices", _, "keys"]) if self.list_fails.load(Ordering::SeqCst) => {
                (503, json!({ "code": "unavailable" }))
            }
            ("GET", ["v1", "devices", id, "keys"]) => {
                let mut keys: Vec<Value> = self
                    .copies
                    .lock()
                    .expect("copies")
                    .iter()
                    .filter(|copy| copy["deviceId"] == *id)
                    .cloned()
                    .collect();
                keys.sort_by_key(|copy| (copy["threadId"].to_string(), copy["keyVersion"].as_i64()));
                (200, json!({ "keys": keys, "nextAfter": null }))
            }
            ("GET", ["v1", "threads", thread, "keys"]) => {
                let copies = self.copies.lock().expect("copies");
                let newest = copies
                    .iter()
                    .filter(|copy| {
                        copy["threadId"] == *thread
                            && Some(copy["deviceId"].as_str().unwrap_or("")) == device.as_deref()
                    })
                    .max_by_key(|copy| copy["keyVersion"].as_i64());
                match newest {
                    Some(copy) => (200, copy.clone()),
                    None => not_found,
                }
            }
            ("PUT", ["v1", "threads", _, "keys"]) if self.put_fails.load(Ordering::SeqCst) => {
                (503, json!({ "code": "unavailable" }))
            }
            ("PUT", ["v1", "threads", thread, "keys"]) => {
                let mut copies = self.copies.lock().expect("copies");
                for key in sent["keys"].as_array().into_iter().flatten() {
                    let present = copies.iter().any(|copy| {
                        copy["threadId"] == *thread
                            && copy["deviceId"] == key["deviceId"]
                            && copy["keyVersion"] == sent["keyVersion"]
                    });
                    if !present {
                        copies.push(json!({
                            "threadId": thread, "keyVersion": sent["keyVersion"], "deviceId": key["deviceId"],
                            "lockedKey": key["lockedKey"], "senderDeviceId": sent["senderDeviceId"],
                            "signature": key["signature"], "createdAt": "2026-12-16T10:00:00Z",
                        }));
                    }
                }
                (200, json!({}))
            }
            _ => not_found,
        };
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(answer.to_string())))
            .expect("response")
    }

    /// `holder`'s copy of `key`, signed by `sender`.
    fn give(&self, key: &e2e::ContentKey, holder: (&str, &DeviceKey), sender: (&str, &DeviceKey)) {
        let locked = key
            .lock_for(THREAD, holder.0, &holder.1.encryption_key())
            .expect("lock");
        let message = e2e::thread_key_message(THREAD, key.epoch(), holder.0, &locked).expect("message");
        self.copies.lock().expect("copies").push(json!({
            "threadId": THREAD, "keyVersion": e2e::key_version(key.epoch()).expect("version"), "deviceId": holder.0,
            "lockedKey": e2e::b64u(&locked), "senderDeviceId": sender.0,
            "signature": e2e::b64u(&sender.1.sign(&message)), "createdAt": "2026-12-15T10:00:00Z",
        }));
    }

    fn copy_for(&self, device: &str) -> Option<Value> {
        self.copies
            .lock()
            .expect("copies")
            .iter()
            .find(|copy| copy["deviceId"] == device)
            .cloned()
    }

    fn calls(&self, prefix: &str) -> usize {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| call.starts_with(prefix))
            .count()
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
    /// The laptop's backend, where Gateway vouches for the person's devices (`devices`), forwarding on.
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
        let root = std::env::temp_dir().join(format!("nexus-forward-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let keys = Arc::new(KeyStore::open(&root.join("keys.sqlite3")).expect("keys"));
        keys.trust_gateway(&crate::session_sync::approver::owner(&url, "ada"))
            .expect("opted in");
        let mut backend = GatewayBackend::connect(
            Client::new(ClientOptions::new(&url)),
            format!("{url}|acme"),
            DeviceKey::from_secret_bytes(&laptop.secret_bytes()),
            keys,
            true,
        )
        .await
        .expect("backend")
        .with_team_policy_file(root.join("no-team-policy.json"));
        backend.set_forwarding(true);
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

/// The phone's copy of `thread`, checked as the phone checks it: signed by `sender`, and the same key as `key`.
fn opens(copy: &Value, thread: &str, phone: &DeviceKey, sender: &DeviceKey, key: &e2e::ContentKey) {
    use base64::Engine as _;
    let bytes = |name: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(copy[name].as_str().expect("text"))
            .expect("base64url")
    };
    let locked = bytes("lockedKey");
    let message = e2e::thread_key_message(thread, key.epoch(), "dev_phone", &locked).expect("message");
    assert!(e2e::verify(&sender.signing_key(), &message, &bytes("signature")));
    let opened = phone
        .unlock_content_key(thread, key.epoch(), "dev_phone", &locked)
        .expect("the phone opens its copy");
    let sealed = key.seal_event(thread, 0, b"history").expect("seal");
    assert_eq!(opened.open_event(thread, 0, &sealed).expect("open"), b"history");
}

/// The laptop, a CLI that made [`THREAD`]'s key and sealed it for both, and a phone that lacks it.
async fn cli_thread(phone_state: &str) -> (Fixture, DeviceKey, DeviceKey, DeviceKey, e2e::ContentKey) {
    let (laptop, cli, phone) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(
        &laptop,
        vec![
            row("dev_laptop", &laptop, "trusted"),
            row("dev_cli", &cli, "trusted"),
            row("dev_phone", &phone, phone_state),
        ],
    )
    .await;
    let key = e2e::ContentKey::generate(0);
    f.stand.give(&key, ("dev_cli", &cli), ("dev_cli", &cli));
    f.stand.give(&key, ("dev_laptop", &laptop), ("dev_cli", &cli));
    (f, laptop, cli, phone, key)
}

fn devices(laptop: &DeviceKey, cli: &DeviceKey, phone: &DeviceKey, phone_state: &str) -> Vec<Value> {
    vec![
        row("dev_laptop", laptop, "trusted"),
        row("dev_cli", cli, "trusted"),
        row("dev_phone", phone, phone_state),
    ]
}

#[tokio::test]
async fn a_cli_runs_thread_key_reaches_a_phone_that_joined_through_the_laptop_without_a_rotation() {
    let (f, laptop, _, phone, key) = cli_thread("trusted").await;

    assert_eq!(f.backend.plan_forwarding().await.expect("plan"), [THREAD]);
    let failed = f.backend.forward(&[THREAD.to_string()]).await.expect("forward");
    assert!(failed.is_empty());
    let copy = f.stand.copy_for("dev_phone").expect("the phone has a copy");
    assert_eq!(copy["senderDeviceId"], "dev_laptop");
    assert_eq!(copy["keyVersion"], 1, "the same version: forwarding never rotates");
    opens(&copy, THREAD, &phone, &laptop, &key);
    assert!(
        f.backend.keys.all(THREAD).expect("keys").is_empty(),
        "the laptop keeps no key of another device's thread"
    );
    let versions: HashSet<i64> = f
        .stand
        .copies
        .lock()
        .expect("copies")
        .iter()
        .filter_map(|copy| copy["keyVersion"].as_i64())
        .collect();
    assert_eq!(versions, HashSet::from([1]), "no new version anywhere");
    assert_eq!(f.stand.calls("POST /v1/threads"), 0, "no event");

    // Nothing lacks now: a new plan forwards nothing.
    assert!(f.backend.plan_forwarding().await.expect("plan").is_empty());
}

#[tokio::test]
async fn forwarding_is_off_unless_asked_for() {
    let (mut f, ..) = cli_thread("trusted").await;
    f.backend.set_forwarding(false);
    assert!(f.backend.plan_forwarding().await.expect("plan").is_empty());
    assert_eq!(f.stand.calls("GET /v1/devices/"), 0, "no listing");
    assert!(
        f.backend
            .forward(&[THREAD.to_string()])
            .await
            .expect("forward")
            .is_empty()
    );
    assert_eq!(f.stand.calls("PUT"), 0);
}

#[tokio::test]
async fn a_copy_no_trusted_device_signed_is_never_forwarded() {
    let (laptop, stranger, phone) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(
        &laptop,
        vec![
            row("dev_laptop", &laptop, "trusted"),
            row("dev_phone", &phone, "trusted"),
        ],
    )
    .await;
    // Gateway serves the laptop a copy signed by a device it does not list.
    let key = e2e::ContentKey::generate(0);
    f.stand.give(&key, ("dev_laptop", &laptop), ("dev_stranger", &stranger));

    assert!(f.backend.plan_forwarding().await.expect("plan").is_empty());
    let device = ApprovalDevice {
        id: "dev_phone".into(),
        encryption_key: e2e::b64u(&phone.encryption_key()),
        signing_key: e2e::b64u(&phone.signing_key()),
    };
    let sealed = f.backend.approval_keys(&device, &[]).await.expect("approval");
    assert!(sealed.keys.is_empty(), "nor in an approval");
    assert!(f.stand.copy_for("dev_phone").is_none());
    assert_eq!(f.stand.calls("PUT"), 0);
}

/// Trust is read again before each seal, with the revocations the laptop remembers: a phone revoked after the plan
/// gets nothing, even when Gateway lists it as trusted again.
#[tokio::test]
async fn a_device_remembered_as_revoked_gets_nothing() {
    let (f, laptop, cli, phone, _) = cli_thread("trusted").await;
    assert_eq!(f.backend.plan_forwarding().await.expect("plan"), [THREAD]);

    f.list(devices(&laptop, &cli, &phone, "revoked"));
    f.backend.directory().await.expect("the laptop reads the revocation");
    // Gateway hides the revocation again.
    f.list(devices(&laptop, &cli, &phone, "trusted"));

    assert!(
        f.backend
            .forward(&[THREAD.to_string()])
            .await
            .expect("forward")
            .is_empty()
    );
    assert!(f.stand.copy_for("dev_phone").is_none());
    let device = ApprovalDevice {
        id: "dev_phone".into(),
        encryption_key: e2e::b64u(&phone.encryption_key()),
        signing_key: e2e::b64u(&phone.signing_key()),
    };
    assert!(
        f.backend
            .approval_keys(&device, &[])
            .await
            .expect("approval")
            .keys
            .is_empty()
    );
    assert_eq!(f.stand.calls("PUT"), 0);
}

#[tokio::test]
async fn a_failed_seal_is_answered_for_a_retry() {
    let (f, laptop, _, phone, key) = cli_thread("trusted").await;
    assert_eq!(f.backend.plan_forwarding().await.expect("plan"), [THREAD]);
    f.stand.put_fails.store(true, Ordering::SeqCst);
    assert_eq!(
        f.backend.forward(&[THREAD.to_string()]).await.expect("forward"),
        [THREAD]
    );
    assert!(f.stand.copy_for("dev_phone").is_none());

    f.stand.put_fails.store(false, Ordering::SeqCst);
    assert!(
        f.backend
            .forward(&[THREAD.to_string()])
            .await
            .expect("forward")
            .is_empty()
    );
    opens(
        &f.stand.copy_for("dev_phone").expect("copy"),
        THREAD,
        &phone,
        &laptop,
        &key,
    );
}

/// An approval carries every version of the laptop's own threads in the order asked, recorded as given, then the
/// copies it forwards, at most [`APPROVAL_KEYS`]. Once it stands, the phone holds those versions.
#[tokio::test]
async fn an_approval_carries_the_laptops_own_keys_in_order_then_forwarded_ones() {
    let (mut f, laptop, _, phone, cli_key) = cli_thread("pending").await;
    let own: Vec<String> = (0..2).map(|_| uuid::Uuid::now_v7().to_string()).collect();
    let mut keys = Vec::new();
    for thread in &own {
        keys.push(f.backend.key(thread, None, ContentPolicy::UserOnly).await.expect("key"));
    }
    let device = ApprovalDevice {
        id: "dev_phone".into(),
        encryption_key: e2e::b64u(&phone.encryption_key()),
        signing_key: e2e::b64u(&phone.signing_key()),
    };
    let order = [own[1].clone(), own[0].clone()];
    let sealed = f.backend.approval_keys(&device, &order).await.expect("approval");
    let threads: Vec<&str> = sealed
        .keys
        .iter()
        .map(|copy| copy["threadId"].as_str().expect("id"))
        .collect();
    assert_eq!(threads, [own[1].as_str(), own[0].as_str(), THREAD]);
    assert_eq!(sealed.sent, [(own[1].clone(), 0), (own[0].clone(), 0)], "only its own");
    let opened = |copy: &Value, thread: &str| {
        let locked = base64::Engine::decode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            copy["lockedKey"].as_str().expect("locked"),
        )
        .expect("base64url");
        let message = e2e::thread_key_message(thread, 0, "dev_phone", &locked).expect("message");
        let signature = base64::Engine::decode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            copy["signature"].as_str().expect("signature"),
        )
        .expect("base64url");
        assert!(e2e::verify(&laptop.signing_key(), &message, &signature));
        phone
            .unlock_content_key(thread, 0, "dev_phone", &locked)
            .expect("the phone opens it")
    };
    let sealed_event = keys[0].seal(&own[0], 0, b"mine").expect("seal");
    assert_eq!(
        opened(&sealed.keys[1], &own[0])
            .open_event(&own[0], 0, &sealed_event)
            .expect("open"),
        b"mine"
    );
    let forwarded = cli_key.seal_event(THREAD, 0, b"cli").expect("seal");
    assert_eq!(
        opened(&sealed.keys[2], THREAD)
            .open_event(THREAD, 0, &forwarded)
            .expect("open"),
        b"cli"
    );
    assert_eq!(
        f.stand.calls(&format!("PUT /v1/threads/{THREAD}")),
        0,
        "nothing is forwarded before the approval"
    );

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

    // Forwarding fails: the approval still carries its own keys.
    f.stand.list_fails.store(true, Ordering::SeqCst);
    let sealed = f.backend.approval_keys(&device, &order).await.expect("approval");
    let threads: Vec<&str> = sealed
        .keys
        .iter()
        .map(|copy| copy["threadId"].as_str().expect("id"))
        .collect();
    assert_eq!(threads, [own[1].as_str(), own[0].as_str()]);
    f.stand.list_fails.store(false, Ordering::SeqCst);

    // Forwarding off: only its own keys.
    f.backend.set_forwarding(false);
    let sealed = f.backend.approval_keys(&device, &order).await.expect("approval");
    assert_eq!(sealed.keys.len(), 2);
}

/// The revoke rule: the thread's own computer cannot see copies other devices forwarded, so a key made before any
/// device was revoked stops sealing at the next write, even when this computer never gave that device a copy.
#[tokio::test]
async fn a_key_made_before_a_device_was_revoked_rotates_at_the_next_write() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let f = Fixture::new(&laptop, vec![row("dev_laptop", &laptop, "trusted")]).await;
    let thread = uuid::Uuid::now_v7().to_string();
    let first = f
        .backend
        .key(&thread, None, ContentPolicy::UserOnly)
        .await
        .expect("key");
    assert_eq!(first.epoch(), 0);
    let again = f
        .backend
        .key(&thread, Some(0), ContentPolicy::UserOnly)
        .await
        .expect("key");
    assert_eq!(again.epoch(), 0, "nothing revoked: the key stands");

    // A phone this laptop never sealed for (another device may have forwarded it a copy) is revoked.
    f.list(vec![
        row("dev_laptop", &laptop, "trusted"),
        row("dev_phone", &phone, "revoked"),
    ]);
    let rotated = f
        .backend
        .key(&thread, Some(0), ContentPolicy::UserOnly)
        .await
        .expect("key");
    assert_eq!(rotated.epoch(), 1, "revoked after the key was made: it rotates");
    f.backend.directory_changed();
    let kept = f
        .backend
        .key(&thread, Some(1), ContentPolicy::UserOnly)
        .await
        .expect("key");
    assert_eq!(kept.epoch(), 1, "revoked before the new key was made: it stands");
    assert!(f.stand.copy_for("dev_phone").is_none());
}

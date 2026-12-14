//! On a computer that follows Gateway's device list, a device that joins the person's trusted devices gets no key copy
//! from this computer until the person allows it here (`holder_notice`). Under approvals its approval allows it. These
//! tests run the engine against a Gateway that lists the devices and stores copies.
use super::*;
use crate::session_sync::holder_notice::{self, AnswerError, Choice};
use crate::session_sync::{ContentPolicy, keystore::KeyStore};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use nexus_client::{Client, ClientOptions, e2e::DeviceKey};
use std::convert::Infallible;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// A Gateway that vouches for the person's devices and stores key copies. `fail_copies` refuses every upload, as a
/// crash or an outage between the person's answer and the copy would leave it.
struct Store {
    devices: Mutex<Value>,
    fail_copies: AtomicBool,
    /// The device ids of every key copy Gateway stored.
    copied: Mutex<Vec<String>>,
}

impl Store {
    async fn answer(&self, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let method = request.method().to_string();
        let path = request.uri().path().to_string();
        let body = request.into_body().collect().await.expect("body").to_bytes();
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (status, answer) = match (method.as_str(), path.as_str()) {
            ("GET", "/v1/auth/whoami") => (200, json!({ "kind": "person", "userId": "ada", "tenantId": "acme" })),
            ("GET", "/v1/devices") => (200, self.devices.lock().expect("devices").clone()),
            ("GET", "/v1/orgs/settings") => (200, json!({ "sessionContent": "user" })),
            ("PUT", _) if path.ends_with("/keys") => {
                if self.fail_copies.load(Ordering::SeqCst) {
                    (503, json!({ "code": "unavailable" }))
                } else {
                    let ids = body["keys"].as_array().into_iter().flatten();
                    let mut copied = self.copied.lock().expect("copied");
                    copied.extend(ids.filter_map(|copy| copy["deviceId"].as_str().map(String::from)));
                    (200, json!({}))
                }
            }
            ("GET", _) => (404, json!({ "code": "not_found" })),
            _ => (200, json!({})),
        };
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(answer.to_string())))
            .expect("response")
    }
}

fn row(id: &str, name: &str, key: &DeviceKey) -> Value {
    json!({
        "id": id, "name": name, "kind": "device", "state": "trusted",
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": null, "approvalSignature": null,
    })
}

/// A device row under approvals; `approver` signs it as Gateway lists an approval.
fn approved_row(id: &str, name: &str, key: &DeviceKey, approver: Option<(&str, &DeviceKey)>) -> Value {
    let signature = approver.map(|(_, by)| {
        let message = e2e::approval_message(id, &key.encryption_key(), &key.signing_key()).expect("message");
        e2e::b64u(&by.sign(&message))
    });
    json!({
        "id": id, "name": name, "kind": "device", "state": "trusted",
        "encryptionKey": e2e::b64u(&key.encryption_key()), "signingKey": e2e::b64u(&key.signing_key()),
        "approvedBy": approver.map(|(by, _)| by), "approvalSignature": signature,
        "approvedAt": "2026-11-26T00:00:00Z",
    })
}

fn holder_of(id: &str, key: &DeviceKey) -> trust::Holder {
    trust::Holder {
        id: id.into(),
        keys: trust::Keys {
            encryption: key.encryption_key(),
            signing: Some(key.signing_key()),
        },
    }
}

fn code(key: &DeviceKey) -> String {
    e2e::short_code(&key.fingerprint())
}

struct Fixture {
    store: Arc<Store>,
    url: String,
    root: std::path::PathBuf,
    laptop: [u8; e2e::DEVICE_SECRET_LEN],
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// The laptop runs the engine. Gateway lists it and `others`, and vouches for them all.
    async fn new(laptop: &DeviceKey, others: &[(&str, &str, &DeviceKey)]) -> Fixture {
        let store = Arc::new(Store {
            devices: Mutex::new(Value::Null),
            fail_copies: AtomicBool::new(false),
            copied: Mutex::new(Vec::new()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let serving = store.clone();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serving = serving.clone();
                tokio::spawn(async move {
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
        let root = std::env::temp_dir().join(format!("nexus-holder-notice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        let fixture = Fixture {
            store,
            url,
            root,
            laptop: *laptop.secret_bytes(),
            server,
        };
        fixture.list(laptop, others);
        fixture
    }

    fn list(&self, laptop: &DeviceKey, others: &[(&str, &str, &DeviceKey)]) {
        let mut devices = vec![row("dev_laptop", "Laptop", laptop)];
        devices.extend(others.iter().map(|(id, name, key)| row(id, name, key)));
        *self.store.devices.lock().expect("devices") = json!({ "trust": "gateway", "devices": devices });
    }

    fn keys(&self) -> Arc<KeyStore> {
        Arc::new(KeyStore::open(&self.root.join("keys.sqlite3")).expect("keys"))
    }

    /// A runner on the laptop, opened on the key store file: a second call stands for the app started again.
    async fn runner(&self) -> GatewayBackend {
        let backend = self.runner_under_approvals().await;
        // The person trusted Gateway's list on this laptop, so the phone is a holder with no approval.
        backend.keys.trust_gateway(&backend.owner).expect("opted in");
        backend
    }

    /// A runner on the laptop that never opted in to Gateway's list: it follows approvals.
    async fn runner_under_approvals(&self) -> GatewayBackend {
        self.connected().await.asking_new_devices()
    }

    /// A runner on the laptop that follows Gateway's list and has not turned the rollout setting on.
    async fn runner_not_asking(&self) -> GatewayBackend {
        let backend = self.connected().await;
        backend.keys.trust_gateway(&backend.owner).expect("opted in");
        backend
    }

    async fn connected(&self) -> GatewayBackend {
        GatewayBackend::connect(
            Client::new(ClientOptions::new(&self.url)),
            "scope".into(),
            DeviceKey::from_secret_bytes(&self.laptop),
            self.keys(),
            true,
        )
        .await
        .expect("runner")
    }

    fn copied(&self) -> Vec<String> {
        self.store.copied.lock().expect("copied").clone()
    }

    fn copies_for(&self, id: &str) -> usize {
        self.copied().iter().filter(|copied| *copied == id).count()
    }
}

fn thread() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[tokio::test]
async fn a_new_device_gets_no_key_until_the_person_allows_it_by_its_code() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    let first = thread();
    runner
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    // The laptop locked its own copy, and none for the phone.
    assert_eq!(fixture.copied(), ["dev_laptop"]);
    let waiting = holder_notice::waiting(&runner.keys, &runner.owner).expect("waiting");
    assert_eq!(waiting.len(), 1);
    assert_eq!(
        (
            waiting[0].id.as_str(),
            waiting[0].name.as_str(),
            waiting[0].code.as_str()
        ),
        ("dev_phone", "Ada's phone", code(&phone).as_str())
    );
    let gained = runner.holders_gained();
    // The person allows the phone by the code the notice showed, in groups as a shell shows it.
    let grouped = code(&phone)
        .as_bytes()
        .chunks(4)
        .map(|group| String::from_utf8_lossy(group).to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let answered = holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &grouped, true).expect("allowed");
    assert_eq!(answered.choice, Choice::Accepted);
    runner
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 1);
    let stored = runner.keys.latest(&first).expect("read").expect("stored");
    assert!(stored.holders.contains("dev_phone"));
    // An allowed device counts as gained, so the engine backfills every thread for it at once.
    assert!(runner.holders_gained() > gained);
    assert!(
        holder_notice::waiting(&runner.keys, &runner.owner)
            .expect("waiting")
            .is_empty()
    );
}

#[tokio::test]
async fn a_refused_device_gets_no_key_and_is_not_asked_again() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    let first = thread();
    runner
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), false).expect("refused");
    for _ in 0..2 {
        runner
            .prepare(&thread(), None, ContentPolicy::UserOnly)
            .await
            .expect("synced");
    }
    runner
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 0);
    assert!(
        holder_notice::waiting(&runner.keys, &runner.owner)
            .expect("waiting")
            .is_empty()
    );
    let all = holder_notice::all(&runner.keys, &runner.owner).expect("all");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].choice, Choice::Refused);
    // A device the person refused is not a holder the engine waits on: no thread lacks its copy.
    assert!(runner.lacking_copies(&[first]).is_empty());
}

#[tokio::test]
async fn a_second_copy_to_an_allowed_device_shows_no_second_notice() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), true).expect("allowed");
    for _ in 0..3 {
        runner
            .prepare(&thread(), None, ContentPolicy::UserOnly)
            .await
            .expect("synced");
        assert!(
            holder_notice::waiting(&runner.keys, &runner.owner)
                .expect("waiting")
                .is_empty()
        );
    }
    // Three new threads, three copies, one answer.
    assert_eq!(fixture.copies_for("dev_phone"), 3);
    // The app started again keeps the answer.
    let again = fixture.runner().await;
    again
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 4);
    assert!(
        holder_notice::waiting(&again.keys, &again.owner)
            .expect("waiting")
            .is_empty()
    );
}

#[tokio::test]
async fn the_same_id_with_other_keys_waits_again_and_an_old_code_records_nothing() {
    let (laptop, phone, swapped) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), true).expect("allowed");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    let before = fixture.copies_for("dev_phone");
    // Gateway lists the phone's id with other keys: the person's answer was for the old ones.
    fixture.list(&laptop, &[("dev_phone", "Ada's phone", &swapped)]);
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), before);
    let waiting = holder_notice::waiting(&runner.keys, &runner.owner).expect("waiting");
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].code, code(&swapped));
    // The old code does not allow the new keys, and nothing is recorded.
    assert_eq!(
        holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), true),
        Err(AnswerError::Mismatch)
    );
    assert_eq!(
        holder_notice::answer(&runner.keys, &runner.owner, "dev_other", &code(&phone), true),
        Err(AnswerError::Unknown)
    );
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), before);
}

#[tokio::test]
async fn a_crash_before_the_answer_shows_the_same_notice_once_and_copies_nothing() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    drop(runner);
    // The app stops while the notice waits, and starts again: one notice, still waiting, still no copy.
    let again = fixture.runner().await;
    again
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    let waiting = holder_notice::waiting(&again.keys, &again.owner).expect("waiting");
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, "dev_phone");
    assert_eq!(fixture.copies_for("dev_phone"), 0);
}

#[tokio::test]
async fn a_failed_copy_after_the_answer_is_retried_on_the_next_pass_without_a_new_notice() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner().await;
    let first = thread();
    runner
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), true).expect("allowed");
    // Gateway refuses the upload after the answer was recorded, then the app stops.
    fixture.store.fail_copies.store(true, Ordering::SeqCst);
    assert!(runner.prepare(&first, None, ContentPolicy::UserOnly).await.is_err());
    assert_eq!(fixture.copies_for("dev_phone"), 0);
    drop(runner);
    fixture.store.fail_copies.store(false, Ordering::SeqCst);
    let again = fixture.runner().await;
    // After a read of the list, the thread lacks the phone's copy, so the engine queues it: the answer stands.
    again.directory().await.expect("directory");
    let threads = std::slice::from_ref(&first);
    assert_eq!(again.lacking_copies(threads), threads);
    again
        .prepare(&first, None, ContentPolicy::UserOnly)
        .await
        .expect("retried");
    assert_eq!(fixture.copies_for("dev_phone"), 1);
    assert_eq!(again.lacking_copies(threads), Vec::<String>::new());
    assert!(
        holder_notice::waiting(&again.keys, &again.owner)
            .expect("waiting")
            .is_empty()
    );
}

#[tokio::test]
async fn a_device_approved_on_this_computer_gets_keys_with_no_second_question() {
    let (laptop, phone, tablet) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(
        &laptop,
        &[
            ("dev_phone", "Ada's phone", &phone),
            ("dev_tablet", "Ada's tablet", &tablet),
        ],
    )
    .await;
    let runner = fixture.runner().await;
    let b64 = |key: [u8; 32]| e2e::b64u(&key);
    // The person approved the phone here, after comparing its code: before session sync saw it.
    holder_notice::allow_approved(
        &runner.keys,
        &runner.owner,
        "dev_phone",
        "Ada's phone",
        &b64(phone.encryption_key()),
        &b64(phone.signing_key()),
    )
    .expect("allowed");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 1);
    // The tablet waits, and the person refuses it. A later approval here, by its code, is the latest answer.
    holder_notice::answer(&runner.keys, &runner.owner, "dev_tablet", &code(&tablet), false).expect("refused");
    holder_notice::allow_approved(
        &runner.keys,
        &runner.owner,
        "dev_tablet",
        "Ada's tablet",
        &b64(tablet.encryption_key()),
        &b64(tablet.signing_key()),
    )
    .expect("recorded");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_tablet"), 1);
    // An approval for other keys under the same id does not allow the keys Gateway lists now.
    let other = DeviceKey::generate();
    fixture.list(
        &laptop,
        &[
            ("dev_phone", "Ada's phone", &phone),
            ("dev_tablet", "Ada's tablet", &other),
        ],
    );
    holder_notice::allow_approved(
        &runner.keys,
        &runner.owner,
        "dev_tablet",
        "Ada's tablet",
        &b64(tablet.encryption_key()),
        &b64(tablet.signing_key()),
    )
    .expect("recorded");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_tablet"), 1);
    let waiting = holder_notice::waiting(&runner.keys, &runner.owner).expect("waiting");
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].code, code(&other));
}

#[test]
fn a_device_that_holds_a_copy_from_an_earlier_build_is_not_asked_about() {
    // Upgrading: this computer gave the phone copies before the notice existed. Its first copy is behind it.
    let keys = KeyStore::in_memory().expect("store");
    let phone = DeviceKey::generate();
    let holder = trust::Holder {
        id: "dev_phone".into(),
        keys: trust::Keys {
            encryption: phone.encryption_key(),
            signing: Some(phone.signing_key()),
        },
    };
    let new_device = DeviceKey::generate();
    let tablet = trust::Holder {
        id: "dev_tablet".into(),
        keys: trust::Keys {
            encryption: new_device.encryption_key(),
            signing: Some(new_device.signing_key()),
        },
    };
    keys.insert(
        &thread(),
        &StoredKey {
            epoch: 0,
            holder: "dev_laptop".into(),
            locked: vec![1, 2, 3],
            holders: BTreeSet::from(["dev_laptop".to_string(), "dev_phone".to_string()]),
        },
    )
    .expect("stored");
    let admitted = keys
        .admit(
            "owner",
            "dev_laptop",
            &[holder, tablet],
            &Default::default(),
            DeviceTrust::Gateway,
        )
        .expect("admitted");
    assert_eq!(
        admitted,
        BTreeSet::from(["dev_laptop".to_string(), "dev_phone".to_string()])
    );
    let waiting = holder_notice::waiting(&keys, "owner").expect("waiting");
    assert_eq!(
        waiting.iter().map(|notice| notice.id.as_str()).collect::<Vec<_>>(),
        ["dev_tablet"]
    );
}

#[tokio::test]
async fn under_approvals_an_approved_device_gets_keys_with_no_notice_and_a_refusal_here_stands() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[]).await;
    // Under approvals: the phone approved the laptop, and the person confirmed the phone's code on the laptop.
    *fixture.store.devices.lock().expect("devices") = json!({ "devices": [
        approved_row("dev_phone", "Ada's phone", &phone, None),
        approved_row("dev_laptop", "Laptop", &laptop, Some(("dev_phone", &phone))),
    ]});
    let runner = fixture.runner_under_approvals().await;
    runner
        .keys
        .confirm_approver(&runner.owner, "dev_laptop", &holder_of("dev_phone", &phone))
        .expect("confirmed");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    // The approval is the person's answer: the phone gets its copy on the first pass, and nothing waits.
    assert_eq!(fixture.copies_for("dev_phone"), 1);
    assert_eq!(runner.device_trust(), DeviceTrust::Approvals);
    assert!(
        holder_notice::waiting(&runner.keys, &runner.owner)
            .expect("waiting")
            .is_empty()
    );
    // A refusal made here stands under approvals too.
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), false).expect("refused");
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 1);
}

#[test]
fn under_approvals_a_new_holder_or_new_keys_count_as_allowed_and_a_refusal_stands() {
    let keys = KeyStore::in_memory().expect("store");
    let (phone, tablet, other) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let admit = |holders: &[trust::Holder], trust: DeviceTrust| {
        keys.admit("owner", "dev_laptop", holders, &Default::default(), trust)
            .expect("admitted")
    };
    let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<BTreeSet<_>>();
    // Gateway's trust: both wait. Then the person refuses the tablet.
    let both = [holder_of("dev_phone", &phone), holder_of("dev_tablet", &tablet)];
    assert_eq!(admit(&both, DeviceTrust::Gateway), ids(&["dev_laptop"]));
    assert!(
        keys.answer_holder("owner", &both[1], Choice::Refused)
            .expect("answered")
    );
    // Back on approvals, each holder carries an approval: the waiting phone is allowed, the refused tablet is not.
    assert_eq!(admit(&both, DeviceTrust::Approvals), ids(&["dev_laptop", "dev_phone"]));
    // The tablet again, with other keys its approval verified: the refusal was for the old keys.
    let renewed = [holder_of("dev_phone", &phone), holder_of("dev_tablet", &other)];
    assert_eq!(
        admit(&renewed, DeviceTrust::Approvals),
        ids(&["dev_laptop", "dev_phone", "dev_tablet"])
    );
    // What approvals allowed stays allowed if the person later opts in to Gateway's list.
    assert_eq!(
        admit(&renewed, DeviceTrust::Gateway),
        ids(&["dev_laptop", "dev_phone", "dev_tablet"])
    );
    assert!(holder_notice::waiting(&keys, "owner").expect("waiting").is_empty());
}

#[tokio::test]
async fn a_waiting_or_refused_device_cannot_control_this_computer() {
    let (laptop, phone, tablet) = (DeviceKey::generate(), DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(
        &laptop,
        &[
            ("dev_phone", "Ada's phone", &phone),
            ("dev_tablet", "Ada's tablet", &tablet),
        ],
    )
    .await;
    let runner = fixture.runner().await;
    let thread = thread();
    runner
        .prepare(&thread, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    // Both wait: neither may send a command.
    assert!(runner.controllers().is_empty());
    holder_notice::answer(&runner.keys, &runner.owner, "dev_phone", &code(&phone), true).expect("allowed");
    holder_notice::answer(&runner.keys, &runner.owner, "dev_tablet", &code(&tablet), false).expect("refused");
    runner
        .prepare(&thread, None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    // The allowed phone controls this computer; the refused tablet does not.
    assert_eq!(runner.controllers(), ["dev_phone"]);
}

#[tokio::test]
async fn without_the_rollout_setting_every_trusted_device_gets_keys_as_before() {
    let (laptop, phone) = (DeviceKey::generate(), DeviceKey::generate());
    let fixture = Fixture::new(&laptop, &[("dev_phone", "Ada's phone", &phone)]).await;
    let runner = fixture.runner_not_asking().await;
    runner
        .prepare(&thread(), None, ContentPolicy::UserOnly)
        .await
        .expect("synced");
    assert_eq!(fixture.copies_for("dev_phone"), 1);
    assert!(
        holder_notice::all(&runner.keys, &runner.owner)
            .expect("notices")
            .is_empty()
    );
    assert_eq!(runner.controllers(), ["dev_phone"]);
}

#[test]
fn the_rollout_setting_is_off_unless_it_says_one_or_true() {
    let set = |value: Option<&'static str>| ask_before_sharing(&|_| value.map(str::to_string));
    assert!(!set(None));
    assert!(!set(Some("")));
    assert!(!set(Some("0")));
    assert!(set(Some("1")));
    assert!(set(Some(" true ")));
}
